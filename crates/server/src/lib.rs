//! Hi-Lo game server.

pub mod config;
pub mod ctx;
pub mod db;
pub mod http;
pub mod room;
pub mod view;
pub mod ws;

use std::future::Future;
use std::sync::Arc;

use tokio::net::TcpListener;

pub use config::Config;
pub use ctx::AppCtx;

/// Serve until `shutdown` resolves, then persist every loaded room.
pub async fn serve(
    listener: TcpListener,
    ctx: Arc<AppCtx>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    ctx.spawn_purger();
    let app = http::router(ctx.clone());
    axum::serve(listener, app).with_graceful_shutdown(shutdown).await?;
    ctx.shutdown().await;
    Ok(())
}
