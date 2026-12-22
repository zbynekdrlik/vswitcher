use std::time::Duration;

use axum::extract::State as Shared;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::header::{HOST, ORIGIN};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{interval, timeout};
use tracing::{info, warn};
use vs_api::{Change, ClientMessage, ErrorCode, Failed, Outcome, ServerMessage};

use crate::link::Watch;
use crate::reply::Who;
use crate::{App, http};

const ALIVE: Duration = Duration::from_secs(1);
/// A client that takes nothing for so long is gone.
const SEND: Duration = Duration::from_secs(5);
const LARGEST: usize = 256 * 1024;

pub(crate) async fn upgrade(
    Shared(app): Shared<App>,
    who: Who,
    headers: HeaderMap,
    socket: WebSocketUpgrade,
) -> Response {
    if !same_host(&headers) {
        warn!(client = %who, origin = ?headers.get(ORIGIN), "refused a page from elsewhere");
        return StatusCode::FORBIDDEN.into_response();
    }
    socket
        .max_message_size(LARGEST)
        .on_upgrade(move |socket| async move {
            info!(client = %who, "connected");
            let mut session = Session { app, who, socket };
            let end = session.run().await;
            info!(client = %session.who, "disconnected: {end}");
        })
}

/// A browser says which page opens the connection. Only a page from the same machine may, so a
/// page from the internet opened on the venue's network cannot cut the program. A client that is
/// not a browser says nothing and may.
fn same_host(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(ORIGIN) else {
        return true;
    };
    let host_of = |uri: Uri| uri.host().map(str::to_ascii_lowercase);
    let origin = origin.to_str().ok().and_then(|o| o.parse().ok());
    let host = headers.get(HOST).and_then(|h| h.to_str().ok());
    let host = host.and_then(|h| h.parse().ok());
    match (origin.and_then(host_of), host.and_then(host_of)) {
        (Some(origin), Some(host)) => origin == host,
        _ => false,
    }
}

struct Session {
    app: App,
    who: Who,
    socket: WebSocket,
}

/// Why a session ended.
type End = &'static str;

impl Session {
    async fn run(&mut self) -> End {
        match self.talk().await {
            Ok(()) => "closed by the client",
            Err(end) => end,
        }
    }

    async fn talk(&mut self) -> Result<(), End> {
        let mut watch = self.start().await?;
        let mut alive = interval(ALIVE);
        loop {
            tokio::select! {
                change = watch.changes.recv() => self.pass_on(&mut watch, change).await?,
                _ = alive.tick() => {
                    self.send(&ServerMessage::Alive { rev: watch.state.rev }).await?;
                }
                message = self.socket.recv() => match message {
                    None | Some(Ok(Message::Close(_))) => return Ok(()),
                    Some(Ok(Message::Text(text))) => self.answer(&mut watch, &text).await?,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => return Err("the connection broke"),
                },
            }
        }
    }

    /// Sends the whole state and watches from there. Of the watched state only the number is used
    /// afterwards.
    async fn start(&mut self) -> Result<Watch, End> {
        let watch = self.app.link.watch().await;
        let watch = watch.map_err(|_| "the mixer does not answer")?;
        let state = Box::new(watch.state.clone());
        self.send(&ServerMessage::State { state }).await?;
        Ok(watch)
    }

    async fn pass_on(
        &mut self,
        watch: &mut Watch,
        change: Result<Change, RecvError>,
    ) -> Result<(), End> {
        match change {
            Ok(change) => {
                watch.state.rev = change.rev;
                self.send(&ServerMessage::Change(change)).await
            }
            Err(RecvError::Lagged(missed)) => {
                warn!(client = %self.who, missed, "too slow, gets the whole state again");
                *watch = self.start().await?;
                Ok(())
            }
            Err(RecvError::Closed) => Err("the mixer ended"),
        }
    }

    async fn answer(&mut self, watch: &mut Watch, text: &str) -> Result<(), End> {
        match serde_json::from_str(text) {
            Ok(ClientMessage::Hello { client }) => {
                self.who = self.who.clone().named(&client);
                info!(client = %self.who, "said its name");
                Ok(())
            }
            Ok(ClientMessage::State) => {
                *watch = self.start().await?;
                Ok(())
            }
            Ok(ClientMessage::Command { id, command }) => {
                let outcome = http::run(&self.app, &self.who, command).await;
                if let Outcome::Done(done) = &outcome {
                    // The client sees what changed before it hears that it is done.
                    while watch.state.rev < done.rev {
                        let change = watch.changes.recv().await;
                        self.pass_on(watch, change).await?;
                    }
                }
                self.send(&ServerMessage::Result { id, outcome }).await
            }
            Err(e) => {
                warn!(client = %self.who, "unreadable message: {e}");
                let failed = Failed::new(ErrorCode::BadRequest, e.to_string());
                let id = serde_json::from_str::<Value>(text)
                    .ok()
                    .and_then(|v| Some(v.get("id")?.as_str()?.to_string()));
                let message = match id {
                    Some(id) => ServerMessage::Result {
                        id,
                        outcome: Outcome::Failed(failed),
                    },
                    None => ServerMessage::Error {
                        error: failed.error,
                    },
                };
                self.send(&message).await
            }
        }
    }

    async fn send(&mut self, message: &ServerMessage) -> Result<(), End> {
        let text = serde_json::to_string(message).map_err(|_| "a message could not be written")?;
        match timeout(SEND, self.socket.send(Message::text(text))).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err("the connection broke"),
            Err(_) => Err("the client takes nothing"),
        }
    }
}
