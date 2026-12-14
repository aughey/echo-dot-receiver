use crate::{
    agent, audio,
    config::Config,
    protocol::{Sender, Wire},
    store::Store,
};
use anyhow::{Result, ensure};
use esphome_native_api::proto::*;
use prost::Message;
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{RwLock, mpsc, oneshot},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

#[derive(Default, Clone, Serialize)]
pub struct Status {
    pub connected: bool,
    pub device: String,
    pub can_start: bool,
    pub listening: bool,
    pub processing: String,
    pub audio_bytes: usize,
    pub level: f32,
    pub heard: String,
    pub reply: String,
    pub last_error: Option<String>,
    pub wake_words: Vec<String>,
}
pub enum Command {
    Ask {
        text: String,
        speak: bool,
        reply: oneshot::Sender<Result<String, String>>,
    },
    Wake(oneshot::Sender<Result<String, String>>),
    Stop(oneshot::Sender<Result<String, String>>),
}
pub struct Runtime {
    pub config: Config,
    pub root: PathBuf,
    pub store: Store,
    pub status: Arc<RwLock<Status>>,
    pub commands: mpsc::Sender<Command>,
}
impl Runtime {
    pub fn new(
        config: Config,
        root: PathBuf,
        store: Store,
    ) -> (Arc<Self>, mpsc::Receiver<Command>) {
        let (commands, rx) = mpsc::channel(16);
        (
            Arc::new(Self {
                config,
                root,
                store,
                commands,
                status: Arc::new(RwLock::new(Status {
                    processing: "idle".into(),
                    ..Default::default()
                })),
            }),
            rx,
        )
    }
}
struct Capture {
    pcm: Vec<u8>,
    started: Instant,
    last_voice: Instant,
    speech: bool,
}
impl Capture {
    fn new() -> Self {
        Self {
            pcm: Vec::new(),
            started: Instant::now(),
            last_voice: Instant::now(),
            speech: false,
        }
    }
    fn expired(&self, c: &Config) -> bool {
        self.started.elapsed().as_secs_f32() >= c.max_seconds as f32
            || (self.speech && self.last_voice.elapsed().as_secs_f32() >= c.silence_seconds)
    }
    fn ingest(&mut self, a: &VoiceAssistantAudio, c: &Config) -> (f32, bool) {
        let cap = c.max_seconds as usize * 32000;
        let n = (a.data.len() / 2 * 2).min(cap.saturating_sub(self.pcm.len()));
        // data2 is an independent alternate mono channel, never stereo.
        self.pcm.extend_from_slice(&a.data[..n]);
        let level = audio::level(&a.data[..n]);
        let first_voice = level > c.speech_threshold && !self.speech;
        if level > c.speech_threshold {
            self.speech = true;
            self.last_voice = Instant::now();
        }
        (level, first_voice)
    }
}
struct Job {
    cancel: CancellationToken,
    handle: JoinHandle<()>,
    id: String,
}
impl Job {
    async fn cancel(self, store: &Store) {
        if self.handle.is_finished() {
            let _ = self.handle.await;
            return;
        }
        self.cancel.cancel();
        let _ = self.handle.await;
        let _ = store.state(&self.id, "cancelled");
    }
}
async fn event(tx: &Sender, kind: i32, text: Option<&str>) -> Result<()> {
    tx.send(
        92,
        VoiceAssistantEventResponse {
            event_type: kind,
            data: text
                .map(|s| {
                    vec![VoiceAssistantEventData {
                        name: "text".into(),
                        value: s.into(),
                    }]
                })
                .unwrap_or_default(),
        },
    )
    .await
}
async fn speech(root: &std::path::Path, id: &str, text: &str) -> Result<Vec<u8>> {
    ensure!(cfg!(windows), "Windows SAPI requires Windows");
    let input = root.join("replies").join(format!("{id}.txt"));
    let output = root.join("replies").join(format!("{id}.wav"));
    let script = root.join("data/sapi.ps1");
    tokio::fs::write(&script, include_str!("sapi.ps1")).await?;
    tokio::fs::write(&input, text).await?;
    let mut cmd = tokio::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-File",
    ])
    .arg(&script)
    .arg("-TextPath")
    .arg(&input)
    .arg("-OutputPath")
    .arg(&output)
    .kill_on_drop(true)
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let r = tokio::time::timeout(Duration::from_secs(40), cmd.status()).await;
    let _ = tokio::fs::remove_file(input).await;
    ensure!(r??.success(), "SAPI synthesis failed");
    audio::pcm(&tokio::fs::read(output).await?)
}
fn launch(
    rt: Arc<Runtime>,
    text: String,
    recording: Option<String>,
    tx: Option<Sender>,
) -> Result<Job> {
    let id = uuid::Uuid::new_v4().to_string();
    rt.store.begin(&id, &text, recording.as_deref())?;
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let job_id = id.clone();
    let handle = tokio::spawn(async move {
        rt.status.write().await.processing = "thinking".into();
        rt.status.write().await.last_error = None;
        let work = async {
            let (heard, answer) = tokio::select! {
                _=token.cancelled()=>return Ok::<(),anyhow::Error>(()),
                r=tokio::time::timeout(Duration::from_secs(180),agent::answer(&rt.config,&rt.store,&rt.root,&text,recording.as_deref()))=>r??,
            };
            {
                let mut s = rt.status.write().await;
                s.heard = heard.clone();
                s.reply = answer.clone();
            }
            // Persist the answer before attempting speech; playback failure remains visible.
            rt.store.finish(&job_id, &heard, &answer, "answered")?;
            if let Some(tx) = &tx {
                event(tx, 6, None).await?;
                rt.status.write().await.processing = "creating speech".into();
                let pcm = tokio::select! { _=token.cancelled()=>return Ok::<(),anyhow::Error>(()), r=speech(&rt.root,&job_id,&answer)=>r? };
                if token.is_cancelled() {
                    return Ok(());
                }
                event(tx, 7, Some(&answer)).await?;
                event(tx, 98, None).await?;
                rt.status.write().await.processing = "speaking on Dot".into();
                for chunk in pcm.chunks(1024) {
                    if token.is_cancelled() {
                        break;
                    }
                    tx.send(
                        106,
                        VoiceAssistantAudio {
                            data: chunk.to_vec(),
                            ..Default::default()
                        },
                    )
                    .await?;
                    tokio::select! { _=token.cancelled()=>break, _=tokio::time::sleep(Duration::from_secs_f64(chunk.len() as f64/32000.*0.8))=>{} }
                }
                event(tx, 99, None).await?;
            }
            if !token.is_cancelled() {
                rt.store.finish(&job_id, &heard, &answer, "complete")?;
            }
            Ok::<(), anyhow::Error>(())
        };
        // Dropping inference is safe. Never abort an in-progress encrypted write.
        let outcome = work.await;
        if outcome.is_err() {
            let _ = rt.store.state(&job_id, "failed");
            rt.status.write().await.last_error = Some(
                "Assistant or playback failed; verify Ollama, model tool support, and SAPI".into(),
            );
            if let Some(tx) = &tx {
                let _ = tx
                    .send(
                        92,
                        VoiceAssistantEventResponse {
                            event_type: 0,
                            data: vec![VoiceAssistantEventData {
                                name: "code".into(),
                                value: "local_assistant".into(),
                            }],
                        },
                    )
                    .await;
            }
        }
        if let Some(tx) = &tx {
            let _ = event(tx, 2, None).await;
        }
        rt.status.write().await.processing = "idle".into();
    });
    Ok(Job { cancel, handle, id })
}
async fn finish(
    rt: &Arc<Runtime>,
    capture: &mut Option<Capture>,
    tx: Option<Sender>,
) -> Result<Option<Job>> {
    let Some(c) = capture.take() else {
        return Ok(None);
    };
    {
        let mut s = rt.status.write().await;
        s.listening = false;
        s.audio_bytes = 0;
        s.level = 0.;
    }
    if let Some(t) = &tx {
        event(t, 12, None).await?;
    }
    if c.pcm.is_empty() || !rt.config.assistant_enabled {
        if !c.pcm.is_empty() {
            let name = format!("{}.wav", uuid::Uuid::new_v4());
            tokio::fs::write(rt.root.join("recordings").join(name), audio::wav(&c.pcm)?).await?;
        }
        if let Some(t) = &tx {
            event(t, 2, None).await?;
        }
        return Ok(None);
    }
    let name = format!("{}.wav", uuid::Uuid::new_v4());
    tokio::fs::write(rt.root.join("recordings").join(&name), audio::wav(&c.pcm)?).await?;
    if let Some(t) = &tx {
        event(t, 4, Some("")).await?;
        event(t, 5, None).await?;
    }
    Ok(Some(launch(rt.clone(), String::new(), Some(name), tx)?))
}

pub async fn run(
    rt: Arc<Runtime>,
    mut commands: mpsc::Receiver<Command>,
    shutdown: CancellationToken,
) {
    let mut job: Option<Job> = None;
    loop {
        if shutdown.is_cancelled() {
            break;
        }
        let result = session(rt.clone(), &mut commands, &shutdown, &mut job).await;
        {
            let mut s = rt.status.write().await;
            s.connected = false;
            s.can_start = false;
            s.listening = false;
            s.audio_bytes = 0;
            s.level = 0.;
            if result.is_err() {
                s.last_error = Some("Device connection unavailable; retrying".into());
            }
        }
        if let Some(j) = job.take() {
            j.cancel(&rt.store).await;
        }
        tokio::select! {_=shutdown.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(3))=>{}}
    }
}
async fn session(
    rt: Arc<Runtime>,
    commands: &mut mpsc::Receiver<Command>,
    shutdown: &CancellationToken,
    job: &mut Option<Job>,
) -> Result<()> {
    let enabled = rt.config.device_enabled
        && !rt.config.dot_host.is_empty()
        && !rt.config.noise_psk.is_empty();
    tracing::debug!(enabled, "starting device session");
    let mut wire: Option<Wire> = None;
    let mut tx: Option<Sender> = None;
    let mut connecting: Option<JoinHandle<Result<Wire>>> = None;
    let mut retry = Instant::now() - Duration::from_secs(4);
    let mut capture: Option<Capture> = None;
    let mut button: Option<ButtonCommandRequest> = None;
    let mut pending: Option<(String, Instant)> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut ping = Instant::now();
    let mut received = Instant::now();
    loop {
        tokio::select! {
            _=shutdown.cancelled()=>return Ok(()),
            _=tick.tick()=> {
                if enabled && wire.is_none() && connecting.is_none() && retry.elapsed()>Duration::from_secs(3) {
                    tracing::debug!("connecting to device");
                    let c=rt.config.clone();
                    connecting=Some(tokio::spawn(async move {tokio::time::timeout(Duration::from_secs(10),Wire::connect_port(&c.dot_host,c.dot_port,&c.noise_psk)).await?}));
                }
                if connecting.as_ref().is_some_and(|j|j.is_finished()) {
                    match connecting.take().unwrap().await? {
                        Ok(w)=>{
                            tracing::debug!("device encryption ready");
                            w.tx.send(1,HelloRequest{client_info:"Echo Rust Receiver".into(),api_version_major:1,api_version_minor:10,..Default::default()}).await?;
                            tx=Some(w.tx.clone());wire=Some(w);received=Instant::now();
                        },
                        Err(_)=>{tracing::debug!("device connection attempt failed");rt.status.write().await.last_error=Some("Device connection unavailable; retrying".into());retry=Instant::now();}
                    }
                }
                if job.as_ref().is_some_and(|j|j.handle.is_finished()) { let j=job.take().unwrap(); let _=j.handle.await; }
                if capture.as_ref().is_some_and(|c|c.expired(&rt.config)) {
                        *job=finish(&rt,&mut capture,tx.clone()).await?;
                    }
                if pending.as_ref().is_some_and(|(_,t)|t.elapsed()>Duration::from_secs(10)) {
                    pending=None; rt.status.write().await.processing="idle".into();
                    rt.status.write().await.last_error=Some("Dot did not acknowledge the requested turn".into());
                }
                if let Some(t)=&tx {
                    ensure!(received.elapsed()<Duration::from_secs(45),"device heartbeat timed out");
                    if ping.elapsed()>Duration::from_secs(15) {t.raw(7,&[]).await?;ping=Instant::now();}
                }
            },
            command=commands.recv()=>{
                let Some(command)=command else {return Ok(())};
                let busy=capture.is_some() || job.is_some() || pending.is_some();
                match command {
                    Command::Ask{text,speak,reply}=>{
                        if busy {let _=reply.send(Err("Finish the current turn first".into()));continue;}
                        if !rt.config.assistant_enabled {let _=reply.send(Err("Assistant is disabled".into()));continue;}
                        if speak {
                            if let (Some(t),Some(b))=(&tx,button) {
                                pending=Some((text,Instant::now()));rt.status.write().await.processing="waiting for Dot".into();
                                t.send(62,b).await?;let _=reply.send(Ok("accepted".into()));
                            } else {let _=reply.send(Err("Dot is not ready".into()));}
                        } else {
                            match launch(rt.clone(),text,None,None) {Ok(j)=>{let id=j.id.clone();*job=Some(j);let _=reply.send(Ok(id));},Err(_)=>{let _=reply.send(Err("History database unavailable".into()));}}
                        }
                    },
                    Command::Wake(reply)=>{
                        if busy {let _=reply.send(Err("Finish the current turn first".into()));continue;}
                        if let (Some(t),Some(b))=(&tx,button) {t.send(62,b).await?; pending=Some((String::new(),Instant::now()));let _=reply.send(Ok("accepted".into()));}
                        else {let _=reply.send(Err("Dot is not ready".into()));}
                    },
                    Command::Stop(reply)=>{
                        pending=None;
                        if capture.is_some() {*job=finish(&rt,&mut capture,tx.clone()).await?;}
                        else if let Some(j)=job.take() {j.cancel(&rt.store).await;}
                        let _=reply.send(Ok("stopped".into()));
                    }
                }
            },
            incoming=async {match &mut wire {Some(w)=>w.rx.recv().await,None=>std::future::pending().await}}=>{
                let (id,bytes)=incoming.ok_or_else(||anyhow::anyhow!("connection ended"))??;
                tracing::debug!(message_id=id,"received device message");
                received=Instant::now();let t=tx.as_ref().unwrap();
                match id {
                    2=>{
                        let hello=HelloResponse::decode(bytes.as_slice())?;
                        ensure!(hello.api_version_major<=2,"unsupported device API version");
                        // Modern ESPHome omits a successful password-auth response.
                        // Noise already authenticated the peer; proceed after Hello.
                        t.raw(3,&[]).await?;
                        t.raw(9,&[]).await?;t.raw(11,&[]).await?;
                        t.send(89,SubscribeVoiceAssistantRequest{subscribe:true,flags:1 << 2}).await?;
                        t.raw(121,&[]).await?;let mut s=rt.status.write().await;s.connected=true;s.last_error=None;
                    },
                    4=>{
                        let auth=AuthenticationResponse::decode(bytes.as_slice())?;
                        ensure!(!auth.invalid_password,"device authentication rejected");
                    },
                    5=>{t.raw(6,&[]).await?;return Ok(())},
                    7=>t.raw(8,&[]).await?,
                    10=>{let info=DeviceInfoResponse::decode(bytes.as_slice())?;rt.status.write().await.device=if info.friendly_name.is_empty(){info.name}else{info.friendly_name};},
                    61=>{let b=ListEntitiesButtonResponse::decode(bytes.as_slice())?;
                        if b.name=="Wake" && button.is_none_or(|old|b.device_id<old.device_id) {button=Some(ButtonCommandRequest{key:b.key,device_id:b.device_id});rt.status.write().await.can_start=true;}},
                    90=>{
                        let request=VoiceAssistantRequest::decode(bytes.as_slice())?;
                        if request.start {
                            if let Some(j)=job.take() {j.cancel(&rt.store).await;}
                            capture=None;
                            t.send(91,VoiceAssistantResponse{port:0,error:false}).await?;
                            event(t,1,None).await?;event(t,3,None).await?;
                            let text=pending.take().map(|(s,_)|s).filter(|s|!s.is_empty());
                            if let Some(text)=text {event(t,12,None).await?;event(t,4,Some(&text)).await?;event(t,5,None).await?;*job=Some(launch(rt.clone(),text,None,Some(t.clone()))?);}
                            else {capture=Some(Capture::new());rt.status.write().await.listening=true;}
                        } else {
                            // Device abort cancels the current turn; audio.end completes capture normally.
                            capture=None;if let Some(j)=job.take(){j.cancel(&rt.store).await;}
                            rt.status.write().await.listening=false;event(t,2,None).await?;
                        }
                    },
                    106=>{
                        let a=VoiceAssistantAudio::decode(bytes.as_slice())?;
                        if let Some(c)=&mut capture {
                            let (level,first_voice)=c.ingest(&a,&rt.config);
                            if first_voice {event(t,11,None).await?;}
                            {let mut s=rt.status.write().await;s.audio_bytes=c.pcm.len();s.level=level;}
                            if a.end || c.pcm.len()>=rt.config.max_seconds as usize*32000 {*job=finish(&rt,&mut capture,Some(t.clone())).await?;}
                        }
                    },
                    122=>{let v=VoiceAssistantConfigurationResponse::decode(bytes.as_slice())?;rt.status.write().await.wake_words=v.available_wake_words.into_iter().filter(|w|v.active_wake_words.contains(&w.id)).map(|w|w.wake_word).collect();},
                    _=>{}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_is_bounded_and_alternate_channel_is_not_interleaved() {
        let config = Config {
            max_seconds: 1,
            ..Config::default()
        };
        let mut c = Capture::new();
        let audio = VoiceAssistantAudio {
            data: vec![0, 64, 255],
            data2: vec![0, 128, 0, 128],
            end: false,
        };
        let (_, started) = c.ingest(&audio, &config);
        assert!(started);
        assert_eq!(c.pcm, vec![0, 64]);
        c.ingest(
            &VoiceAssistantAudio {
                data: vec![0; 64000],
                ..Default::default()
            },
            &config,
        );
        assert_eq!(c.pcm.len(), 32000);
        c.ingest(&audio, &config);
        assert_eq!(c.pcm.len(), 32000);
    }
    #[test]
    fn capture_ends_on_wall_clock_limit_or_silence_after_speech() {
        let config = Config {
            max_seconds: 2,
            silence_seconds: 0.1,
            ..Config::default()
        };
        let mut c = Capture::new();
        c.last_voice = Instant::now() - Duration::from_secs(1);
        assert!(!c.expired(&config));
        c.speech = true;
        assert!(c.expired(&config));
        c.speech = false;
        c.started = Instant::now() - Duration::from_secs(3);
        assert!(c.expired(&config));
    }
    #[tokio::test]
    async fn cancellation_drops_pending_inference_and_persists_state() {
        use axum::{Json, Router, routing::post};
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("recordings")).unwrap();
        let wav = audio::wav(&[0, 0, 1, 0]).unwrap();
        std::fs::write(dir.path().join("recordings/test.wav"), wav).unwrap();
        let (entered, wait) = oneshot::channel();
        let entered = Arc::new(tokio::sync::Mutex::new(Some(entered)));
        let fake = Router::new().route(
            "/api/chat",
            post(move || {
                let entered = entered.clone();
                async move {
                    if let Some(tx) = entered.lock().await.take() {
                        let _ = tx.send(());
                    }
                    std::future::pending::<Json<serde_json::Value>>().await
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, fake).await.unwrap() });
        let db = Store::open(&dir.path().join("history.sqlite3")).unwrap();
        let (rt, _rx) = Runtime::new(
            Config {
                ollama_url: url,
                ..Config::default()
            },
            dir.path().into(),
            db.clone(),
        );
        let job = launch(rt.clone(), String::new(), Some("test.wav".into()), None).unwrap();
        tokio::time::timeout(Duration::from_secs(2), wait)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), job.cancel(&db))
            .await
            .unwrap();
        assert_eq!(db.history(1).unwrap()[0].state, "cancelled");
        assert_eq!(rt.status.read().await.processing, "idle");
        server.abort();
    }
}
