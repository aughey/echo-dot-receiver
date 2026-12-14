use echo_dot_receiver::{
    config::Config,
    receiver::{self, Runtime},
    store::Store,
    tools::Tools,
    web,
};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "echo_dot_receiver=info".into()),
        )
        .init();
    let root = std::env::current_dir()?;
    let config = Config::load(&root)?;
    for dir in ["data", "recordings", "replies"] {
        tokio::fs::create_dir_all(root.join(dir)).await?;
    }
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("data/receiver.lock"))?;
    lock.try_lock()
        .map_err(|_| anyhow::anyhow!("Another Rust receiver is using this data directory"))?;
    let listener = tokio::net::TcpListener::bind(config.address()).await?;
    let store = Store::open(&root.join("data/history.sqlite3"))?;
    let tools = Tools::new(store.clone())?;
    let (rt, rx) = Runtime::new(config, root, store);
    let shutdown = CancellationToken::new();
    let app = web::router(rt.clone(), tools, shutdown.clone());
    let worker = tokio::spawn(receiver::run(rt, rx, shutdown.clone()));
    tracing::info!("Receiver dashboard: http://{}", listener.local_addr()?);
    let signal = shutdown.clone();
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            signal.cancel();
        })
        .await?;
    shutdown.cancel();
    worker.await?;
    drop(lock);
    Ok(())
}
