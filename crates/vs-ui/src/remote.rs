//! The connection to vswitcher. It comes back by itself.

use std::sync::Arc;
use std::time::Duration;

use futures_channel::mpsc;
use futures_util::future::{Either, select};
use futures_util::{SinkExt, StreamExt, pin_mut};
use gloo_net::http::Request;
use gloo_net::websocket::Message;
use gloo_net::websocket::futures::WebSocket;
use gloo_timers::future::sleep;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use vs_api::*;

/// vswitcher sends something every second.
const SILENCE: Duration = Duration::from_secs(3);
const AGAIN: Duration = Duration::from_millis(500);
/// How long the operator reads what went wrong.
const NOTICE: Duration = Duration::from_secs(6);

type Commands = mpsc::UnboundedSender<Command>;

/// vswitcher as the page has it.
#[derive(Clone, Copy)]
pub struct Remote {
    /// The last state that came. `None` until the first one.
    pub state: RwSignal<Option<Arc<State>>>,
    /// The version of the server, which the page came with. The engine can have another one.
    pub server: RwSignal<Option<String>>,
    /// There is no connection, and the state may not be true any more.
    pub is_away: RwSignal<bool>,
    /// What went wrong with the last thing that was asked for.
    pub notice: RwSignal<Option<&'static str>>,
    /// How many notices there were, so that an old one does not take away a new one.
    notices: StoredValue<u32>,
    commands: StoredValue<Commands>,
}

impl Remote {
    pub fn start() -> Self {
        let (commands, wanted) = mpsc::unbounded();
        let remote = Self {
            state: RwSignal::new(None),
            server: RwSignal::new(None),
            is_away: RwSignal::new(false),
            notice: RwSignal::new(None),
            notices: StoredValue::new(0),
            commands: StoredValue::new(commands),
        };
        spawn_local(remote.ask_version());
        spawn_local(remote.keep(wanted));
        remote
    }

    /// Something of the state. It tells only when that changes.
    pub fn show<T>(self, what: impl Fn(&State) -> T + Send + Sync + 'static) -> Memo<Option<T>>
    where
        T: PartialEq + Send + Sync + 'static,
    {
        Memo::new(move |_| self.state.with(|state| state.as_deref().map(&what)))
    }

    /// Without a connection the command is dropped. It must not be done later, when nobody expects it.
    pub fn send(self, command: Command) {
        if self.is_away.get_untracked() {
            self.tell(vs_words::refused(ErrorCode::Unavailable));
            return;
        }
        self.commands.with_value(|commands| {
            // The other end lives as long as the page.
            let _ = commands.unbounded_send(command);
        });
    }

    /// Shows it to the operator for a while.
    pub fn tell(self, words: &'static str) {
        self.notice.set(Some(words));
        self.notices.update_value(|n| *n += 1);
        let number = self.notices.get_value();
        spawn_local(async move {
            sleep(NOTICE).await;
            if self.notices.get_value() == number {
                self.notice.set(None);
            }
        });
    }

    async fn keep(self, mut wanted: mpsc::UnboundedReceiver<Command>) {
        loop {
            self.talk(&mut wanted).await;
            self.is_away.set(true);
            sleep(AGAIN).await;
        }
    }

    /// One connection, until it ends.
    async fn talk(self, wanted: &mut mpsc::UnboundedReceiver<Command>) {
        let Ok(mut socket) = WebSocket::open(&address()) else {
            return;
        };
        let client = format!("page {}", env!("CARGO_PKG_VERSION"));
        // It is said when the connection is open. The browser would wait for that for minutes.
        let hello = ClientMessage::Hello { client };
        let said = Box::pin(say(&mut socket, &hello));
        if !matches!(
            select(said, Box::pin(sleep(SILENCE))).await,
            Either::Left((true, _))
        ) {
            return;
        }
        while wanted.try_recv().is_ok() {}
        let mut follower = Follower::default();
        let mut number: u64 = 0;
        let mut silence = Box::pin(sleep(SILENCE));
        loop {
            let next = async {
                let message = socket.next();
                let command = wanted.next();
                pin_mut!(message, command);
                match select(message, command).await {
                    Either::Left((message, _)) => Either::Left(message),
                    Either::Right((command, _)) => Either::Right(command),
                }
            };
            pin_mut!(next);
            let text = match select(next, &mut silence).await {
                Either::Left((Either::Left(Some(Ok(Message::Text(text)))), _)) => text,
                Either::Left((Either::Left(Some(Ok(_))), _)) => continue,
                Either::Left((Either::Right(Some(command)), _)) => {
                    number += 1;
                    let id = number.to_string();
                    if !say(&mut socket, &ClientMessage::Command { id, command }).await {
                        return;
                    }
                    continue;
                }
                // It was closed, or nothing comes any more.
                _ => return,
            };
            silence = Box::pin(sleep(SILENCE));
            match follower.hear(&text) {
                Ok(Heard::State(state)) => {
                    self.state.set(Some(state));
                    if self.is_away.get_untracked() {
                        self.is_away.set(false);
                        // It may have been away because a new one was installed.
                        spawn_local(self.ask_version());
                    }
                }
                Ok(Heard::Gap) => {
                    if !say(&mut socket, &ClientMessage::State).await {
                        return;
                    }
                }
                Ok(Heard::Answer { outcome, .. }) => self.answered(&outcome),
                Ok(Heard::Nothing) => {}
                Ok(Heard::Error(_)) | Err(_) => return,
            }
        }
    }

    fn answered(self, outcome: &Outcome) {
        match outcome {
            Outcome::Done(done) => done
                .warning
                .into_iter()
                .for_each(|w| self.tell(vs_words::warned(w))),
            Outcome::Failed(failed) => self.tell(vs_words::refused(failed.error.code)),
        }
    }

    async fn ask_version(self) {
        #[derive(Deserialize)]
        struct Status {
            version: String,
        }
        let status = async {
            let answer = Request::get("/api/status").send().await.ok()?;
            answer.json::<Status>().await.ok()
        };
        if let Some(Status { version }) = status.await {
            self.server.set(Some(version));
        }
    }

    pub async fn settings(self) -> Option<Settings> {
        let answer = Request::get("/api/v1/settings").send().await.ok()?;
        answer.json().await.ok()
    }

    /// Stores the settings. Says whether it was done.
    pub async fn set_settings(self, settings: &Settings) -> bool {
        self.put("/api/v1/settings", settings).await
    }

    pub fn set_layout(self, view: ViewId, layout: Layout) {
        spawn_local(async move {
            let address = format!("/api/v1/views/{}", view.as_str());
            self.put(&address, &layout).await;
        });
    }

    async fn put(self, address: &str, body: &impl serde::Serialize) -> bool {
        let sent = async {
            let request = Request::put(address).json(body).ok()?;
            request.send().await.ok()?.json::<Outcome>().await.ok()
        };
        let unavailable = || Outcome::Failed(Failed::new(ErrorCode::Unavailable, ""));
        let outcome = sent.await.unwrap_or_else(unavailable);
        self.answered(&outcome);
        matches!(outcome, Outcome::Done(_))
    }
}

async fn say(socket: &mut WebSocket, message: &ClientMessage) -> bool {
    let text = serde_json::to_string(message).expect("a message is always JSON");
    socket.send(Message::Text(text)).await.is_ok()
}

/// vswitcher is where the page came from.
fn address() -> String {
    let here = window().location();
    let is_safe = here.protocol().is_ok_and(|protocol| protocol == "https:");
    let kind = if is_safe { "wss" } else { "ws" };
    format!("{kind}://{}/api/v1/ws", here.host().unwrap_or_default())
}
