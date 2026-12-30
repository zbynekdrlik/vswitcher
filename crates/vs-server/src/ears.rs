//! The sound of the program to hear, for the pages. Who has it gives it only while a page listens, and it is encoded
//! once for all of them. How a page plays it, and what one that is slow or gone gets, is `wstack-listen`.

use std::io::{Error, Result};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State as Shared;
use axum::extract::ws::{Message, WebSocket};
use axum::response::{IntoResponse, Response};
use tokio::io::AsyncReadExt;
use tokio::net::UnixStream;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{Notify, broadcast, watch};
use tokio::time::{sleep, timeout};
use tracing::{info, warn};
use wstack_listen::encode::Encoder;
use wstack_listen::send::{Beat, Line, newest, within};
use wstack_listen::{FRAME, SIDES};
use wstack_state::Refused;
use wstack_view::Upgrade;

use crate::App;

/// Something comes a hundred times a second. After this there is no sound.
const SILENT: Duration = Duration::from_secs(1);
/// Who has the sound is looked for again after this.
const AGAIN: Duration = Duration::from_secs(1);
/// So many packets wait for a page, more than one that keeps up needs.
const WAIT: usize = 16;
/// A page only answers pings and says goodbye.
const LONGEST_WORD: usize = 1024;

const NOBODY: &str = "zvuk nejde, časť vswitchera, ktorá ho prijíma, nebeží";
const NOTHING: &str = "zvuk z pultu neprichádza";

/// Where the sound of the program comes from: left and right in turn, 48,000 a second, each as an `f32` with its lowest
/// byte first, and nothing while there is none.
#[derive(Clone)]
pub enum Sound {
    /// `vswitcher-media` gives it at this socket. It need not be there yet.
    At(PathBuf),
    /// Another one with each call, from somebody in this program.
    From(fn() -> Result<UnixStream>),
}

impl Sound {
    async fn open(&self) -> Result<UnixStream> {
        match self {
            Self::At(socket) => UnixStream::connect(socket).await,
            Self::From(open) => open(),
        }
    }
}

/// Listens for all pages together.
#[derive(Clone)]
pub(crate) struct Ears(Arc<Inner>);

struct Inner {
    /// As Opus.
    packets: broadcast::Sender<Bytes>,
    /// Why there is no sound, when that is known.
    why: watch::Sender<Option<&'static str>>,
    /// Somebody wants to listen.
    came: Notify,
}

impl Ears {
    /// Without a sound the pages are told so. Has to be called inside of tokio.
    pub fn new(sound: Option<Sound>) -> Self {
        let inner = Arc::new(Inner {
            packets: broadcast::channel(WAIT).0,
            why: watch::channel(sound.is_none().then_some(NOBODY)).0,
            came: Notify::new(),
        });
        if let Some(sound) = sound {
            tokio::spawn(work(sound, Arc::clone(&inner)));
        }
        Self(inner)
    }

    async fn tell(self, mut page: WebSocket) -> std::result::Result<(), axum::Error> {
        let mut why = self.0.why.subscribe();
        let mut packets = self.0.packets.subscribe();
        self.0.came.notify_one();
        let mut line = Line::new();
        // That is said at once, too.
        why.mark_changed();
        loop {
            let next = tokio::select! {
                packet = newest(&mut packets) => match packet {
                    Ok(packet) if line.takes() => Message::Binary(packet),
                    Ok(_) | Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return Ok(()),
                },
                Ok(()) = why.changed() => {
                    let why = why.borrow_and_update().map(str::to_owned);
                    line.silent(why.clone());
                    Message::Text(why.unwrap_or_default().into())
                }
                beat = line.beat() => match beat {
                    Beat::Ping(number) => Message::Ping(number.into()),
                    Beat::Say(why) => Message::Text(why.into()),
                    Beat::Gone => return Ok(()),
                },
                said = page.recv() => {
                    match said.transpose()? {
                        Some(Message::Pong(number)) => line.pong(&number),
                        Some(Message::Close(_)) | None => return Ok(()),
                        Some(_) => line.heard(),
                    }
                    continue;
                }
            };
            if !within(page.send(next)).await {
                return Ok(());
            }
        }
    }
}

impl Inner {
    fn is_wanted(&self) -> bool {
        self.packets.receiver_count() > 0
    }

    /// Whether that is new.
    fn say(&self, why: Option<&'static str>) -> bool {
        let is_new = self.why.send_if_modified(|now| {
            let is_new = *now != why;
            *now = why;
            is_new
        });
        if is_new {
            info!("the sound for the pages: {}", why.unwrap_or("it comes"));
        }
        is_new
    }
}

async fn work(sound: Sound, inner: Arc<Inner>) {
    loop {
        inner.came.notified().await;
        while inner.is_wanted() {
            if let Err(why) = listen(&sound, &inner).await {
                if inner.say(Some(NOBODY)) {
                    warn!("no sound for the pages: {why}");
                }
                sleep(AGAIN).await;
            }
        }
        // Whoever comes next is not told how it was.
        inner.why.send_replace(None);
    }
}

/// While somebody wants it.
async fn listen(sound: &Sound, inner: &Inner) -> Result<()> {
    const PACKET: usize = FRAME * SIDES * size_of::<f32>();
    let mut sound = sound.open().await?;
    let mut encoder = Encoder::new().map_err(Error::other)?;
    let mut heard = Vec::new();
    while inner.is_wanted() {
        match timeout(SILENT, sound.read_buf(&mut heard)).await {
            Ok(Ok(0)) => return Err(Error::other("who gave it is gone")),
            Ok(Ok(_)) => {}
            Ok(Err(why)) => return Err(why),
            Err(_) => {
                inner.say(Some(NOTHING));
            }
        }
        let whole = heard.len() / PACKET * PACKET;
        for packet in heard[..whole].chunks(PACKET) {
            let (samples, _) = packet.as_chunks();
            let samples: Vec<_> = samples.iter().map(|x| f32::from_le_bytes(*x)).collect();
            let packet = encoder.encode(&samples).map_err(Error::other)?;
            inner.say(None);
            // Nobody may be there any more.
            let _ = inner.packets.send(packet.into());
        }
        heard.drain(..whole);
    }
    Ok(())
}

/// The sound of the program, as long as the page stays.
pub(crate) async fn program(Shared(app): Shared<App>, page: Upgrade) -> Response {
    let page = match page {
        Ok(page) => page,
        Err(e) => return Refused::bad_request(e.body_text()).into_response(),
    };
    let ears = app.ears.clone();
    let page = page
        .max_message_size(LONGEST_WORD)
        .max_frame_size(LONGEST_WORD);
    page.on_upgrade(async move |page| {
        // It ends with the page, and that is no fault.
        let _ = ears.tell(page).await;
    })
}
