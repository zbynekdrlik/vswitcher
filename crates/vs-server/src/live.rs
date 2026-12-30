//! The live pictures for the page: the multiview, and each camera alone. `vswitcher-live` takes them from the graphics
//! card, and only while somebody looks.

use std::collections::BTreeMap;
use std::future::pending;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use axum::extract::State as Shared;
use axum::extract::ws::{Message as Word, WebSocket};
use axum::response::{IntoResponse, Response};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::time::{sleep, timeout};
use vs_api::{Alert, AlertCode, ErrorCode, Failed, SourceId, SourceKind, TroubleReason};
use vs_link::{Link, Watch, camera_socket};
use wstack_state::{Place, Refused};
use wstack_view::message::{Ask, Message, State};
use wstack_view::{Rates, Upgrade, View, unix_ns};

use crate::App;
use crate::http::SourcePlace;

/// So many pages can have it at once. Each takes up to 60 Mbit/s of the network over which the program goes too.
const PAGES: usize = 16;
/// So many different cameras they can look at. A picture takes up to two of the 12 that a card encodes at once, and
/// beside these and the multiview there is room for a recording of the program and of three cameras. With the program
/// and the preview they are also as many as the engine decodes whole.
const CAMERAS: usize = 3;
/// A page without a place that says nothing for so long is gone. It asks for the time every few seconds.
const SILENT: Duration = Duration::from_secs(20);
/// Its words have nine bytes at most.
const LONGEST_WORD: usize = 64;
/// When vswitcher does not answer, it is asked again after this.
const AGAIN: Duration = Duration::from_secs(1);

/// The live pictures and the places of those who look.
#[derive(Debug)]
pub(crate) struct Live {
    multiview: View,
    /// Those that somebody has asked for since the start.
    cameras: Mutex<BTreeMap<SourceId, Camera>>,
    /// Of the multiview.
    socket: Option<PathBuf>,
    is_on: watch::Receiver<bool>,
    /// For the pages.
    places: Arc<Semaphore>,
    /// For different cameras.
    shown: Arc<Semaphore>,
}

#[derive(Debug)]
struct Camera {
    view: View,
    /// Its place among those that are shown. All who look at it have it together.
    place: Weak<OwnedSemaphorePermit>,
}

/// Why a page gets no picture now.
struct Full {
    /// Those that it waits for.
    places: Arc<Semaphore>,
    why: String,
}

impl Live {
    /// Without a socket the pages are told that it is off, and also while a recording needs the card.
    pub(crate) fn new(socket: Option<&Path>, link: &Link) -> Self {
        let (on, is_on) = watch::channel(socket.is_some());
        if socket.is_some() {
            tokio::spawn(give_way(link.clone(), on));
        }
        Self {
            multiview: view(socket, &is_on),
            cameras: Mutex::default(),
            socket: socket.map(Into::into),
            is_on,
            places: Arc::new(Semaphore::new(PAGES)),
            shown: Arc::new(Semaphore::new(CAMERAS)),
        }
    }

    /// A camera, and its place for as long as somebody looks at it. The caller knows that there is such a camera: each
    /// one that is asked for stays.
    fn camera(&self, camera: SourceId) -> Result<(View, Arc<OwnedSemaphorePermit>), Full> {
        let socket = (self.socket.as_deref()).map(|socket| camera_socket(socket, &camera));
        let mut cameras = (self.cameras.lock()).unwrap_or_else(PoisonError::into_inner);
        let camera = cameras.entry(camera).or_insert_with(|| Camera {
            view: view(socket.as_deref(), &self.is_on),
            place: Weak::new(),
        });
        let place = camera.place.upgrade().or_else(|| {
            let place = Arc::new(self.shown.clone().try_acquire_owned().ok()?);
            camera.place = Arc::downgrade(&place);
            Some(place)
        });
        let place = place.ok_or_else(|| Full {
            places: self.shown.clone(),
            why: format!("naraz sa dajú pozerať najviac {CAMERAS} rôzne kamery"),
        })?;
        Ok((camera.view.clone(), place))
    }

    /// Gives a page the multiview or a camera, or a place among those who wait.
    fn answer(&self, camera: Option<SourceId>, page: Upgrade) -> Response {
        let page = match page {
            Ok(page) => page,
            Err(e) => {
                return Refused::bad_request(e.body_text()).into_response();
            }
        };
        let place = self.places.clone().try_acquire_owned().map_err(|_| Full {
            places: self.places.clone(),
            why: format!("živý obraz má už {PAGES} stránok, viac naraz nejde"),
        });
        let given = place.and_then(|place| {
            Ok(match camera {
                Some(camera) => {
                    let (view, shown) = self.camera(camera)?;
                    (view, (place, Some(shown)))
                }
                None => (self.multiview.clone(), (place, None)),
            })
        });
        match given {
            Ok((view, places)) => {
                // Nobody has to be logged in, so nobody is sent away.
                let until = async move {
                    let _places = places;
                    pending().await
                };
                view.answer(Ok(page), until)
            }
            Err(full) => {
                tracing::warn!("a page gets no live picture: {}", full.why);
                let page = page
                    .max_message_size(LONGEST_WORD)
                    .max_frame_size(LONGEST_WORD);
                page.on_upgrade(move |page| full.tell(page))
            }
        }
    }
}

/// The picture that `vswitcher-live` gives at this socket, with the same rates as there.
fn view(socket: Option<&Path>, is_on: &watch::Receiver<bool>) -> View {
    let socket = socket.unwrap_or(Path::new(""));
    View::only_while(is_on.clone(), socket, &Rates::default())
}

/// A card encodes only so many pictures at once, for all programs of the box together: 8 or 12, by its driver. Whoever
/// comes later is refused. A recording goes before the pages, so they let go of the picture until it is written.
async fn give_way(link: Link, on: watch::Sender<bool>) {
    let follow = async {
        loop {
            if let Ok(watch) = link.watch().await {
                let Watch { state, mut changes } = watch;
                let mut alerts = state.alerts;
                loop {
                    let is_free = !alerts.iter().any(needs_card);
                    on.send_if_modified(|on| {
                        let is_new = *on != is_free;
                        if is_new {
                            tracing::info!(is_free, "the card, for the live picture");
                        }
                        *on = is_free;
                        is_new
                    });
                    let Ok(change) = changes.recv().await else {
                        break;
                    };
                    if let Some(now) = change.set.get("alerts") {
                        alerts = serde_json::from_value(now.clone()).unwrap_or_default();
                    }
                }
            }
            sleep(AGAIN).await;
        }
    };
    tokio::select! {
        () = follow => {}
        () = on.closed() => {}
    }
}

fn needs_card(alert: &Alert) -> bool {
    alert.code == AlertCode::NotRecording && alert.reason == Some(TroubleReason::CannotEncode)
}

/// A page that was refused asks the same address without a WebSocket, to learn why.
pub(crate) async fn multiview(Shared(app): Shared<App>, page: Upgrade) -> Response {
    app.live.answer(None, page)
}

/// The same for a camera alone, without what lies over it in its scene.
pub(crate) async fn camera(
    Shared(app): Shared<App>,
    Place(SourcePlace { id }): Place<SourcePlace>,
    page: Upgrade,
) -> Result<Response, Failed> {
    let state = app.link().watch().await?.state;
    let mut sources = state.sources.iter();
    if !sources.any(|one| one.id == id && one.kind == SourceKind::Camera) {
        return Err(Failed::new(
            ErrorCode::NotFound,
            "vswitcher has no such camera",
        ));
    }
    Ok(app.live.answer(Some(id), page))
}

impl Full {
    /// Tells a page that there is no place, until there is one. Then it is let go, and comes again by itself.
    async fn tell(self, mut page: WebSocket) {
        let mut answer = Some(Message::Status(State::Refused, &self.why).encode());
        loop {
            if let Some(answer) = answer.take()
                && page.send(Word::Binary(answer.into())).await.is_err()
            {
                return;
            }
            let word = tokio::select! {
                _ = self.places.acquire() => return,
                word = timeout(SILENT, page.recv()) => word,
            };
            let Ok(Some(Ok(word))) = word else {
                return;
            };
            // Without an answer it takes the server for gone, and says that instead of the reason.
            if let Word::Binary(word) = word
                && let Ok(Ask::Clock(asked)) = Ask::decode(&word)
            {
                let unix_ns = unix_ns();
                answer = Some(Message::Clock { asked, unix_ns }.encode());
            }
        }
    }
}
