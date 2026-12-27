//! The connection to vswitcher. It comes back by itself.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use futures_channel::{mpsc, oneshot};
use futures_util::future::{Either, select};
use futures_util::{SinkExt, StreamExt, pin_mut};
use gloo_net::http::{Request, RequestBuilder, Response};
use gloo_net::websocket::futures::WebSocket;
use gloo_net::websocket::{Message, State as SocketState};
use gloo_timers::future::sleep;
use leptos::prelude::*;
use leptos::task::spawn_local;
use vs_api::*;
use web_sys::{AbortSignal, RequestRedirect, ResponseType};

use crate::away::Server;
use crate::layouts;
use crate::scenes::{self, Scenes};
use crate::settings::of_buttons;

/// vswitcher sends something every second.
const SILENCE: Duration = Duration::from_secs(3);
pub const AGAIN: Duration = Duration::from_millis(500);
/// The same while vswitcher is switched off. The page may stay open for days then.
const LATER: Duration = Duration::from_secs(2);
/// A LUT can have eight megabytes, and a phone sends them slowly.
const UPLOAD: Duration = Duration::from_secs(40);
/// How long the operator reads what went wrong.
const NOTICE: Duration = Duration::from_secs(6);

/// A command, and who waits for its answer: whether vswitcher did it.
type Wanted = (Command, oneshot::Sender<bool>);

/// vswitcher as the page has it.
#[derive(Clone, Copy)]
pub struct Remote {
    /// The last state that came. `None` until the first one.
    pub state: RwSignal<Option<Arc<State>>>,
    /// What the server said of itself the last time.
    pub server: RwSignal<Option<Server>>,
    /// vswitcher is switched off, and only the server is there.
    pub is_off: RwSignal<bool>,
    /// There is no connection, and the state may not be true any more.
    pub is_away: RwSignal<bool>,
    /// How many milliseconds the clock of this computer is ahead of the one of vswitcher.
    pub ahead: RwSignal<f64>,
    pub buttons: Made<Vec<SourceId>>,
    pub views: Made<BTreeMap<ViewId, Layout>>,
    pub scenes: Made<Scenes>,
    /// What went wrong with the last thing that was asked for.
    pub notice: RwSignal<Option<&'static str>>,
    /// How many notices there were, so that an old one does not take away a new one.
    notices: StoredValue<u32>,
    commands: StoredValue<mpsc::UnboundedSender<Wanted>>,
    /// How many commands have no answer yet.
    open: StoredValue<u32>,
    /// When something came the last time.
    heard: StoredValue<f64>,
}

impl Remote {
    pub fn start() -> Self {
        let (commands, wanted) = mpsc::unbounded();
        let remote = Self {
            state: RwSignal::new(None),
            server: RwSignal::new(None),
            is_off: RwSignal::new(false),
            is_away: RwSignal::new(false),
            ahead: RwSignal::new(0.0),
            buttons: Made::nothing(),
            views: Made::nothing(),
            scenes: Made::nothing(),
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

    /// The state shows what came of it.
    pub fn send(self, command: Command) {
        drop(self.ask(command));
    }

    /// Says whether vswitcher did it. Then the state has it too. Without a connection the command is dropped: it must
    /// not be done later, when nobody expects it.
    pub fn ask(self, command: Command) -> impl Future<Output = bool> {
        let (done, answer) = oneshot::channel();
        if self.is_there() {
            self.open.update_value(|open| *open += 1);
            // The other end lives as long as the page.
            self.commands
                .with_value(|commands| drop(commands.unbounded_send((command, done))));
        }
        async { answer.await.unwrap_or(false) }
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

    async fn keep(self, mut wanted: mpsc::UnboundedReceiver<Wanted>) {
        loop {
            let was_there = self.talk(&mut wanted).await;
            self.is_away.set(true);
            // Nobody expects any more what was not sent.
            while wanted.try_recv().is_ok() {}
            // vswitcher may have done the others or not. The state will say.
            if self.open.get_value() > 0 {
                self.open.set_value(0);
                self.tell(vs_words::refused(ErrorCode::Unavailable));
            }
            if !was_there {
                // It says when vswitcher is switched off, and when the operator has to sign in again. A connection
                // only ends or fails then.
                self.look_at_server().await;
            }
            let is_off = self.is_off.get_untracked();
            sleep(if is_off { LATER } else { AGAIN }).await;
        }
    }

    /// One connection, until it ends. Says whether vswitcher was there, and not only its server.
    async fn talk(self, wanted: &mut mpsc::UnboundedReceiver<Wanted>) -> bool {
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
        // A browser takes what is said into a connection that was refused, too.
        if !matches!(socket.state(), SocketState::Open) {
            return false;
        }
        self.heard.set_value(now());
        let mut was_there = false;
        let mut follower = Follower::default();
        let mut number: u64 = 0;
        // Those who wait hear of the end, too: then nobody holds their answers any more.
        let mut waiting = HashMap::new();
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
                Either::Left((Either::Right(Some((command, done))), _)) => {
                    number += 1;
                    let id = number.to_string();
                    waiting.insert(id.clone(), done);
                    if !say(&mut socket, &ClientMessage::Command { id, command }).await {
                        return was_there;
                    }
                    continue;
                }
                // It was closed, or nothing comes any more.
                _ => return was_there,
            };
            // On a phone that slept it may come before the end of the wait. vswitcher has given this connection up.
            if self.is_silent() {
                return was_there;
            }
            silence = Box::pin(sleep(SILENCE));
            self.heard.set_value(now());
            match follower.hear(&text) {
                Ok(Heard::State(state)) => {
                    was_there = true;
                    // It may have been away because a new one was installed.
                    if self.state.with_untracked(Option::is_none) || self.is_away.get_untracked() {
                        spawn_local(self.look_at_server());
                    }
                    self.state.set(Some(state));
                    self.is_away.set(false);
                    self.is_off.set(false);
                }
                Ok(Heard::Gap) => {
                    if !say(&mut socket, &ClientMessage::State).await {
                        return was_there;
                    }
                }
                Ok(Heard::Answer { id, outcome }) => {
                    self.open
                        .update_value(|open| *open = open.saturating_sub(1));
                    self.answered(&outcome);
                    if let Some(done) = waiting.remove(&id) {
                        // Mostly nobody waits: the state shows it.
                        let _ = done.send(matches!(outcome, Outcome::Done(_)));
                    }
                }
                Ok(Heard::Nothing) => {}
                Ok(Heard::Error(_)) | Err(_) => return was_there,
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

    /// Which version the server has, whether vswitcher is switched off, and how far the clock is from its own. The
    /// clock of a phone can be minutes away.
    async fn look_at_server(self) {
        let answer = get("/api/status").await;
        let server = match &answer {
            Some(answer) => answer.json::<Server>().await.ok(),
            None => None,
        };
        // Without the network nobody knows, and somebody on the way may have answered. Or vswitcher came meanwhile.
        let is_off = server.as_ref().is_some_and(Server::is_off) && self.is_away.get_untracked();
        self.is_off.set(is_off);
        let (Some(answer), Some(server)) = (answer, server) else {
            return;
        };
        let date = answer.headers().get("date");
        let there = date.map_or(f64::NAN, |date| js_sys::Date::parse(&date));
        if !there.is_nan() {
            // It has only whole seconds.
            self.ahead.set(now() - there - 500.0);
        }
        self.server.set(Some(server));
    }

    /// Gives an own LUT to vswitcher, and tells the operator when it was not taken. The state shows it. It has a
    /// connection of its own, so it does not matter that nothing was heard while the page read a big file.
    pub async fn give_lut(self, id: &str, lut: &LutBody) {
        let outcome = async {
            let request = asking(Request::put(&format!("/api/v1/luts/{id}")), UPLOAD);
            let answer = answer(request.json(lut).ok()?.send().await)?;
            answer.json().await.ok()
        };
        match outcome.await {
            Some(outcome) => self.answered(&outcome),
            None => self.tell(vs_words::refused(ErrorCode::Unavailable)),
        }
    }

    pub async fn settings(self) -> Option<Settings> {
        get("/api/v1/settings").await?.json().await.ok()
    }

    /// Asks for a change of a layout.
    pub fn change(self, command: Command) {
        let views = self.views.now.get_untracked().or_else(|| {
            let state = self.state.get_untracked();
            state.map(|state| state.views.clone())
        });
        let Some(mut views) = views else { return };
        layouts::change(&mut views, &command);
        self.views.keep(views, self.ask(command));
    }

    /// Asks for a change of a scene.
    pub fn change_scene(self, command: Command) {
        let all = self.scenes.now.get_untracked().or_else(|| {
            let state = self.state.get_untracked();
            state.map(|state| state.scenes.clone())
        });
        let Some(mut all) = all else { return };
        scenes::change(&mut all, &command);
        self.scenes.keep(all, self.ask(command));
    }

    pub fn set_buttons(self, new: Vec<SourceId>) {
        let settings = self
            .state
            .with_untracked(|state| state.as_deref().map(|state| of_buttons(state, new.clone())));
        let Some(settings) = settings else { return };
        let answer = self.ask(Command::Settings(Box::new(settings)));
        self.buttons.keep(new, answer);
    }
}

/// What was made here of something in the state and vswitcher does not have yet. The operator sees it at once, and the
/// next change is made to it, so quick presses on a slow line are all kept.
pub struct Made<T: Send + Sync + 'static> {
    pub now: RwSignal<Option<T>>,
    /// How many times it was made.
    times: StoredValue<u32>,
}

impl<T: Send + Sync> Copy for Made<T> {}

impl<T: Send + Sync> Clone for Made<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync> Made<T> {
    fn nothing() -> Self {
        Self {
            now: RwSignal::new(None),
            times: StoredValue::new(0),
        }
    }

    /// Until vswitcher has answered. Then the state shows what came of it.
    fn keep(self, new: T, answer: impl Future<Output = bool> + 'static) {
        self.now.set(Some(new));
        self.times.update_value(|n| *n += 1);
        let number = self.times.get_value();
        spawn_local(async move {
            answer.await;
            // A newer one was made from this one, and has an answer of its own.
            if self.times.get_value() == number {
                self.now.set(None);
            }
        });
    }
}

/// In milliseconds, as this computer has it.
fn now() -> f64 {
    js_sys::Date::now()
}

/// It is given up as soon as a connection is.
async fn get(address: &str) -> Option<Response> {
    answer(asking(Request::get(address), SILENCE).send().await)
}

fn asking(request: RequestBuilder, limit: Duration) -> RequestBuilder {
    let limit = AbortSignal::timeout_with_u32(limit.as_millis() as u32);
    let request = request.abort_signal(Some(&limit));
    request.redirect(RequestRedirect::Manual)
}

/// Somebody between the page and vswitcher, such as Cloudflare Access, may want the operator to sign in again: then the
/// page is loaded anew, and the new one is where that is done. An installed page has no button for it.
fn answer(answer: Result<Response, gloo_net::Error>) -> Option<Response> {
    let answer = answer.ok()?;
    if answer.type_() == ResponseType::Opaqueredirect {
        let _ = window().location().reload();
        return None;
    }
    Some(answer)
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
