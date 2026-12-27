//! A link between two processes. Every question has a connection of its own: one line of JSON goes there, and
//! the answer is one line. Only the answer to [`Ask::Watch`] goes on, with a line for every change. So nothing
//! has to be numbered or kept in step, and whoever does not want the answer any more hangs up.

use std::fs::{self, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixStream as Knock;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::sleep;
use tracing::{debug, info, warn};
use vs_api::{Command, ErrorCode, Failed, Layout, Level, Lut, Outcome, ViewId};
use vs_core::LutTable;

use crate::{Kept, Link, Request, Watch};

/// The first line of a connection.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Ask {
    Command(Command),
    SetView {
        view: ViewId,
        layout: Layout,
    },
    SetLut {
        lut: Lut,
        table: LutTable,
        new: bool,
    },
    Settings,
    Replace {
        read: Box<Kept>,
        commands: Vec<Command>,
    },
    Cameras,
    Performance,
    Sound,
    Watch,
    Level(Level),
}

/// The longest question, in bytes. It is more than the server takes from a client, except for a LUT, of which only
/// the table goes here.
const LONGEST: u64 = 4 << 20;

/// How many changes wait for a client that is slow.
const CHANGES: usize = 256;

/// Listens at `path` for a server on the same computer, of the same user.
pub fn bind(path: &Path) -> io::Result<UnixListener> {
    match Knock::connect(path) {
        Ok(_) => {
            let text = format!("another vswitcher listens at {}", path.display());
            return Err(io::Error::new(ErrorKind::AddrInUse, text));
        }
        // Whoever listened there has ended.
        Err(e) if e.kind() == ErrorKind::ConnectionRefused && is_socket(path) => {
            fs::remove_file(path)?;
        }
        Err(_) => {}
    }
    let socket = UnixListener::bind(path)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    fs::set_permissions(path, Permissions::from_mode(0o600))?;
    Ok(socket)
}

/// A wrong path must not cost anybody a file: it is refused like a socket, too.
fn is_socket(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|it| it.file_type().is_socket())
}

/// Passes what comes to the owner, until the owner is gone.
pub async fn serve(socket: UnixListener, link: Link) {
    let connections = async {
        loop {
            match socket.accept().await {
                Ok((connection, _)) => {
                    let link = link.clone();
                    tokio::spawn(async move {
                        if let Err(e) = answer(connection, link).await {
                            debug!("the server hung up: {e}");
                        }
                    });
                }
                Err(e) => {
                    warn!("nobody can be let in: {e}");
                    sleep(Duration::from_millis(100)).await;
                }
            }
        }
    };
    tokio::select! {
        () = connections => {}
        () = link.closed() => {}
    }
}

async fn answer(connection: UnixStream, link: Link) -> io::Result<()> {
    let (reader, mut writer) = connection.into_split();
    let mut reader = BufReader::new(reader.take(LONGEST));
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    // Nothing more is said, so whatever comes means that nobody waits for the answer.
    let hung_up = async { reader.read_u8().await };
    tokio::select! {
        _ = hung_up => Ok(()),
        done = reply(&line, link, &mut writer) => done,
    }
}

async fn reply(line: &str, link: Link, to: &mut OwnedWriteHalf) -> io::Result<()> {
    let outcome = match serde_json::from_str(line) {
        Ok(Ask::Command(command)) => link.command(command).await,
        Ok(Ask::SetView { view, layout }) => link.set_view(view, layout).await,
        Ok(Ask::SetLut { lut, table, new }) => link.set_lut(lut, table, new).await,
        Ok(Ask::Settings) => match link.settings().await {
            Ok(settings) => return say(to, &settings).await,
            Err(failed) => Outcome::Failed(failed),
        },
        Ok(Ask::Replace { read, commands }) => {
            let outcome = link.replace(*read, commands).await;
            return say(to, &outcome).await;
        }
        Ok(Ask::Cameras) => match link.cameras().await {
            Ok(cameras) => return say(to, &cameras).await,
            Err(failed) => Outcome::Failed(failed),
        },
        Ok(Ask::Performance) => match link.performance().await {
            Ok(performance) => return say(to, &performance).await,
            Err(failed) => Outcome::Failed(failed),
        },
        Ok(Ask::Sound) => match link.sound().await {
            Ok(sound) => return say(to, &sound).await,
            Err(failed) => Outcome::Failed(failed),
        },
        Ok(Ask::Watch) => match link.watch().await {
            Ok(watch) => return tell(to, watch).await,
            Err(failed) => Outcome::Failed(failed),
        },
        Ok(Ask::Level(level)) => link.level(level).await,
        // The server can be newer.
        Err(e) => {
            warn!("the server asks for something else: {e}");
            let text = format!("this vswitcher does not know it: {e}");
            Outcome::Failed(Failed::new(ErrorCode::NotSupported, text))
        }
    };
    say(to, &outcome).await
}

/// The state and then every change, until one is lost: then the other side has to ask anew.
async fn tell(to: &mut OwnedWriteHalf, mut watch: Watch) -> io::Result<()> {
    say(to, &watch.state).await?;
    while let Ok(change) = watch.changes.recv().await {
        say(to, &change).await?;
    }
    Ok(())
}

async fn say(to: &mut OwnedWriteHalf, what: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(what)?;
    line.push(b'\n');
    to.write_all(&line).await
}

/// Takes the requests of a link to whoever listens at `path`.
pub(crate) async fn carry(path: PathBuf, mut requests: mpsc::Receiver<Request>) {
    let way = Arc::new(Way {
        path,
        away: AtomicBool::new(false),
    });
    while let Some(request) = requests.recv().await {
        let way = Arc::clone(&way);
        tokio::spawn(async move {
            match request {
                Request::Command { command, reply } => {
                    way.ask(&Ask::Command(command), reply).await;
                }
                Request::SetView {
                    view,
                    layout,
                    reply,
                } => way.ask(&Ask::SetView { view, layout }, reply).await,
                Request::SetLut {
                    lut,
                    table,
                    new,
                    reply,
                } => way.ask(&Ask::SetLut { lut, table, new }, reply).await,
                Request::Settings { reply } => way.ask(&Ask::Settings, reply).await,
                Request::Replace {
                    read,
                    commands,
                    reply,
                } => way.ask(&Ask::Replace { read, commands }, reply).await,
                Request::Cameras { reply } => way.ask(&Ask::Cameras, reply).await,
                Request::Performance { reply } => way.ask(&Ask::Performance, reply).await,
                Request::Sound { reply } => way.ask(&Ask::Sound, reply).await,
                Request::Watch { reply } => way.watch(reply).await,
                Request::Level { level, reply } => way.ask(&Ask::Level(level), reply).await,
            }
        });
    }
}

/// The way to the owner, as the server has it.
struct Way {
    path: PathBuf,
    /// The last question had no answer. It is told once in the log.
    away: AtomicBool,
}

impl Way {
    /// Passes the answer on. Without one the reply is dropped, and who asked hears that nobody answers.
    async fn ask<T: DeserializeOwned>(&self, ask: &Ask, mut reply: oneshot::Sender<T>) {
        let answered = tokio::select! {
            () = reply.closed() => return,
            answered = self.first(ask) => answered,
        };
        if let Some((answer, _)) = answered {
            let _ = reply.send(answer);
        }
    }

    async fn watch(&self, mut reply: oneshot::Sender<Watch>) {
        let answered = tokio::select! {
            () = reply.closed() => return,
            answered = self.first(&Ask::Watch) => answered,
        };
        let Some((state, mut answers)) = answered else {
            return;
        };
        let (changes, watched) = broadcast::channel(CHANGES);
        let watch = Watch {
            state,
            changes: watched,
        };
        if reply.send(watch).is_err() {
            return;
        }
        // When it returns, `changes` is dropped, and the client hears that vswitcher has ended.
        let pass_on = async {
            while let Ok(change) = read(&mut answers.lines).await {
                if changes.send(change).is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            () = pass_on => {}
            () = changes.closed() => {}
        }
    }

    /// The first line of the answer, and what the others come from.
    async fn first<T: DeserializeOwned>(&self, ask: &Ask) -> Option<(T, Answers)> {
        let asked = async {
            let connection = UnixStream::connect(&self.path).await?;
            let (reader, mut writer) = connection.into_split();
            say(&mut writer, ask).await?;
            let mut lines = BufReader::new(reader).lines();
            let first = read(&mut lines).await?;
            Ok::<_, io::Error>((
                first,
                Answers {
                    lines,
                    _open: writer,
                },
            ))
        };
        let answered = asked.await;
        let away = answered.is_err();
        if self.away.swap(away, Ordering::Relaxed) != away {
            match &answered {
                Ok(_) => info!("vswitcher at {} answers again", self.path.display()),
                Err(e) => warn!("vswitcher at {} does not answer: {e}", self.path.display()),
            }
        }
        answered.ok()
    }
}

/// What comes after the first line.
struct Answers {
    lines: Lines<BufReader<OwnedReadHalf>>,
    /// The other side takes its end for a sign that nobody waits.
    _open: OwnedWriteHalf,
}

async fn read<T: DeserializeOwned>(from: &mut Lines<BufReader<OwnedReadHalf>>) -> io::Result<T> {
    let line = from.next_line().await?;
    let line = line.ok_or(ErrorKind::UnexpectedEof)?;
    Ok(serde_json::from_str(&line)?)
}
