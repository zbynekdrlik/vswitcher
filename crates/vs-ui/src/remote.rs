//! The connection to vswitcher. It comes back by itself.

use std::sync::Arc;
use std::time::Duration;

use futures_channel::mpsc;
use futures_util::future::{Either, select};
use futures_util::{SinkExt, StreamExt, pin_mut};
use gloo_net::http::{Request, Response};
use gloo_net::websocket::Message;
use gloo_net::websocket::futures::WebSocket;
use gloo_timers::future::sleep;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;
use vs_api::*;
use web_sys::{AbortSignal, RequestRedirect, ResponseType};

use crate::settings::of_buttons;

/// vswitcher sends something every second.
const SILENCE: Duration = Duration::from_secs(3);
/// The state is a moment behind the answer over HTTP.
const SOON: Duration = Duration::from_millis(10);
pub const AGAIN: Duration = Duration::from_millis(500);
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
    /// How many milliseconds the clock of this computer is ahead of the one of vswitcher.
    pub ahead: RwSignal<f64>,
    /// The new order of the buttons.
    pub buttons: Draft<Vec<SourceId>>,
    layouts: [Draft<Layout>; ViewId::ALL.len()],
    /// What went wrong with the last thing that was asked for.
    pub notice: RwSignal<Option<&'static str>>,
    /// How many notices there were, so that an old one does not take away a new one.
    notices: StoredValue<u32>,
    commands: StoredValue<Commands>,
    /// How many commands have no answer yet.
    open: StoredValue<u32>,
    /// When something came the last time.
    heard: StoredValue<f64>,
}

/// A part of the settings that was changed here and that vswitcher does not have yet. The next change is made to it,
/// and one is sent after another, so quick presses on a slow line are all kept.
pub struct Draft<T: Send + Sync + 'static> {
    /// `None` when vswitcher has it all.
    pub now: RwSignal<Option<T>>,
    is_sending: StoredValue<bool>,
}

// Derived, they would want the same of `T`.
impl<T: Send + Sync + 'static> Copy for Draft<T> {}

impl<T: Send + Sync + 'static> Clone for Draft<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Clone + PartialEq + Send + Sync + 'static> Draft<T> {
    fn new() -> Self {
        Self {
            now: RwSignal::new(None),
            is_sending: StoredValue::new(false),
        }
    }

    /// `send` says whether vswitcher has taken it.
    fn change(self, new: T, send: impl AsyncFn(T) -> bool + 'static) {
        self.now.set(Some(new));
        if self.is_sending.get_value() {
            return;
        }
        self.is_sending.set_value(true);
        spawn_local(async move {
            while let Some(now) = self.now.get_untracked() {
                let is_done = send(now.clone()).await;
                let is_last = self
                    .now
                    .with_untracked(|newest| newest.as_ref() == Some(&now));
                // What was made of something refused goes with it.
                if is_last || !is_done {
                    self.now.set(None);
                }
            }
            self.is_sending.set_value(false);
        });
    }
}

impl Remote {
    pub fn start() -> Self {
        let (commands, wanted) = mpsc::unbounded();
        let remote = Self {
            state: RwSignal::new(None),
            server: RwSignal::new(None),
            is_away: RwSignal::new(false),
            ahead: RwSignal::new(0.0),
            buttons: Draft::new(),
            layouts: ViewId::ALL.map(|_| Draft::new()),
            notice: RwSignal::new(None),
            notices: StoredValue::new(0),
            commands: StoredValue::new(commands),
            open: StoredValue::new(0),
            heard: StoredValue::new(now()),
        };
        // A phone that slept has an old state on the screen, and its timers begin only now.
        window_event_listener_untyped("visibilitychange", move |_| {
            if remote.is_silent() {
                remote.is_away.set(true);
            }
        });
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
        if !self.is_there() {
            return;
        }
        self.open.update_value(|open| *open += 1);
        self.commands.with_value(|commands| {
            // The other end lives as long as the page.
            let _ = commands.unbounded_send(command);
        });
    }

    fn is_silent(self) -> bool {
        now() - self.heard.get_value() > SILENCE.as_millis() as f64
    }

    /// Whether something can be asked for. When not, the operator hears it.
    fn is_there(self) -> bool {
        let is_there = !self.is_away.get_untracked() && !self.is_silent();
        if !is_there {
            self.tell(vs_words::refused(ErrorCode::Unavailable));
        }
        is_there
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
            let was_open = self.talk(&mut wanted).await;
            self.is_away.set(true);
            // vswitcher may have done it or not. The state will say.
            if self.open.get_value() > 0 {
                self.tell(vs_words::refused(ErrorCode::Unavailable));
            }
            sleep(AGAIN).await;
            if !was_open && must_sign_in().await {
                // The new page is the one where that is done. An installed page has no button for it.
                let _ = window().location().reload();
            }
        }
    }

    /// One connection, until it ends. Says whether there was one at all.
    async fn talk(self, wanted: &mut mpsc::UnboundedReceiver<Command>) -> bool {
        let Ok(mut socket) = WebSocket::open(&address()) else {
            return false;
        };
        let client = format!("page {}", env!("CARGO_PKG_VERSION"));
        // It is said when the connection is open. The browser would wait for that for minutes.
        let hello = ClientMessage::Hello { client };
        let said = Box::pin(say(&mut socket, &hello));
        if !matches!(
            select(said, Box::pin(sleep(SILENCE))).await,
            Either::Left((true, _))
        ) {
            return false;
        }
        // Nobody expects any more what the last connection did not send.
        while wanted.try_recv().is_ok() {}
        self.open.set_value(0);
        self.heard.set_value(now());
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
                        return true;
                    }
                    continue;
                }
                // It was closed, or nothing comes any more.
                _ => return true,
            };
            // On a phone that slept it may come before the end of the wait. vswitcher has given this connection up.
            if self.is_silent() {
                return true;
            }
            silence = Box::pin(sleep(SILENCE));
            self.heard.set_value(now());
            match follower.hear(&text) {
                Ok(Heard::State(state)) => {
                    // It may have been away because a new one was installed.
                    if self.state.with_untracked(Option::is_none) || self.is_away.get_untracked() {
                        spawn_local(self.look_at_server());
                    }
                    self.state.set(Some(state));
                    self.is_away.set(false);
                }
                Ok(Heard::Gap) => {
                    if !say(&mut socket, &ClientMessage::State).await {
                        return true;
                    }
                }
                Ok(Heard::Answer { outcome, .. }) => {
                    self.open
                        .update_value(|open| *open = open.saturating_sub(1));
                    self.answered(&outcome);
                }
                Ok(Heard::Nothing) => {}
                Ok(Heard::Error(_)) | Err(_) => return true,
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

    /// Which version the server has, and how far the clock is from its own. The clock of a phone can be minutes away.
    async fn look_at_server(self) {
        #[derive(Deserialize)]
        struct Status {
            version: String,
        }
        let Some(answer) = get("/api/status").await else {
            return;
        };
        let date = answer.headers().get("date");
        let there = date.map_or(f64::NAN, |date| js_sys::Date::parse(&date));
        if !there.is_nan() {
            // It has only whole seconds.
            self.ahead.set(now() - there - 500.0);
        }
        if let Ok(Status { version }) = answer.json().await {
            self.server.set(Some(version));
        }
    }

    pub async fn settings(self) -> Option<Settings> {
        get("/api/v1/settings").await?.json().await.ok()
    }

    /// Stores the settings. Says whether it was done.
    pub async fn set_settings(self, settings: &Settings) -> bool {
        self.put("/api/v1/settings", settings).await
    }

    pub fn set_buttons(self, new: Vec<SourceId>) {
        self.buttons.change(new, async move |new| {
            let state = self.state.get_untracked();
            match state.map(|state| of_buttons(&state, new)) {
                Some(settings) => self.set_settings(&settings).await,
                None => false,
            }
        });
    }

    /// A layout as it will be with the changes made here.
    pub fn layout(self, view: ViewId) -> Option<Layout> {
        let draft = self.draft(view)?.now.get();
        draft.or_else(|| {
            let state = self.state.read();
            state.as_deref()?.views.get(&view).cloned()
        })
    }

    pub fn set_layout(self, view: ViewId, new: Layout) {
        let Some(draft) = self.draft(view) else {
            return;
        };
        draft.change(new, async move |new| {
            let address = format!("/api/v1/views/{}", view.as_str());
            self.put(&address, &new).await
        });
    }

    fn draft(self, view: ViewId) -> Option<Draft<Layout>> {
        let at = ViewId::ALL.iter().position(|one| *one == view)?;
        Some(self.layouts[at])
    }

    /// Says whether it was done. Then the state has it too.
    async fn put(self, address: &str, body: &impl serde::Serialize) -> bool {
        if !self.is_there() {
            return false;
        }
        let limit = limit();
        let sent = async {
            let request = Request::put(address).abort_signal(Some(&limit));
            let request = request.json(body).ok()?;
            request.send().await.ok()?.json::<Outcome>().await.ok()
        };
        let unavailable = || Outcome::Failed(Failed::new(ErrorCode::Unavailable, ""));
        let outcome = sent.await.unwrap_or_else(unavailable);
        self.answered(&outcome);
        let Outcome::Done(done) = outcome else {
            return false;
        };
        let is_old = |state: &Option<Arc<State>>| state.as_ref().is_some_and(|s| s.rev < done.rev);
        while !self.is_away.get_untracked() && self.state.with_untracked(is_old) {
            sleep(SOON).await;
        }
        true
    }
}

/// In milliseconds, as this computer has it.
fn now() -> f64 {
    js_sys::Date::now()
}

/// What is asked for over HTTP is given up as soon as a connection is.
fn limit() -> AbortSignal {
    AbortSignal::timeout_with_u32(SILENCE.as_millis() as u32)
}

async fn get(address: &str) -> Option<Response> {
    let request = Request::get(address).abort_signal(Some(&limit()));
    request.redirect(RequestRedirect::Manual).send().await.ok()
}

/// Somebody between the page and vswitcher, such as Cloudflare Access, wants the operator to sign in again.
/// A connection does not say that, it only fails.
async fn must_sign_in() -> bool {
    let answer = get("/api/status").await;
    answer.is_some_and(|answer| answer.type_() == ResponseType::Opaqueredirect)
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
