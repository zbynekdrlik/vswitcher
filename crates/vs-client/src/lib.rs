//! The connection of our own programs to vswitcher. They are clients of API v1 like any other.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, bail};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep, timeout, timeout_at};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use tracing::{debug, info, warn};
use vs_api::{Change, ClientMessage, Command, ErrorCode, Outcome, ServerMessage, State, Warning};

/// vswitcher sends something every second.
const SILENCE: Duration = Duration::from_secs(3);
const AGAIN: Duration = Duration::from_millis(500);

/// What comes from vswitcher.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    /// It changed, or the connection is there again.
    State(Arc<State>),
    /// There is no connection. The last state may not be true any more.
    Away,
    /// A command was not done.
    Refused(ErrorCode),
    /// A command was done, but the operator should know something.
    Warned(Warning),
}

/// The connection to vswitcher, on a thread of its own. It comes back by itself.
pub struct Remote(UnboundedSender<Command>);

impl Remote {
    /// `client` is the name under which vswitcher has it in its log. `address` is a host with a port. `news`
    /// gives `false` when nobody wants them any more.
    pub fn start(
        client: &str,
        address: String,
        news: impl Fn(News) -> bool + Send + 'static,
    ) -> std::io::Result<Self> {
        let client = format!("{client} {}", env!("CARGO_PKG_VERSION"));
        let (sender, commands) = unbounded_channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        thread::Builder::new()
            .name("remote".into())
            .spawn(move || runtime.block_on(keep(client, address, commands, news)))?;
        Ok(Self(sender))
    }

    /// Without a connection a command is dropped. It must not be done later, when nobody expects it.
    pub fn send(&self, command: Command) {
        // The thread ends only after the last news.
        let _ = self.0.send(command);
    }

    /// Whether its thread is gone, so that nothing comes any more.
    pub fn has_ended(&self) -> bool {
        self.0.is_closed()
    }
}

/// Connects again and again until nobody wants the news.
async fn keep(
    client: String,
    address: String,
    mut commands: UnboundedReceiver<Command>,
    news: impl Fn(News) -> bool,
) {
    let url = format!("ws://{address}/api/v1/ws");
    let mut last = String::new();
    loop {
        let why = match talk(&client, &url, &mut commands, &news).await {
            Ok(()) => return,
            Err(why) => format!("{why:#}"),
        };
        if why != last {
            warn!("no connection to vswitcher at {address}: {why}");
            last = why;
        }
        if !news(News::Away) {
            return;
        }
        sleep(AGAIN).await;
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// One connection. It ends well only when nobody wants the news.
async fn talk(
    client: &str,
    url: &str,
    commands: &mut UnboundedReceiver<Command>,
    news: &impl Fn(News) -> bool,
) -> anyhow::Result<()> {
    let (mut socket, _) = timeout(SILENCE, connect_async(url))
        .await
        .context("no answer")??;
    let client = client.to_owned();
    say(&mut socket, &ClientMessage::Hello { client }).await?;
    while commands.try_recv().is_ok() {}
    info!("connected to {url}");

    let mut state: Option<Arc<State>> = None;
    let mut number: u64 = 0;
    let mut heard = Instant::now();
    loop {
        let message = tokio::select! {
            message = timeout_at(heard + SILENCE, socket.next()) => {
                message.context("nothing comes")?
            }
            command = commands.recv() => {
                // The program does not want it any more.
                let Some(command) = command else { return Ok(()) };
                number += 1;
                // The recorder reports every second.
                match command {
                    Command::Recorder(_) => debug!("command {number}: {command:?}"),
                    _ => info!("command {number}: {command:?}"),
                }
                let id = number.to_string();
                say(&mut socket, &ClientMessage::Command { id, command }).await?;
                continue;
            }
        };
        heard = Instant::now();
        let text = match message.context("it was closed")?? {
            Message::Text(text) => text,
            _ => continue,
        };
        let new = match serde_json::from_str(&text)? {
            ServerMessage::State { state } => Arc::new(*state),
            ServerMessage::Change(change) => {
                let Some(before) = state.as_ref().filter(|s| s.rev + 1 == change.rev) else {
                    say(&mut socket, &ClientMessage::State).await?;
                    continue;
                };
                Arc::new(changed(before, change)?)
            }
            ServerMessage::Result { id, outcome } => {
                let wanted = match outcome {
                    Outcome::Done(done) => done.warning.is_none_or(|w| news(News::Warned(w))),
                    Outcome::Failed(failed) => {
                        warn!("command {id} refused: {}", failed.error.message);
                        news(News::Refused(failed.error.code))
                    }
                };
                if !wanted {
                    return Ok(());
                }
                continue;
            }
            ServerMessage::Error { error } => bail!("{}", error.message),
            ServerMessage::Alive { .. } | ServerMessage::Unknown => continue,
        };
        state = Some(Arc::clone(&new));
        if !news(News::State(new)) {
            return Ok(());
        }
    }
}

async fn say(socket: &mut Socket, message: &ClientMessage) -> anyhow::Result<()> {
    let text = serde_json::to_string(message)?;
    Ok(socket.send(Message::text(text)).await?)
}

fn changed(before: &State, change: Change) -> serde_json::Result<State> {
    let mut state = serde_json::to_value(before)?;
    for (field, value) in change.set {
        state[field] = value;
    }
    state["rev"] = change.rev.into();
    serde_json::from_value(state)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn it_is_known_when_nothing_comes_any_more() {
        let nobody = || "127.0.0.1:9".to_string();
        let goes_on = Remote::start("test", nobody(), |_| true).unwrap();
        let ends = Remote::start("test", nobody(), |_| false).unwrap();
        let start = Instant::now();
        while !ends.has_ended() {
            assert!(start.elapsed() < Duration::from_secs(20), "it never ends");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!goes_on.has_ended());
    }
}
