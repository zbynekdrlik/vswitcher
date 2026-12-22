//! The door to the mixer for everybody else: HTTP, WebSocket and the description of both.
//!
//! The server owns nothing of the state. It passes requests through a [`Link`] to whoever owns
//! the mixer: the simulator now, the engine later.

mod docs;
mod http;
mod link;
mod reply;
mod ws;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use tokio::net::TcpListener;

pub use link::{Link, Request, Watch};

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

pub fn router(identity: Identity, link: Link) -> Router {
    let app: App = Arc::new(Shared {
        link,
        identity,
        started: Instant::now(),
    });
    http::routes(app)
}

/// Serves until `stop` is ready.
pub async fn serve(
    listener: TcpListener,
    router: Router,
    stop: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .with_graceful_shutdown(stop)
        .await
}
