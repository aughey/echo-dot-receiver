use axum::{Json, Router, routing::post};
use echo_dot_receiver::{
    agent, audio, config::Config, receiver::Runtime, store::Store, tools::Tools, web,
};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn rig_executes_mcp_tool_and_returns_result_to_ollama() {
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(&dir.path().join("history.sqlite3")).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    let (rt, _rx) = Runtime::new(
        Config {
            port,
            device_enabled: false,
            ..Config::default()
        },
        dir.path().into(),
        db.clone(),
    );
    let app = web::router(rt, Tools::new(db.clone()).unwrap(), cancel.clone());
    let mcp = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(signal.cancelled_owned())
            .await
            .unwrap()
    });
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let ollama=Router::new().route("/api/chat",post(move |Json(p):Json<Value>|{let seen=seen.clone();async move {
        assert_eq!(p["think"],false);assert_eq!(p["options"]["num_ctx"],4096);
        let n=seen.fetch_add(1,Ordering::SeqCst);
        let message=if n==0 {
            assert!(p["tools"].as_array().unwrap().iter().any(|t|t["function"]["name"]=="current_time"));
            json!({"role":"assistant","content":"","tool_calls":[{"function":{"name":"current_time","arguments":{}}}]})
        } else {
            assert!(p["messages"].as_array().unwrap().iter().any(|m|m["role"]=="tool" && m["content"].as_str().unwrap_or("").contains("utc")));
            json!({"role":"assistant","content":"The clock reports UTC."})
        };
        Json(json!({"model":"test","created_at":"2026-12-13T00:00:00Z","message":message,"done":true,"total_duration":1,"load_duration":1,"prompt_eval_count":1,"prompt_eval_duration":1,"eval_count":1,"eval_duration":1}))
    }}));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let fake = tokio::spawn(async move { axum::serve(listener, ollama).await.unwrap() });
    let c = Config {
        port,
        ollama_url: url,
        ..Config::default()
    };
    let (_, reply) = agent::answer(&c, &db, dir.path(), "What time is it in UTC?", None)
        .await
        .unwrap();
    assert_eq!(reply, "The clock reports UTC.");
    assert_eq!(count.load(Ordering::SeqCst), 2);
    fake.abort();
    cancel.cancel();
    mcp.await.unwrap();
}

#[tokio::test]
async fn direct_audio_sends_exact_wav_and_reloads_completed_history() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("recordings")).unwrap();
    let bytes = audio::wav(&[0, 0, 1, 0, 2, 0]).unwrap();
    std::fs::write(dir.path().join("recordings/test.wav"), &bytes).unwrap();
    let db = Store::open(&dir.path().join("history.sqlite3")).unwrap();
    db.begin("old", "Remember my name is Sam", None).unwrap();
    db.finish("old", "", "Hello Sam", "complete").unwrap();
    let expected = bytes.clone();
    let app=Router::new().route("/api/chat",post(move |Json(p):Json<Value>|{let expected=expected.clone();async move {
        use base64::Engine;
        assert_eq!(p["think"],false);
        let m=p["messages"].as_array().unwrap();assert!(m.iter().any(|m|m["content"]=="Remember my name is Sam"));
        let user=m.last().unwrap();assert!(user.get("audios").is_none());
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(user["images"][0].as_str().unwrap()).unwrap(),expected);
        assert_eq!(p["format"]["properties"]["heard"]["type"],"string");
        Json(json!({"message":{"content":"{\"heard\":\"What is my name?\",\"answer\":\"Your name is Sam.\",\"needs_tools\":false}"}}))
    }}));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let fake = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let c = Config {
        ollama_url: url,
        ..Config::default()
    };
    let (heard, reply) = agent::answer(&c, &db, dir.path(), "", Some("test.wav"))
        .await
        .unwrap();
    assert_eq!(heard, "What is my name?");
    assert_eq!(reply, "Your name is Sam.");
    fake.abort();
}
