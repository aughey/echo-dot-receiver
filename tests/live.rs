//! Opt-in checks against this installation. Never run on CI or without local models.
use echo_dot_receiver::{agent, config::Config, store::Store};

#[tokio::test]
#[ignore = "Requires local Ollama Gemma audio model and an existing test WAV"]
async fn saved_audio_is_understood_by_local_gemma() {
    let name =
        std::env::var("ECHO_TEST_WAV").expect("Set ECHO_TEST_WAV to a basename in recordings/");
    let root = std::env::current_dir().unwrap();
    echo_dot_receiver::web::recording_path(&root, &name)
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(&dir.path().join("history.sqlite3")).unwrap();
    let mut config = Config::load(&root).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    config.port = listener.local_addr().unwrap().port();
    let (rt, _rx) =
        echo_dot_receiver::receiver::Runtime::new(config.clone(), root.clone(), db.clone());
    let cancel = tokio_util::sync::CancellationToken::new();
    let signal = cancel.clone();
    let app = echo_dot_receiver::web::router(
        rt,
        echo_dot_receiver::tools::Tools::new(db.clone()).unwrap(),
        cancel.clone(),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(signal.cancelled_owned())
            .await
            .unwrap()
    });
    let (heard, answer) = agent::answer(&config, &db, &root, "", Some(&name))
        .await
        .unwrap();
    assert!(!heard.trim().is_empty());
    assert!(!answer.trim().is_empty());
    cancel.cancel();
    server.await.unwrap();
    // Do not print private utterances or model interpretations.
}

#[tokio::test]
#[ignore = "Contacts the public Open-Meteo API"]
async fn weather_provider_returns_forecast_over_mcp() {
    use echo_dot_receiver::tools::Tools;
    use rmcp::{ServiceExt, model::CallToolRequestParams};
    let dir = tempfile::tempdir().unwrap();
    let db = Store::open(&dir.path().join("history.sqlite3")).unwrap();
    let (client, server) = tokio::io::duplex(65536);
    let server = tokio::spawn(async move {
        let s = Tools::new(db).unwrap().serve(server).await.unwrap();
        s.waiting().await.unwrap();
    });
    let client = ().serve(client).await.unwrap();
    let result = client
        .call_tool(CallToolRequestParams {
            name: "weather".into(),
            arguments:
                serde_json::json!({"location":"Chicago","country_code":"US","region":"Illinois"})
                    .as_object()
                    .cloned(),
            meta: None,
            task: None,
        })
        .await
        .unwrap();
    assert_ne!(result.is_error, Some(true));
    assert!(serde_json::to_string(&result).unwrap().contains("forecast"));
    client.cancel().await.unwrap();
    server.await.unwrap();
}
