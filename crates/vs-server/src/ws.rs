use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State as Shared;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::time::{Instant, interval, sleep_until, timeout};
use tracing::{debug, info, warn};
use vs_api::{Change, ClientMessage, ErrorCode, Failed, Level, Outcome, ServerMessage};

use crate::reply::{Answer, OneLine, Who};
use crate::{App, http};
use vs_link::{Link, Watch};

const ALIVE: Duration = Duration::from_secs(1);
/// A client answers a ping by itself. One that has not been heard for so long, or takes nothing, is behind a
/// network that stands still, and what it has sent would be done when nobody expects it any more.
const SILENCE: Duration = Duration::from_secs(3);
const NOT_HEARD: End = "the client is not heard";
const LARGEST: usize = 256 * 1024;

pub(crate) async fn upgrade(
    Shared(app): Shared<App>,
    who: Who,
    socket: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let socket = match socket {
        Ok(socket) => socket,
        Err(e) => {
            let failed = Failed::new(ErrorCode::BadRequest, e.body_text());
            return Answer::from(failed).into_response();
        }
    };
    socket
        .max_message_size(LARGEST)
        .on_upgrade(move |socket| async move {
            let session = Session {
                app,
                who,
                socket,
                level: None,
            };
            session.run().await;
        })
}

struct Session {
    app: App,
    who: Who,
    socket: WebSocket,
    /// The newest level of the sound, on its way to vswitcher. There is one only for whoever sends it.
    level: Option<watch::Sender<Level>>,
}

/// Why a session ended.
type End = &'static str;

impl Session {
    async fn run(mut self) {
        let watch = match self.start().await {
            Ok(watch) => watch,
            // Everybody comes back twice a second, and vswitcher may be off for days.
            Err(end) => return debug!(client = %self.who, "not connected: {end}"),
        };
        info!(client = %self.who, "connected");
        let end = match self.talk(watch).await {
            Ok(()) => "closed by the client",
            Err(end) => end,
        };
        info!(client = %self.who, "disconnected: {end}");
    }

    async fn talk(&mut self, mut watch: Watch) -> Result<(), End> {
        let mut alive = interval(ALIVE);
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                () = sleep_until(heard + SILENCE) => return Err(NOT_HEARD),
                change = watch.changes.recv() => self.pass_on(&mut watch, change).await?,
                _ = alive.tick() => {
                    self.send(&ServerMessage::Alive { rev: watch.state.rev }).await?;
                    self.say(Message::Ping(Bytes::new())).await?;
                }
                message = self.socket.recv() => {
                    // Both are ready when this computer itself had no time.
                    if heard.elapsed() > SILENCE {
                        return Err(NOT_HEARD);
                    }
                    match message {
                        None | Some(Ok(Message::Close(_))) => return Ok(()),
                        Some(Ok(Message::Text(text))) => self.answer(&mut watch, &text).await?,
                        Some(Ok(_)) => {}
                        Some(Err(_)) => return Err("the connection broke"),
                    }
                    heard = Instant::now();
                }
            }
        }
    }

    /// Sends the whole state and watches from there. Of the watched state only the number is used
    /// afterwards.
    async fn start(&mut self) -> Result<Watch, End> {
        let watch = self.app.link.watch().await;
        let watch = watch.map_err(|_| "vswitcher does not answer")?;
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
            Err(RecvError::Closed) => Err("vswitcher ended"),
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
            Ok(ClientMessage::Level(level)) => {
                self.pass_on_level(level);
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
                let is_dead = matches!(&outcome, Outcome::Failed(f) if f.error.code == ErrorCode::Unavailable);
                self.send(&ServerMessage::Result { id, outcome }).await?;
                // The next command would wait just as long, and be done when nobody expects it any more.
                if is_dead {
                    Err("vswitcher does not answer")
                } else {
                    Ok(())
                }
            }
            Err(e) => {
                let why = e.to_string();
                warn!(client = %self.who, "unreadable message: {}", OneLine(&why));
                let failed = Failed::new(ErrorCode::BadRequest, why);
                let id = serde_json::from_str::<Value>(text)
                    .ok()
                    .and_then(|mut message| match message.get_mut("id")?.take() {
                        Value::String(id) => Some(id),
                        other => Some(other.to_string()),
                    });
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

    /// The connection does not wait for it: vswitcher takes one thing in a frame, and there is a level for every
    /// frame.
    fn pass_on_level(&mut self, level: Level) {
        match &self.level {
            Some(newest) => {
                newest.send_replace(level);
            }
            None => {
                let (newest, mut levels) = watch::channel(level);
                levels.mark_changed();
                tokio::spawn(carry(self.app.link.clone(), levels));
                self.level = Some(newest);
            }
        }
    }

    async fn send(&mut self, message: &ServerMessage) -> Result<(), End> {
        let text = serde_json::to_string(message).map_err(|_| "a message could not be written")?;
        self.say(Message::text(text)).await
    }

    async fn say(&mut self, message: Message) -> Result<(), End> {
        match timeout(SILENCE, self.socket.send(message)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err("the connection broke"),
            Err(_) => Err("the client takes nothing"),
        }
    }
}

/// Passes the newest level on, and the next one when vswitcher has taken it, as long as the client is there.
async fn carry(link: Link, mut levels: watch::Receiver<Level>) {
    while levels.changed().await.is_ok() {
        let level = *levels.borrow_and_update();
        // One that does not answer is told by everything else, but an older one will never take it.
        if let Outcome::Failed(failed) = link.level(level).await
            && failed.error.code == ErrorCode::NotSupported
        {
            info!("vswitcher does not take the level of the sound");
            return;
        }
    }
}
