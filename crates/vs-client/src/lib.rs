//! The connection of our own programs to vswitcher. They are clients of API v1 like any other.

use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, bail};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use tokio::net::TcpStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep, timeout, timeout_at};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};
use tracing::{debug, info, warn};
use vs_api::{
    ClientMessage, Command, ErrorCode, Follower, Heard, Level, Outcome, State, Told, Warning,
};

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

/// The connection to vswitcher, on a thread of its own. It comes back by itself. Clones have the same one.
#[derive(Clone)]
pub struct Remote(UnboundedSender<Word>);

/// What goes to vswitcher.
enum Word {
    Command(Command),
    Level(Level),
}

impl Remote {
    /// `client` is the name under which vswitcher has it in its log. `address` is a host with a port. `news`
    /// gives `false` when nobody wants them any more.
    pub fn start(
        client: &str,
        address: String,
        news: impl Fn(News) -> bool + Send + 'static,
    ) -> std::io::Result<Self> {
        let client = format!("{client} {}", env!("CARGO_PKG_VERSION"));
        let (sender, mut words) = unbounded_channel();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        thread::Builder::new()
            .name("remote".into())
            .spawn(move || runtime.block_on(keep(client, address, &mut words, news)))?;
        Ok(Self(sender))
    }

    /// Without a connection a command is dropped. It must not be done later, when nobody expects it.
    pub fn send(&self, command: Command) {
        // The thread ends only after the last news.
        let _ = self.0.send(Word::Command(command));
    }

    /// Says how loud the program is. There is no answer, and without a connection it is dropped.
    pub fn send_level(&self, level: Level) {
        let _ = self.0.send(Word::Level(level));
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
    words: &mut UnboundedReceiver<Word>,
    news: impl Fn(News) -> bool,
) {
    let url = format!("ws://{address}/api/v1/ws");
    let mut last = String::new();
    loop {
        let why = match talk(&client, &url, words, &news).await {
            Ok(()) => return,
            Err(why) => format!("{why:#}"),
        };
        if why != last {
            warn!("no connection to vswitcher at {address}: {why}");
            last = why;
        }
        // vswitcher can be off for days, and somebody goes on sending.
        while words.try_recv().is_ok() {}
        if !news(News::Away) {
            return;
        }
        sleep(AGAIN).await;
    }
}

/// What is known of the levels of the sound in a connection. They have no answer, and an older server, which does not
/// know them, answers each with an error.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Levels {
    NotSent,
    Sent,
    Refused,
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// One connection. It ends well only when nobody wants the news.
async fn talk(
    client: &str,
    url: &str,
    words: &mut UnboundedReceiver<Word>,
    news: &impl Fn(News) -> bool,
) -> anyhow::Result<()> {
    let (mut socket, _) = timeout(SILENCE, connect_async(url))
        .await
        .context("no answer")??;
    let client = client.to_owned();
    say(&mut socket, &ClientMessage::Hello { client }).await?;
    while words.try_recv().is_ok() {}
    info!("connected to {url}");

    let mut follower = Follower::default();
    let mut number: u64 = 0;
    let mut heard = Instant::now();
    let mut levels = Levels::NotSent;
    loop {
        let message = tokio::select! {
            message = timeout_at(heard + SILENCE, socket.next()) => {
                message.context("nothing comes")?
            }
            word = words.recv() => {
                let command = match word {
                    Some(Word::Command(command)) => command,
                    Some(Word::Level(level)) => {
                        if levels != Levels::Refused {
                            say(&mut socket, &Told::Level(level)).await?;
                            levels = Levels::Sent;
                        }
                        continue;
                    }
                    // The program does not want it any more.
                    None => return Ok(()),
                };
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
        let is_wanted = match follower.hear(&text)? {
            Heard::State(state) => news(News::State(state)),
            Heard::Gap => {
                say(&mut socket, &ClientMessage::State).await?;
                continue;
            }
            Heard::Answer { id, outcome } => match outcome {
                Outcome::Done(done) => done.warning.is_none_or(|w| news(News::Warned(w))),
                Outcome::Failed(failed) => {
                    warn!("command {id} refused: {}", failed.error.message);
                    news(News::Refused(failed.error.code))
                }
            },
            Heard::Error(error) => match levels {
                Levels::NotSent => bail!("{}", error.message),
                Levels::Sent => {
                    warn!("vswitcher takes no level of the sound: {}", error.message);
                    levels = Levels::Refused;
                    continue;
                }
                // Those that were on their way.
                Levels::Refused => continue,
            },
            Heard::Nothing => continue,
        };
        if !is_wanted {
            return Ok(());
        }
    }
}

async fn say(socket: &mut Socket, message: &impl Serialize) -> anyhow::Result<()> {
    let text = serde_json::to_string(message)?;
    Ok(socket.send(Message::text(text)).await?)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use vs_api::ChannelLevel;

    use super::*;

    /// What waits there for days would take all memory.
    #[tokio::test]
    async fn nothing_waits_for_a_vswitcher_that_is_away() {
        let (sender, mut words) = unbounded_channel();
        let remote = Remote(sender);
        let level = Level {
            channels: [ChannelLevel {
                peak_db: -9.0,
                held_db: -9.0,
            }; 2],
            lufs: None,
        };
        remote.send_level(level);
        let away = std::cell::Cell::new(0);
        let news = |_| {
            away.set(away.get() + 1);
            false
        };
        keep("test".into(), "127.0.0.1:9".into(), &mut words, news).await;
        assert_eq!((away.get(), words.len()), (1, 0));
    }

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
