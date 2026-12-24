use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::ensure;
use tracing::{info, warn};
use vs_api::{NdiTold, Signal, SourceId};

use super::voice::Voice;
use super::{Feed, Feeds, Packed, Place, Sender, Studio};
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
/// An output that is off waits for the next wish. This is only how often it wakes up.
const LONG: Duration = Duration::from_secs(3600);
/// Where the receivers on a strih know the program. They come back by the port and do not look at the name.
const PROGRAM_PORT: u16 = 5961;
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

pub(super) struct Output {
    studio: Studio,
    wanted: Wanted,
    told: Arc<Mutex<NdiTold>>,
    /// Its place in the network.
    open: Option<Open>,
    /// Its place among those who come into the network with it.
    place: Option<Place>,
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

/// What is wrong with the port of an output that shows this.
fn misplaced(show: &SourceId, port: Option<u16>) -> Option<String> {
    let port = port.filter(|port| *port != PROGRAM_PORT)?;
    let is_program = show.as_str() == SourceId::PROGRAM;
    is_program.then(|| {
        format!("on port {port} and not on {PROGRAM_PORT}: some receivers show another output in its place")
    })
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
    pub fn new(
        studio: Studio,
        wanted: Wanted,
        told: Arc<Mutex<NdiTold>>,
        place: Option<Place>,
    ) -> Self {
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
            place,
            seen: Instant::now(),
            black: Black::default(),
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
                self.place = None;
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
        match &self.open {
            None => self.seen = Instant::now(),
            Some(Open { voice, .. }) => {
                if let Some(voice) = voice {
                    voice.delay(wanted.delay_ms);
                }
            }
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
            self.place = None;
            return Ok(LONG);
        }
        if self.open.is_none() {
            if (self.place.as_ref()).is_some_and(|place| !self.studio.is_first(place)) {
                return Ok(SOON);
            }
            let Some(name) = Name::take(&self.wanted.name, &self.studio) else {
                ensure!(!self.is_dark(), "another output still has this name");
                return Ok(SOON);
            };
            let sender = (self.studio.network).sender(&name.name, self.studio.rate)?;
            let port = sender.port();
            let at = port.map_or("an unknown port".into(), |port| format!("port {port}"));
            info!("{} is in the network over NDI, on {at}", name.name);
            if let Some(trouble) = misplaced(&self.wanted.show, port) {
                warn!("{}: {trouble}", name.name);
            }
            self.open = Some(Open {
                voice: None,
                sender,
                name,
            });
            self.place = None;
        }
        let Some(Open {
            voice,
            sender,
            name,
        }) = &mut self.open
        else {
            return Ok(TURN);
        };
        let receivers = sender.receivers()?;
        let before = held(&self.told).receivers;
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

    #[test]
    fn only_the_program_has_a_port_of_its_own() {
        let [program, crew] = ["program", "crew"].map(SourceId::from);
        assert_eq!(misplaced(&program, Some(5961)), None);
        let trouble = misplaced(&program, Some(5963)).unwrap();
        assert!(
            trouble.starts_with("on port 5963 and not on 5961"),
            "{trouble}"
        );
        assert_eq!(misplaced(&crew, Some(5963)), None);
        assert_eq!(misplaced(&program, None), None, "nobody knows it");
    }
}
