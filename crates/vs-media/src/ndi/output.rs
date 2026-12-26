use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure};
use tracing::{info, warn};
use vs_api::{NdiTold, Signal, SourceId};

use super::voice::Voice;
use super::{Berth, Feed, Feeds, Packed, Sender, Studio, Told};
use crate::recorder::is_ahead;
use crate::track::{Track, now_ns};
use crate::{Said, held};

/// How often it is looked whether somebody takes the output.
const TURN: Duration = Duration::from_millis(100);
/// Without a picture for so long black goes out, and the operator is told.
const PATIENCE: Duration = Duration::from_secs(1);
/// The time after a failure before it is tried again.
const REST: Duration = Duration::from_secs(2);
/// How often it is looked whether another output has let go of the name.
const SOON: Duration = Duration::from_millis(10);
/// How often an output looks whether the network is another one.
const LOOK: Duration = Duration::from_secs(2);
/// An output that is off waits for the next wish. This is only how often it wakes up.
const LONG: Duration = Duration::from_secs(3600);
/// What is shown before anything came.
const FULL_HD: (u32, u32) = (1920, 1080);

/// What an output is to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Wanted {
    pub name: String,
    pub show: SourceId,
    pub on: bool,
    /// Nothing came from the source yet, and that is no trouble: a camera may be left at home.
    pub may_be_dark: bool,
    /// How much later than it comes the sound belongs to the picture.
    pub delay_ms: i32,
}

impl Wanted {
    /// Whether the network sees another output than before.
    pub fn is_elsewhere(&self, before: &Self) -> bool {
        (self.on, &self.name) != (before.on, &before.name)
    }
}

pub(super) struct Output {
    studio: Studio,
    wanted: Wanted,
    told: Arc<Mutex<Told>>,
    /// Its place in the network.
    open: Option<Open>,
    berth: Arc<Berth>,
    source: Source,
    /// When the last picture came, or since when one could come.
    seen: Instant,
    black: Black,
    trouble: Said,
}

struct Open {
    // They go in this order: the sound before the sender, and both before the name is free.
    voice: Option<Voice>,
    sender: Box<dyn Sender>,
    name: Name,
    /// The port that was told in the log.
    port: Option<u16>,
    /// When it looked at the network.
    looked: Instant,
}

/// Where the pictures come from.
struct Source {
    feeds: Arc<dyn Feeds>,
    /// Only while somebody takes the output: nobody draws what nobody wants.
    feed: Option<Box<dyn Feed>>,
    /// After a failure: until when nothing is tried. It stays until something works again.
    rest: Option<Instant>,
}

impl Source {
    /// Waits for the next picture. After a failure it rests.
    fn next(&mut self, show: &SourceId, within: Duration) -> anyhow::Result<Option<Packed<'_>>> {
        if self.rest.is_some_and(is_ahead) {
            sleep(within);
            return Ok(None);
        }
        // It stays only when something fails before the end, and then the feed is of no use any more.
        if self.rest.replace(Instant::now() + REST).is_some() {
            self.feed = None;
        }
        let feed = match self.feed.take() {
            Some(feed) => feed,
            None => self.feeds.feed(show)?,
        };
        let picture = self.feed.insert(feed).next(within)?;
        self.rest = None;
        Ok(picture)
    }

    /// Takes nothing any more, until the next picture is wanted.
    fn let_go(&mut self) {
        self.feed = None;
    }
}

/// A name that nobody else has in the network.
struct Name {
    name: String,
    studio: Studio,
}

impl Name {
    /// `None` while another output has it.
    fn take(name: &str, studio: &Studio) -> Option<Self> {
        let is_free = held(&studio.names).insert(name.to_owned());
        is_free.then(|| Self {
            name: name.to_owned(),
            studio: studio.clone(),
        })
    }
}

impl Drop for Name {
    fn drop(&mut self) {
        held(&self.studio.names).remove(&self.name);
    }
}

impl Output {
    pub fn new(studio: Studio, wanted: Wanted, told: Arc<Mutex<Told>>, berth: Arc<Berth>) -> Self {
        Self {
            source: Source {
                feeds: Arc::clone(&studio.feeds),
                feed: None,
                rest: None,
            },
            studio,
            wanted,
            told,
            open: None,
            berth,
            seen: Instant::now(),
            black: Black::default(),
            trouble: Said::default(),
        }
    }

    /// Works until nobody can wish anything any more.
    pub fn run(mut self, wishes: &Receiver<Wanted>) {
        let mut next = Instant::now();
        loop {
            held(&self.told).lived = Instant::now();
            match wishes.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(wanted) => {
                    // Any other change waits until it has rested after a failure.
                    if wanted.is_elsewhere(&self.wanted) {
                        next = Instant::now();
                    }
                    self.change(wanted);
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let pause = self.turn().unwrap_or_else(|why| {
                self.tell(Signal::Lost, 0);
                self.say(&format!("{why:#}"));
                // It stays in the network, because its port would go to another one.
                if let Some(open) = &mut self.open {
                    open.voice = None;
                }
                self.source.let_go();
                // Nobody misses a picture while it rests.
                self.seen = Instant::now() + REST;
                REST
            });
            next = Instant::now() + pause;
        }
    }

    /// Those who take the output keep it when only the picture is another one.
    fn change(&mut self, wanted: Wanted) {
        if wanted.is_elsewhere(&self.wanted) {
            // Nothing is known of the new one yet. It is told first, because the other ones can hold it up here.
            self.tell(Signal::Ok, 0);
            self.berth.leave(|| self.open = None);
            self.seen = Instant::now();
        }
        if let Some(voice) = self.open.as_mut().and_then(|open| open.voice.as_mut()) {
            voice.delay(wanted.delay_ms);
        }
        if wanted.show != self.wanted.show || !wanted.on {
            self.source.let_go();
            self.source.rest = None;
        }
        if self.wanted.may_be_dark && !wanted.may_be_dark {
            // Nobody missed a picture until now.
            self.seen = Instant::now();
        }
        self.wanted = wanted;
    }

    /// Sends what is there now. Gives the time until the next turn.
    fn turn(&mut self) -> anyhow::Result<Duration> {
        if !self.wanted.on {
            self.tell(Signal::Off, 0);
            return Ok(LONG);
        }
        let looked = self.open.as_ref().map(|open| open.looked.elapsed());
        if looked.is_none_or(|passed| passed >= LOOK) {
            self.come()?;
        }
        let Some(Open {
            voice,
            sender,
            name,
            port,
            ..
        }) = &mut self.open
        else {
            if self.is_dark() {
                self.tell(Signal::Lost, 0);
                self.say("another output has to come before it");
            }
            return Ok(SOON);
        };
        // It can be another one after the network changed.
        if let Some(now) = sender.port().filter(|now| Some(*now) != *port) {
            *port = Some(now);
            match self.berth.port() {
                Some(known) if known != now => warn!(
                    "{} is on port {now} and not on {known}: some receivers show another output in its place",
                    name.name
                ),
                _ => info!("{} is on port {now}", name.name),
            }
        }
        let receivers = sender.receivers();
        let before = held(&self.told).now.receivers;
        if receivers != before {
            info!("{}: {receivers} take it over NDI", name.name);
        }
        if receivers == 0 {
            self.source.let_go();
            *voice = None;
            self.seen = Instant::now();
            self.tell(Signal::Ok, 0);
            return Ok(TURN);
        }
        if self.wanted.show.as_str() != SourceId::PROGRAM {
            *voice = None;
        } else if let Some(voice) = voice {
            ensure!(!voice.has_ended(), "its sound broke");
        } else {
            let track = Track {
                tape: Arc::clone(&self.studio.tape),
                grid: self.studio.grid(),
                delay_ms: self.wanted.delay_ms,
            };
            *voice = Some(Voice::start(&name.name, track, sender.voice())?);
        }
        self.picture()?;
        let signal = match self.is_dark() && !self.wanted.may_be_dark {
            true => Signal::Lost,
            false => Signal::Ok,
        };
        self.tell(signal, receivers);
        Ok(Duration::ZERO)
    }

    /// Comes into the network. An output that is there looks whether it is another one. When it is not its turn, that is
    /// tried again in the next one, and meanwhile it goes on with its pictures.
    fn come(&mut self) -> anyhow::Result<()> {
        if let Some(open) = &mut self.open {
            let looked = (self.berth).come(|| open.sender.follow_network());
            if let Ok(Some(())) = looked {
                open.looked = Instant::now();
            }
            if looked.is_err() {
                self.open = None;
            }
            return looked.map(drop);
        }
        let Some(name) = Name::take(&self.wanted.name, &self.studio) else {
            if self.is_dark() {
                self.berth.fail();
                bail!("another output still has this name");
            }
            return Ok(());
        };
        let Studio { network, rate, .. } = &self.studio;
        let sender = (self.berth).come(|| network.sender(&name.name, *rate))?;
        self.open = sender.map(|sender| {
            info!("{} is in the network over NDI", name.name);
            // Nobody missed a picture while it waited.
            self.seen = Instant::now();
            Open {
                voice: None,
                sender,
                name,
                port: None,
                looked: Instant::now(),
            }
        });
        Ok(())
    }

    fn is_dark(&self) -> bool {
        self.seen.elapsed() >= PATIENCE
    }

    /// Sends the next picture. When none came for too long, it is black.
    fn picture(&mut self) -> anyhow::Result<()> {
        let is_dark = self.is_dark();
        let grid = self.studio.grid();
        let Some(Open { sender, .. }) = &mut self.open else {
            return Ok(());
        };
        // Black goes out as often as pictures do.
        let slot = Duration::from_nanos(grid.slot_length() * 100);
        let came = (self.source).next(&self.wanted.show, if is_dark { slot } else { TURN });
        let trouble = match came {
            Ok(Some(picture)) => {
                sender.picture(&picture)?;
                self.black.size = (picture.width, picture.height);
                self.seen = Instant::now();
                Some(String::new())
            }
            Ok(None) if is_dark => {
                let now = grid.slot_at(u64::try_from(now_ns() / 100)?);
                sender.picture(&self.black.at(grid.start_ns(now)))?;
                // Why the source rests was said already.
                let is_new = self.source.rest.is_none() && !self.wanted.may_be_dark;
                is_new.then(|| "no picture comes".into())
            }
            Ok(None) => None,
            Err(why) => Some(format!("{why:#}")),
        };
        if let Some(trouble) = trouble {
            self.say(&trouble);
        }
        Ok(())
    }

    fn tell(&self, signal: Signal, receivers: u32) {
        held(&self.told).now = NdiTold { signal, receivers };
    }

    /// Nothing means that all is well again.
    fn say(&mut self, trouble: &str) {
        if self.trouble.is_new(trouble) {
            match trouble {
                "" => info!("{} goes out over NDI again", self.wanted.name),
                _ => warn!("{} does not go out over NDI: {trouble}", self.wanted.name),
            }
        }
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.berth.leave(|| self.open = None);
    }
}

/// What goes out when there is nothing to show.
struct Black {
    /// The width and the height of the last picture.
    size: (u32, u32),
    /// Those of `pixels`.
    made: (u32, u32),
    pixels: Vec<u8>,
}

impl Default for Black {
    fn default() -> Self {
        Self {
            size: FULL_HD,
            made: (0, 0),
            pixels: Vec::new(),
        }
    }
}

impl Black {
    fn at(&mut self, grid_ns: i64) -> Packed<'_> {
        let (width, height) = self.size;
        if self.made != self.size {
            self.made = self.size;
            self.pixels = [128, 16].repeat(width as usize * height as usize);
        }
        Packed {
            width,
            height,
            grid_ns,
            pixels: &self.pixels,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_has_the_size_of_the_last_picture() {
        let mut black = Black::default();
        let first = black.at(7);
        assert_eq!((first.width, first.height, first.grid_ns), (1920, 1080, 7));
        assert_eq!(first.pixels.len(), 1920 * 1080 * 2);
        assert_eq!(first.pixels[..5], [128, 16, 128, 16, 128]);
        black.size = (4, 2);
        assert_eq!(black.at(8).pixels, [128, 16].repeat(8));
    }
}
