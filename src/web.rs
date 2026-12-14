use crate::{
    receiver::{Command, Runtime},
    tools::Tools,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpService, session::local::LocalSessionManager,
};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub fn router(rt: Arc<Runtime>, tools: Tools, shutdown: CancellationToken) -> Router {
    let service = StreamableHttpService::new(
        move || Ok(tools.clone()),
        LocalSessionManager::default().into(),
        rmcp::transport::streamable_http_server::StreamableHttpServerConfig {
            cancellation_token: shutdown,
            ..Default::default()
        },
    );
    Router::new()
        .route(
            "/",
            get(|| async { Html(include_str!("../web/index.html")) }),
        )
        .route("/healthz", get(|| async { Json(json!({"ok":true})) }))
        .route("/api/status", get(status))
        .route("/api/history", get(history))
        .route("/api/ask", post(ask))
        .route("/api/wake", post(wake))
        .route("/api/stop", post(stop))
        .route("/recordings/{name}", get(recording))
        .nest_service("/mcp", service)
        .layer(DefaultBodyLimit::max(16384))
        .layer(tower_http::limit::RequestBodyLimitLayer::new(16384))
        .layer(middleware::from_fn_with_state(rt.clone(), local_only))
        .with_state(rt)
}
async fn local_only(State(rt): State<Arc<Runtime>>, req: Request, next: Next) -> Response {
    let allowed = [
        format!("127.0.0.1:{}", rt.config.port),
        format!("localhost:{}", rt.config.port),
    ];
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|s| s.to_str().ok());
    if !host.is_some_and(|h| allowed.iter().any(|a| a == h)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(origin) = req.headers().get(header::ORIGIN)
        && !origin
            .to_str()
            .ok()
            .is_some_and(|o| allowed.iter().any(|a| o == format!("http://{a}")))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req
        .headers()
        .get("sec-fetch-site")
        .is_some_and(|s| s == "cross-site")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(req).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    response
        .headers_mut()
        .insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY,"default-src 'self'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; media-src 'self'; frame-ancestors 'none'; base-uri 'none'".parse().unwrap());
    response
}
async fn status(State(rt): State<Arc<Runtime>>) -> Json<serde_json::Value> {
    Json(
        json!({"receiver":rt.status.read().await.clone(),"model":rt.config.ollama_model,
        "agent_model":rt.config.agent_model,"input_mode":"direct_audio","assistant_enabled":rt.config.assistant_enabled,
        "web_search_configured":std::env::var("LANGSEARCH_API_KEY").is_ok_and(|s|!s.trim().is_empty())}),
    )
}
async fn history(State(rt): State<Arc<Runtime>>) -> Response {
    match rt.store.history(100) {
        Ok(turns) => Json(json!({"turns":turns})).into_response(),
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "History unavailable").into_response(),
    }
}
#[derive(Deserialize)]
struct Ask {
    text: String,
    #[serde(default = "speak_default")]
    speak: bool,
}
fn speak_default() -> bool {
    true
}
async fn dispatch(
    rt: &Runtime,
    make: impl FnOnce(oneshot::Sender<Result<String, String>>) -> Command,
) -> Response {
    let (tx, rx) = oneshot::channel();
    if rt.commands.try_send(make(tx)).is_err() {
        return (StatusCode::SERVICE_UNAVAILABLE, "Receiver busy").into_response();
    }
    match tokio::time::timeout(std::time::Duration::from_secs(12), rx).await {
        Ok(Ok(Ok(id))) => (StatusCode::ACCEPTED, Json(json!({"ok":true,"id":id}))).into_response(),
        Ok(Ok(Err(e))) => (StatusCode::CONFLICT, Json(json!({"error":e}))).into_response(),
        _ => (StatusCode::SERVICE_UNAVAILABLE, "Receiver unavailable").into_response(),
    }
}
async fn ask(State(rt): State<Arc<Runtime>>, Json(p): Json<Ask>) -> Response {
    if p.text.trim().is_empty() || p.text.chars().count() > 2000 {
        return (StatusCode::BAD_REQUEST, "Enter 1 to 2000 characters").into_response();
    }
    dispatch(&rt, |reply| Command::Ask {
        text: p.text.trim().into(),
        speak: p.speak,
        reply,
    })
    .await
}
async fn wake(State(rt): State<Arc<Runtime>>) -> Response {
    dispatch(&rt, Command::Wake).await
}
async fn stop(State(rt): State<Arc<Runtime>>) -> Response {
    dispatch(&rt, Command::Stop).await
}
pub async fn recording_path(
    root: &std::path::Path,
    name: &str,
) -> anyhow::Result<std::path::PathBuf> {
    anyhow::ensure!(
        name.ends_with(".wav") && !name.contains(['/', '\\', ':']) && !name.starts_with('.'),
        "invalid filename"
    );
    let dir = tokio::fs::canonicalize(root.join("recordings")).await?;
    let path = tokio::fs::canonicalize(dir.join(name)).await?;
    anyhow::ensure!(
        path.parent() == Some(dir.as_path()) && path.is_file(),
        "invalid recording path"
    );
    Ok(path)
}
async fn recording(State(rt): State<Arc<Runtime>>, Path(name): Path<String>) -> Response {
    let result = async {
        let path = recording_path(&rt.root, &name).await?;
        Ok::<_, anyhow::Error>(tokio::fs::read(path).await?)
    }
    .await;
    match result {
        Ok(data) => ([(header::CONTENT_TYPE, "audio/wav")], Body::from(data)).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
