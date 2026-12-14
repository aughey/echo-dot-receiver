use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use echo_dot_receiver::{
    agent, audio,
    config::Config,
    protocol,
    receiver::{Command, Runtime},
    store::Store,
    tools::Tools,
    web,
};
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

#[test]
fn wav_round_trip_and_original_media_payload() {
    let pcm = vec![0, 0, 255, 127, 0, 128, 1, 0];
    let wav = audio::wav(&pcm).unwrap();
    assert_eq!(audio::pcm(&wav).unwrap(), pcm);
    assert!(audio::wav(&[1]).is_err());
    let message = agent::audio_message(&wav);
    assert_eq!(
        STANDARD
            .decode(message["images"][0].as_str().unwrap())
            .unwrap(),
        wav
    );
    assert!(message.get("audios").is_none());
    assert!((audio::level(&[255, 127]) - 0.9999695).abs() < 0.0001);
}
#[test]
fn durable_history_and_crash_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.sqlite3");
    {
        let db = Store::open(&path).unwrap();
        db.begin("complete", "hello", None).unwrap();
        db.finish("complete", "", "world", "complete").unwrap();
        db.begin("inflight", "pending", Some("example.wav"))
            .unwrap();
        db.tool(
            "current_time",
            "{}",
            "{\"utc\":\"2026-12-13T00:00:00Z\"}",
            true,
        )
        .unwrap();
    }
    let db = Store::open(&path).unwrap();
    let h = db.history(1000).unwrap();
    assert_eq!(h.len(), 2);
    assert_eq!(h[0].state, "interrupted");
    assert_eq!(h[1].answer, "world");
    db.state("complete", "cancelled").unwrap();
    assert_eq!(db.history(2).unwrap()[1].answer, "world");
    let c = rusqlite::Connection::open(path).unwrap();
    assert_eq!(
        c.query_row("SELECT count(*) FROM tool_calls", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
}
#[test]
fn packet_lengths_are_validated() {
    assert!(protocol::decode_packet(&[0, 7, 0, 1]).is_err());
    assert_eq!(protocol::decode_packet(&[0, 7, 0, 0]).unwrap(), (7, vec![]));
}
fn fixture() -> (
    tempfile::TempDir,
    std::sync::Arc<Runtime>,
    axum::Router,
    tokio::sync::mpsc::Receiver<Command>,
) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("recordings")).unwrap();
    let db = Store::open(&dir.path().join("test.sqlite3")).unwrap();
    let tools = Tools::new(db.clone()).unwrap();
    let c = Config {
        noise_psk: "TEST-SECRET-MUST-NOT-LEAK".into(),
        device_enabled: false,
        ..Config::default()
    };
    let (rt, rx) = Runtime::new(c, dir.path().into(), db);
    let app = web::router(rt.clone(), tools, CancellationToken::new());
    (dir, rt, app, rx)
}
fn request(method: &str, path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:8765")
}
#[tokio::test]
async fn status_has_no_key_and_cross_origin_requests_are_rejected() {
    let (_dir, _rt, app, _rx) = fixture();
    let r = app
        .clone()
        .oneshot(request("GET", "/api/status").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let b = to_bytes(r.into_body(), 16384).await.unwrap();
    let text = String::from_utf8(b.to_vec()).unwrap();
    assert!(!text.contains("TEST-SECRET"));
    assert!(!text.contains("noise_psk"));
    let r = app
        .clone()
        .oneshot(
            request("POST", "/api/wake")
                .header("origin", "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let r = app
        .oneshot(
            Request::builder()
                .uri("/api/history")
                .header("host", "evil.example:8765")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}
#[tokio::test]
async fn recording_path_cannot_escape_and_missing_files_are_404() {
    let (dir, _rt, app, _rx) = fixture();
    std::fs::write(dir.path().join("outside.wav"), b"secret").unwrap();
    assert!(
        web::recording_path(dir.path(), "../outside.wav")
            .await
            .is_err()
    );
    assert!(
        web::recording_path(dir.path(), "..\\outside.wav")
            .await
            .is_err()
    );
    assert!(
        web::recording_path(dir.path(), "C:outside.wav")
            .await
            .is_err()
    );
    let r = app
        .oneshot(
            request("GET", "/recordings/missing.wav")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
}
#[tokio::test]
async fn requests_validate_input_and_receiver_reports_conflicts() {
    let (_dir, rt, app, rx) = fixture();
    let stop = CancellationToken::new();
    let worker = tokio::spawn(echo_dot_receiver::receiver::run(rt, rx, stop.clone()));
    for text in ["", "   "] {
        let r = app
            .clone()
            .oneshot(
                request("POST", "/api/ask")
                    .header("content-type", "application/json")
                    .body(Body::from(serde_json::json!({"text":text}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }
    let r = app
        .oneshot(
            request("POST", "/api/ask")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"text":"hello","speak":true}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    stop.cancel();
    worker.await.unwrap();
}
#[tokio::test]
async fn mcp_initialization_discovery_and_audited_time_over_http() {
    use rmcp::{
        ServiceExt, model::CallToolRequestParams, transport::StreamableHttpClientTransport,
    };
    let (dir, rt, _app, _rx) = fixture();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let db = rt.store.clone();
    let (rt, _rx) = Runtime::new(
        Config {
            port,
            device_enabled: false,
            ..Config::default()
        },
        dir.path().into(),
        db.clone(),
    );
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    let app = web::router(rt, Tools::new(db).unwrap(), cancel.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(signal.cancelled_owned())
            .await
            .unwrap()
    });
    let service = ()
        .serve(StreamableHttpClientTransport::from_uri(format!(
            "http://127.0.0.1:{port}/mcp"
        )))
        .await
        .unwrap();
    let tools = service.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 3);
    assert!(!tools.iter().any(|t| t.name == "arithmetic"));
    assert!(tools.iter().any(|t| t.name == "weather"));
    assert!(tools.iter().any(|t| t.name == "web_search"));
    let result = service
        .call_tool(CallToolRequestParams {
            name: "current_time".into(),
            arguments: Some(serde_json::Map::new()),
            meta: None,
            task: None,
        })
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
    assert!(serde_json::to_string(&result).unwrap().contains("utc"));
    let c = rusqlite::Connection::open(dir.path().join("test.sqlite3")).unwrap();
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM tool_calls WHERE name='current_time' AND success=1",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    service.cancel().await.unwrap();
    cancel.cancel();
    server.await.unwrap();
}
