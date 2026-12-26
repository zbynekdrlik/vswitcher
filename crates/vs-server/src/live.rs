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
use tokio::time::timeout;
use vs_api::{ErrorCode, Failed};
use wstack_view::message::{Message, State};
use wstack_view::{Rates, Upgrade, View};

use crate::App;
use crate::reply::Answer;

/// So many pages can have it at once. Each takes up to 60 Mbit/s of the network over which the program goes too.
const PAGES: usize = 16;
/// How long a page that has no place waits until it asks again.
const FULL: Duration = Duration::from_secs(10);

/// The live picture and the places of those who look.
#[derive(Clone, Debug)]
pub(crate) struct Live {
    view: View,
    places: Arc<Semaphore>,
}

impl Live {
    /// Without a socket the pages are told that it is off.
    pub(crate) fn new(socket: Option<&Path>) -> Self {
        // `vswitcher-live` has the same rates.
        let rates = Rates::default();
        let view = match socket {
            Some(socket) => View::new(socket, &rates),
            None => View::only_while(watch::channel(false).1, Path::new(""), &rates),
        };
        Self {
            view,
            places: Arc::new(Semaphore::new(PAGES)),
        }
    }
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
