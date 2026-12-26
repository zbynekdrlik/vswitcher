//! The live picture of a view, for the page. `vswitcher-live` takes it from the graphics card, and only while somebody
//! looks.

use std::future::pending;
use std::path::Path;

use axum::extract::State as Shared;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::response::{IntoResponse, Response};
use tokio::sync::watch;
use vs_api::{ErrorCode, Failed};
use wstack_view::{Rates, View};

use crate::App;
use crate::reply::Answer;

/// Without a socket the pages are told that it is off.
pub(crate) fn view(socket: Option<&Path>) -> View {
    // `vswitcher-live` has the same rates.
    let rates = Rates::default();
    match socket {
        Some(socket) => View::new(socket, &rates),
        None => View::only_while(watch::channel(false).1, Path::new(""), &rates),
    }
}

/// A page that was refused asks the same address without a WebSocket, to learn why.
pub(crate) async fn multiview(
    Shared(app): Shared<App>,
    page: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    match page {
        // Nobody has to be logged in, so nobody is sent away.
        Ok(page) => app.multiview.answer(Ok(page), pending()),
        Err(e) => Answer::from(Failed::new(ErrorCode::BadRequest, e.body_text())).into_response(),
    }
}
