//! ESPHome Noise initiator. Protobuf definitions come from esphome-native-api.
//! Frame parsing runs in a dedicated task so select cancellation cannot lose bytes.
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use prost::Message;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, tcp::OwnedWriteHalf},
    sync::{Mutex as AsyncMutex, mpsc},
    task::JoinHandle,
};

pub struct Wire {
    pub tx: Sender,
    pub rx: mpsc::Receiver<Result<(u16, Vec<u8>)>>,
    reader: JoinHandle<()>,
}
#[derive(Clone)]
pub struct Sender {
    writer: Arc<AsyncMutex<OwnedWriteHalf>>,
    noise: Arc<Mutex<snow::TransportState>>,
    failed: Arc<AtomicBool>,
}
impl Drop for Wire {
    fn drop(&mut self) {
        self.reader.abort();
    }
}
async fn read_frame<R: AsyncReadExt + Unpin>(s: &mut R) -> Result<Vec<u8>> {
    let mut h = [0; 3];
    s.read_exact(&mut h).await?;
    ensure!(h[0] == 1, "invalid encrypted frame marker");
    let n = u16::from_be_bytes([h[1], h[2]]) as usize;
    ensure!(n > 0, "empty frame");
    let mut b = vec![0; n];
    s.read_exact(&mut b).await?;
    Ok(b)
}
async fn write_frame<W: AsyncWriteExt + Unpin>(s: &mut W, b: &[u8]) -> Result<()> {
    ensure!(b.len() <= u16::MAX as usize, "frame too large");
    s.write_all(&[1, (b.len() >> 8) as u8, b.len() as u8])
        .await?;
    s.write_all(b).await?;
    Ok(())
}
pub fn decode_packet(b: &[u8]) -> Result<(u16, Vec<u8>)> {
    ensure!(b.len() >= 4, "short packet");
    let id = u16::from_be_bytes([b[0], b[1]]);
    let n = u16::from_be_bytes([b[2], b[3]]) as usize;
    ensure!(n == b.len() - 4, "invalid packet length");
    Ok((id, b[4..].to_vec()))
}
impl Wire {
    pub async fn connect(host: &str, key: &str) -> Result<Self> {
        Self::connect_port(host, 6053, key).await
    }
    pub async fn connect_port(host: &str, port: u16, key: &str) -> Result<Self> {
        let stream = TcpStream::connect((host, port)).await?;
        Self::connect_stream(stream, key).await
    }
    async fn connect_stream(mut stream: TcpStream, key: &str) -> Result<Self> {
        let key: [u8; 32] = STANDARD
            .decode(key)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid key length"))?;
        stream.set_nodelay(true)?;
        let mut hs = snow::Builder::new("Noise_NNpsk0_25519_ChaChaPoly_SHA256".parse()?)
            .prologue(b"NoiseAPIInit\0\0")?
            .psk(0, &key)?
            .build_initiator()?;
        stream.write_all(&[1, 0, 0]).await?;
        let mut buf = vec![0; 65535];
        let n = hs.write_message(&[], &mut buf)?;
        let mut hello = vec![0];
        hello.extend_from_slice(&buf[..n]);
        write_frame(&mut stream, &hello).await?;
        let server = read_frame(&mut stream).await?;
        ensure!(server.first() == Some(&1), "unsupported noise protocol");
        let response = read_frame(&mut stream).await?;
        ensure!(response.first() == Some(&0), "noise handshake rejected");
        hs.read_message(&response[1..], &mut buf)?;
        let noise = Arc::new(Mutex::new(hs.into_transport_mode()?));
        let (mut read, write) = stream.into_split();
        let tx = Sender {
            writer: Arc::new(AsyncMutex::new(write)),
            noise: noise.clone(),
            failed: Arc::new(AtomicBool::new(false)),
        };
        let (send, rx) = mpsc::channel(128);
        let reader = tokio::spawn(async move {
            loop {
                let r = async {
                    let frame = read_frame(&mut read).await?;
                    let mut b = vec![0; 65535];
                    let n = noise
                        .lock()
                        .map_err(|_| anyhow::anyhow!("cipher lock"))?
                        .read_message(&frame, &mut b)?;
                    decode_packet(&b[..n])
                }
                .await;
                let failed = r.is_err();
                if send.send(r).await.is_err() || failed {
                    break;
                }
            }
        });
        Ok(Self { tx, rx, reader })
    }
}
impl Sender {
    pub async fn send(&self, id: u16, m: impl Message) -> Result<()> {
        self.raw(id, &m.encode_to_vec()).await
    }
    pub async fn raw(&self, id: u16, data: &[u8]) -> Result<()> {
        ensure!(data.len() <= 65515, "packet too large");
        // Keep cipher nonce order identical to wire order, including concurrent playback.
        let mut writer = self.writer.lock().await;
        ensure!(
            !self.failed.load(Ordering::Relaxed),
            "connection write failed"
        );
        let mut plain = Vec::with_capacity(data.len() + 4);
        plain.extend_from_slice(&id.to_be_bytes());
        plain.extend_from_slice(&(data.len() as u16).to_be_bytes());
        plain.extend_from_slice(data);
        let mut encrypted = vec![0; plain.len() + 16];
        let n = self
            .noise
            .lock()
            .map_err(|_| anyhow::anyhow!("cipher lock"))?
            .write_message(&plain, &mut encrypted)?;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            write_frame(&mut *writer, &encrypted[..n]),
        )
        .await;
        if !matches!(&result, Ok(Ok(()))) {
            self.failed.store(true, Ordering::Relaxed);
            let _ = writer.shutdown().await;
        }
        result??;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn noise_handshake_fragmented_frames_and_nonce_order() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let key = [42; 32];
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut hello = [0; 3];
            socket.read_exact(&mut hello).await.unwrap();
            assert_eq!(hello, [1, 0, 0]);
            let initial = read_frame(&mut socket).await.unwrap();
            assert_eq!(initial[0], 0);
            let mut noise =
                snow::Builder::new("Noise_NNpsk0_25519_ChaChaPoly_SHA256".parse().unwrap())
                    .prologue(b"NoiseAPIInit\0\0")
                    .unwrap()
                    .psk(0, &key)
                    .unwrap()
                    .build_responder()
                    .unwrap();
            let mut buffer = vec![0; 65535];
            noise.read_message(&initial[1..], &mut buffer).unwrap();
            let n = noise.write_message(&[], &mut buffer).unwrap();
            let mut response = vec![0];
            response.extend_from_slice(&buffer[..n]);
            write_frame(&mut socket, &[1]).await.unwrap();
            write_frame(&mut socket, &response).await.unwrap();
            let mut noise = noise.into_transport_mode().unwrap();
            let n = noise.write_message(&[0, 7, 0, 0], &mut buffer).unwrap();
            socket.write_all(&[1, 0, n as u8]).await.unwrap();
            socket.write_all(&buffer[..3]).await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            socket.write_all(&buffer[3..n]).await.unwrap();
            let mut ids = Vec::new();
            for _ in 0..2 {
                let encrypted = read_frame(&mut socket).await.unwrap();
                let n = noise.read_message(&encrypted, &mut buffer).unwrap();
                ids.push(decode_packet(&buffer[..n]).unwrap().0);
            }
            ids.sort();
            assert_eq!(ids, vec![8, 9]);
        });
        let stream = TcpStream::connect(addr).await.unwrap();
        let mut wire = Wire::connect_stream(stream, &STANDARD.encode(key))
            .await
            .unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(1), wire.rx.recv())
                .await
                .is_err()
        );
        assert_eq!(wire.rx.recv().await.unwrap().unwrap(), (7, vec![]));
        let a = wire.tx.clone();
        let b = wire.tx.clone();
        let (a, b) = tokio::join!(a.raw(8, &[]), b.raw(9, &[]));
        a.unwrap();
        b.unwrap();
        server.await.unwrap();
    }
}
