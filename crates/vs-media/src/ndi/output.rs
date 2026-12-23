use std::ops::RangeInclusive;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::ensure;
use tracing::{info, warn};
use vs_api::{NdiTold, Signal, SourceId};
use vs_grid::Slot;

use super::{Feed, Feeds, Packed, Sender, Studio};
use crate::recorder::is_ahead;
use crate::tape::Frame;
use crate::track::{Track, now_ns};
use crate::{Said, held};

/// How often it is looked whether somebody takes the output.
const TURN: Duration = Duration::from_millis(100);
/// Without a picture for so long black goes out, and the operator is told.
const PATIENCE: Duration = Duration::from_secs(1);
/// The time after a failure before it is tried again.
const REST: Duration = Duration::from_secs(2);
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
    /// How much later than it comes the sound belongs to the picture.
    pub delay_ms: i32,
}

pub(super) struct Output {
    studio: Studio,
    wanted: Wanted,
    told: Arc<Mutex<NdiTold>>,
    /// Its place in the network.
    open: Option<Open>,
    source: Source,
    /// When the last picture came, or when somebody began to take it.
    seen: Instant,
    black: Black,
    /// The slot whose sound is the next one.
    sound: Option<Slot>,
    trouble: Said,
}

struct Open {
    // It has to go before its name is free.
    sender: Box<dyn Sender>,
    name: Name,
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
    fn take(name: &str, studio: &Studio) -> anyhow::Result<Self> {
        let is_free = held(&studio.names).insert(name.to_owned());
        ensure!(is_free, "another output still has the name {name}");
        Ok(Self {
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
    pub fn new(studio: Studio, wanted: Wanted, told: Arc<Mutex<NdiTold>>) -> Self {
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
            seen: Instant::now(),
            black: Black::default(),
            sound: None,
            trouble: Said::default(),
        }
    }

    /// Works until nobody can wish anything any more.
    pub fn run(mut self, wishes: &Receiver<Wanted>) {
        let mut pause = Duration::ZERO;
        loop {
            match wishes.recv_timeout(pause) {
                Ok(wanted) => {
                    self.change(wanted);
                    pause = Duration::ZERO;
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            pause = self.turn().unwrap_or_else(|why| {
                self.tell(Signal::Lost, 0);
                self.say(&format!("{why:#}"));
                self.open = None;
                self.source.let_go();
                REST
            });
        }
    }

    /// Those who take the output keep it when only the picture is another one.
    fn change(&mut self, wanted: Wanted) {
        if wanted.name != self.wanted.name || !wanted.on {
            self.open = None;
        }
        if wanted.show != self.wanted.show || !wanted.on {
            self.source.let_go();
            self.source.rest = None;
        }
        self.wanted = wanted;
    }

    /// Sends what is there now. Gives the time until the next turn.
    fn turn(&mut self) -> anyhow::Result<Duration> {
        if !self.wanted.on {
            self.tell(Signal::Off, 0);
            return Ok(LONG);
        }
        if self.open.is_none() {
            let name = Name::take(&self.wanted.name, &self.studio)?;
            let sender = (self.studio.network).sender(&self.wanted.name, self.studio.rate)?;
            info!("{} is in the network over NDI", self.wanted.name);
            self.open = Some(Open { sender, name });
        }
        let Some(Open { sender, name }) = &mut self.open else {
            return Ok(TURN);
        };
        let receivers = sender.receivers()?;
        let before = held(&self.told).receivers;
        if receivers != before {
            info!("{}: {receivers} take it over NDI", name.name);
        }
        if receivers == 0 {
            self.source.let_go();
            self.sound = None;
            self.seen = Instant::now();
            self.tell(Signal::Ok, 0);
            return Ok(TURN);
        }
        self.picture()?;
        self.sound()?;
        let signal = match self.is_dark() {
            true => Signal::Lost,
            false => Signal::Ok,
        };
        self.tell(signal, receivers);
        Ok(Duration::ZERO)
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
                self.source
                    .rest
                    .is_none()
                    .then(|| "no picture comes".into())
            }
            Ok(None) => None,
            Err(why) => Some(format!("{why:#}")),
        };
        if let Some(trouble) = trouble {
            self.say(&trouble);
        }
        Ok(())
    }

    /// Sends the sound of the program that is there by now, slot after slot.
    fn sound(&mut self) -> anyhow::Result<()> {
        if self.wanted.show.as_str() != SourceId::PROGRAM {
            self.sound = None;
            return Ok(());
        }
        let Some(Open { sender, .. }) = &mut self.open else {
            return Ok(());
        };
        let track = Track {
            tape: Arc::clone(&self.studio.tape),
            grid: self.studio.grid(),
            delay_ms: self.wanted.delay_ms,
        };
        let newest = track.newest(now_ns());
        for slot in due(self.sound, newest, track.grid.rate()) {
            let planes = planes(&track.of(Slot(slot)));
            sender.sound(track.grid.start_ns(Slot(slot)), &planes)?;
        }
        self.sound = Some(newest.next());
        Ok(())
    }

    fn tell(&self, signal: Signal, receivers: u32) {
        *held(&self.told) = NdiTold { signal, receivers };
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

/// The slots whose sound is to be sent, from the `next` one to the `newest`. When these are too far from each
/// other, somebody began to take it, the output was held up or the clock was set. Then only the newest is sent.
fn due(next: Option<Slot>, newest: Slot, most: u64) -> RangeInclusive<u64> {
    let follows = |next: &Slot| *next <= newest.next() && newest.back(most) < *next;
    next.filter(follows).unwrap_or(newest).0..=newest.0
}

/// All of the left side, and then all of the right one.
fn planes(frames: &[Frame]) -> Vec<f32> {
    let side = |n: usize| frames.iter().map(move |frame| frame[n]);
    side(0).chain(side(1)).collect()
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
    fn sound_goes_slot_after_slot_and_never_from_long_ago() {
        let due =
            |next: Option<u64>, newest| due(next.map(Slot), Slot(newest), 30).collect::<Vec<_>>();
        assert_eq!(due(None, 100), [100]);
        assert_eq!(due(Some(100), 100), [100]);
        assert_eq!(due(Some(98), 100), [98, 99, 100]);
        assert!(due(Some(101), 100).is_empty(), "not twice");
        assert_eq!(due(Some(71), 100).len(), 30);
        assert_eq!(due(Some(70), 100), [100], "it was held up");
        assert_eq!(due(Some(102), 100), [100], "the clock was set back");
    }

    #[test]
    fn the_sides_of_the_sound_follow_each_other() {
        assert_eq!(planes(&[[1.0, -1.0], [2.0, -2.0]]), [1.0, 2.0, -1.0, -2.0]);
    }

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
