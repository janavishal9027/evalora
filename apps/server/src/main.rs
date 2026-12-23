//! The Evalora server: API, web app and background worker in one process.

mod config;

use std::net::SocketAddr;

use anyhow::Context;
use evalora_api::{AppState, router, run_worker};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Values already in the environment win over the file.
    let _ = dotenvy::dotenv();
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn,tower_http::trace::on_request=warn"));
    let logs = tracing_subscriber::fmt().with_env_filter(filter);
    if config::text("LOG_FORMAT").as_deref() == Some("json") {
        logs.json().init()
    } else {
        logs.init()
    }

    let settings = config::load()?;
    let services = settings.connect().await?;
    services.db.migrate().await.context("could not apply database migrations")?;
    let state = AppState::new(settings.api, services)?;
    let worker = tokio::spawn(run_worker(state.clone()));

    let listener = TcpListener::bind(settings.bind).await.context("could not open BIND_ADDR")?;
    tracing::info!(address = %listener.local_addr()?, url = state.config().public_url, "Evalora is ready");
    axum::serve(listener, router(state).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown())
        .await?;
    // Unfinished jobs were claimed in the database and are retried after a restart.
    worker.abort();
    Ok(())
}

async fn shutdown() {
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::warn!(%error, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = terminate => {}
    }
    tracing::info!("shutting down");
}
