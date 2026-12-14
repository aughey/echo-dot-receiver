//! Complete simulated Dot connection, including firmware that omits auth success.
use base64::{Engine, engine::general_purpose::STANDARD};
use echo_dot_receiver::{
    audio,
    config::Config,
    receiver::{self, Command, Runtime},
    store::Store,
};
use esphome_native_api::proto::*;
use prost::Message;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::oneshot,
};
use tokio_util::sync::CancellationToken;

async fn frame(s: &mut TcpStream) -> Vec<u8> {
    let mut h = [0; 3];
    s.read_exact(&mut h).await.unwrap();
    assert_eq!(h[0], 1);
    let mut b = vec![0; u16::from_be_bytes([h[1], h[2]]) as usize];
    s.read_exact(&mut b).await.unwrap();
    b
}
async fn write(s: &mut TcpStream, b: &[u8]) {
    s.write_all(&[1, (b.len() >> 8) as u8, b.len() as u8])
        .await
        .unwrap();
    s.write_all(b).await.unwrap();
}
async fn send(s: &mut TcpStream, noise: &mut snow::TransportState, id: u16, m: impl Message) {
    let data = m.encode_to_vec();
    let mut p = Vec::new();
    p.extend_from_slice(&id.to_be_bytes());
    p.extend_from_slice(&(data.len() as u16).to_be_bytes());
    p.extend(data);
    let mut b = vec![0; 65535];
    let n = noise.write_message(&p, &mut b).unwrap();
    write(s, &b[..n]).await;
}
#[tokio::test]
async fn native_turn_records_without_auth_success_and_uses_api_audio_flag() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let key = [11; 32];
    let (done, wait) = oneshot::channel();
    let fake = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        assert!(frame(&mut socket).await.is_empty());
        let initial = frame(&mut socket).await;
        let mut hs = snow::Builder::new("Noise_NNpsk0_25519_ChaChaPoly_SHA256".parse().unwrap())
            .psk(0, &key)
            .unwrap()
            .prologue(b"NoiseAPIInit\0\0")
            .unwrap()
            .build_responder()
            .unwrap();
        let mut b = vec![0; 65535];
        hs.read_message(&initial[1..], &mut b).unwrap();
        let n = hs.write_message(&[], &mut b).unwrap();
        let mut response = vec![0];
        response.extend_from_slice(&b[..n]);
        write(&mut socket, &[1]).await;
        write(&mut socket, &response).await;
        let mut noise = hs.into_transport_mode().unwrap();
        let mut subscribed = false;
        let mut started = false;
        loop {
            let encrypted = frame(&mut socket).await;
            let n = noise.read_message(&encrypted, &mut b).unwrap();
            let (id, data) = echo_dot_receiver::protocol::decode_packet(&b[..n]).unwrap();
            match id {
                1 => {
                    send(
                        &mut socket,
                        &mut noise,
                        2,
                        HelloResponse {
                            api_version_major: 1,
                            api_version_minor: 10,
                            ..Default::default()
                        },
                    )
                    .await
                }
                3 => {} // No AuthenticationResponse: the actual Dot behaves this way.
                9 => {
                    send(
                        &mut socket,
                        &mut noise,
                        10,
                        DeviceInfoResponse {
                            name: "simulated-dot".into(),
                            ..Default::default()
                        },
                    )
                    .await
                }
                11 => {
                    send(
                        &mut socket,
                        &mut noise,
                        61,
                        ListEntitiesButtonResponse {
                            name: "Wake".into(),
                            key: 123,
                            ..Default::default()
                        },
                    )
                    .await;
                    send(&mut socket, &mut noise, 19, ListEntitiesDoneResponse {}).await;
                }
                89 => {
                    let sub = SubscribeVoiceAssistantRequest::decode(data.as_slice()).unwrap();
                    assert!(sub.subscribe);
                    assert_eq!(sub.flags, 4);
                    subscribed = true;
                }
                121 => {
                    send(
                        &mut socket,
                        &mut noise,
                        122,
                        VoiceAssistantConfigurationResponse::default(),
                    )
                    .await
                }
                62 => {
                    assert!(subscribed);
                    send(
                        &mut socket,
                        &mut noise,
                        90,
                        VoiceAssistantRequest {
                            start: true,
                            ..Default::default()
                        },
                    )
                    .await;
                }
                91 => {
                    let ack = VoiceAssistantResponse::decode(data.as_slice()).unwrap();
                    assert_eq!(ack.port, 0);
                    assert!(!ack.error);
                    started = true;
                }
                92 => {
                    let event = VoiceAssistantEventResponse::decode(data.as_slice()).unwrap();
                    if event.event_type == 3 {
                        assert!(started);
                        send(
                            &mut socket,
                            &mut noise,
                            106,
                            VoiceAssistantAudio {
                                data: vec![0, 64, 1],
                                data2: vec![0, 128, 0, 128],
                                end: false,
                            },
                        )
                        .await;
                        send(
                            &mut socket,
                            &mut noise,
                            106,
                            VoiceAssistantAudio {
                                end: true,
                                ..Default::default()
                            },
                        )
                        .await;
                    }
                    if event.event_type == 2 {
                        let _ = done.send(());
                        std::future::pending::<()>().await;
                        break;
                    }
                }
                7 => send(&mut socket, &mut noise, 8, PingResponse {}).await,
                _ => {}
            }
        }
    });
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("recordings")).unwrap();
    let db = Store::open(&dir.path().join("history.sqlite3")).unwrap();
    let config = Config {
        dot_host: "127.0.0.1".into(),
        dot_port: port,
        noise_psk: STANDARD.encode(key),
        assistant_enabled: false,
        ..Config::default()
    };
    let (rt, rx) = Runtime::new(config, dir.path().into(), db);
    let cancel = CancellationToken::new();
    let worker = tokio::spawn(receiver::run(rt.clone(), rx, cancel.clone()));
    tokio::time::timeout(Duration::from_secs(3), async {
        while !rt.status.read().await.can_start {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let (reply, response) = oneshot::channel();
    rt.commands.send(Command::Wake(reply)).await.unwrap();
    assert!(response.await.unwrap().is_ok());
    tokio::time::timeout(Duration::from_secs(3), wait)
        .await
        .unwrap()
        .unwrap();
    let files: Vec<_> = std::fs::read_dir(dir.path().join("recordings"))
        .unwrap()
        .collect();
    assert_eq!(files.len(), 1);
    let wav = std::fs::read(files[0].as_ref().unwrap().path()).unwrap();
    assert_eq!(audio::pcm(&wav).unwrap(), vec![0, 64]);
    assert!(!rt.status.read().await.listening);
    cancel.cancel();
    worker.await.unwrap();
    fake.abort();
}
