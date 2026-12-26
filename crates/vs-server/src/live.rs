//! The live picture of a view, for the page. `vswitcher-live` takes it from the graphics card, and only while somebody
//! looks.

use std::future::pending;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State as Shared;
use axum::extract::ws::{Message as Word, WebSocket};
use axum::response::{IntoResponse, Response};
use tokio::sync::{Semaphore, watch};
use tokio::time::{sleep, timeout};
use vs_api::{Alert, AlertCode, ErrorCode, Failed, TroubleReason};
use vs_link::{Link, Watch};
use wstack_view::message::{Message, State};
use wstack_view::{Rates, Upgrade, View};

use crate::App;
use crate::reply::Answer;

/// So many pages can have it at once. Each takes up to 60 Mbit/s of the network over which the program goes too.
const PAGES: usize = 16;
/// How long a page that has no place waits until it asks again.
const FULL: Duration = Duration::from_secs(10);

/// When vswitcher does not answer, it is asked again after this.
const AGAIN: Duration = Duration::from_secs(1);

/// The live picture and the places of those who look.
#[derive(Clone, Debug)]
pub(crate) struct Live {
    view: View,
    places: Arc<Semaphore>,
}

impl Live {
    /// Without a socket the pages are told that it is off, and also while a recording needs the card.
    pub(crate) fn new(socket: Option<&Path>, link: &Link) -> Self {
        // `vswitcher-live` has the same rates.
        let rates = Rates::default();
        let (on, is_on) = watch::channel(socket.is_some());
        if socket.is_some() {
            tokio::spawn(give_way(link.clone(), on));
        }
        let view = View::only_while(is_on, socket.unwrap_or(Path::new("")), &rates);
        Self {
            view,
            places: Arc::new(Semaphore::new(PAGES)),
        }
    }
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
    let page = match page {
        Ok(page) => page,
        Err(e) => {
            return Answer::from(Failed::new(ErrorCode::BadRequest, e.body_text())).into_response();
        }
    };
    let Ok(place) = app.multiview.places.clone().try_acquire_owned() else {
        tracing::warn!(pages = PAGES, "no more pages can have the live picture");
        return page.on_upgrade(is_full);
    };
    // Nobody has to be logged in, so nobody is sent away.
    let until = async move {
        let _place = place;
        pending().await
    };
    app.multiview.view.answer(Ok(page), until)
}

async fn is_full(mut page: WebSocket) {
    let why = format!("pozerá ho už {PAGES} stránok, viac naraz nejde");
    let word = Message::Status(State::Refused, &why).encode();
    if page.send(Word::Binary(word.into())).await.is_ok() {
        // Until then it says so. It may also go before.
        let gone = async { while page.recv().await.is_some_and(|word| word.is_ok()) {} };
        let _ = timeout(FULL, gone).await;
    }
}
