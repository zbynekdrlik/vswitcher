//! The door to vswitcher for everybody else: HTTP, WebSocket and the description of both.
//!
//! The server owns nothing of the state. It passes requests through a [`Link`] to whoever owns vswitcher: the
//! engine in another process, or the simulator in the same one. How it does that, and which pages may ask, is the
//! [`Door`] of `wstack-state`; what is asked for is here.

mod ears;
mod http;
mod live;
mod machine;
mod page;
mod parts;
mod rig;
mod stream;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::Router;
use axum::serve::ListenerExt;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::oneshot;
use tokio::time::sleep;
use tracing::{info, warn};
use vs_api::{Command, Vswitcher};
use vs_link::{Ask, Link};
use wstack_state::Door;

pub use ears::Sound;
pub use machine::{Identity, Machine};
pub use page::Files;
pub use parts::Parts;
pub use stream::follow_stream;

/// What the server says about itself, and what it has beside the link.
pub struct About {
    pub version: String,
    pub machine: Identity,
    /// What can be switched off here. `None` when nothing can.
    pub parts: Option<Parts>,
    /// The page for a browser.
    pub page: Option<Files>,
    /// The socket at which `vswitcher-live` gives the multiview for the page, with the cameras beside it. `None` when
    /// nobody does.
    pub multiview: Option<PathBuf>,
    /// Whom the sound of the program comes from, for the pages that want to hear it. `None` when nobody has it.
    pub sound: Option<Sound>,
}

impl About {
    /// On a machine with this name, with the page that this program was built with.
    pub fn new(version: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            version: version.into(),
            machine: Identity::Known(Machine {
                name: name.into(),
                addresses: Vec::new(),
            }),
            parts: None,
            page: page::built_in(),
            multiview: None,
            sound: None,
        }
    }
}

pub(crate) struct Shared {
    door: Door<Vswitcher<Ask>>,
    about: About,
    ears: ears::Ears,
    live: live::Live,
    /// Another one with every start.
    run_id: String,
    started: Instant,
}

impl Shared {
    fn link(&self) -> &Link {
        self.door.link()
    }
}

pub(crate) type App = Arc<Shared>;

/// Has to be called inside of tokio.
pub fn router(about: About, link: Link) -> Router {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    let live = live::Live::new(about.multiview.as_deref(), &link);
    let ears = ears::Ears::new(about.sound.clone());
    let door = Door::new(link)
        .domains(&["newlevel.media"])
        // It comes every second. What it changes can be seen in the state.
        .quiet(|command| matches!(command, Command::Recorder(_)));
    let app: App = Arc::new(Shared {
        door,
        ears,
        live,
        about,
        run_id: format!("{:x}", since.unwrap_or_default().as_nanos()),
        started: Instant::now(),
    });
    http::routes(app)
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
    // Each small message goes at once. Otherwise the second of two waits until the client's computer has confirmed the
    // first, and when messages follow each other quickly that takes 40 ms.
    let listener = listener.tap_io(|stream| {
        if let Err(e) = stream.set_nodelay(true) {
            warn!("the messages of a connection may come late: {e}");
        }
    });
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
