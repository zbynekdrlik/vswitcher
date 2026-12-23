//! The door to vswitcher for everybody else: HTTP, WebSocket and the description of both.
//!
//! The server owns nothing of the state. It passes requests through a [`Link`] to whoever owns
//! vswitcher: the simulator now, the engine later.

mod docs;
mod http;
mod link;
mod origin;
mod page;
mod reply;
mod ws;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;
use tokio::time::sleep;
use tracing::{info, warn};

pub use link::{Link, Reply, Request, Watch};
pub use page::Files;

/// Who the server says it is at `/api/status`.
#[derive(Clone, Debug)]
pub struct Identity {
    pub version: String,
    pub box_name: String,
}

pub(crate) struct Shared {
    link: Link,
    identity: Identity,
    started: Instant,
}

pub(crate) type App = Arc<Shared>;

/// With the page that this program was built with.
pub fn router(identity: Identity, link: Link) -> Router {
    router_with(identity, link, page::built_in())
}

/// With another page, or without one.
pub fn router_with(identity: Identity, link: Link, page: Option<Files>) -> Router {
    let app: App = Arc::new(Shared {
        link,
        identity,
        started: Instant::now(),
    });
    http::routes(app, page)
}

/// Listens at the address and serves until the process is asked to stop.
pub async fn run(listen: SocketAddr, router: Router) -> std::io::Result<()> {
    let listener = TcpListener::bind(listen)
        .await
        .map_err(|e| std::io::Error::new(e.kind(), format!("cannot listen at {listen}: {e}")))?;
    info!("listening at http://{}", listener.local_addr()?);
    let mut stop = signal(SignalKind::terminate())?;
    let stopped = async move {
        tokio::select! {
            _ = stop.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        info!("stopping");
    };
    serve(listener, router, stopped).await
}

/// How long the open requests may still take after the server was asked to stop.
const LAST_REQUESTS: Duration = Duration::from_secs(2);

/// Serves until `stop` is ready.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    let (stopping, stopped) = oneshot::channel();
    let server = axum::serve(listener, service).with_graceful_shutdown(async move {
        stop.await;
        let _ = stopping.send(());
    });
    let too_long = async {
        let _ = stopped.await;
        sleep(LAST_REQUESTS).await;
    };
    tokio::select! {
        ended = server.into_future() => ended,
        () = too_long => {
            warn!("a client did not finish its request in time");
            Ok(())
        }
    }
}
