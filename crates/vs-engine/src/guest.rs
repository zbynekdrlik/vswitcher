//! What lies over the cameras: web pages and NDI sources. Each has a thread that takes its pictures, makes
//! layers of them on the card and puts them on the same grid as the cameras.

mod ndi;
mod page;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use grid_source::{Ending, Track};
use rig_core::slots::{Grid, Slot, Ticks};
use tracing::{info, warn};
use vs_api::{Signal, Source, SourceId, SourceKind};
use vs_gpu::{Layer, Layers};
use vs_level::{Ear, Hearing, Sound};

use self::ndi::Ndi;
use self::page::Page;
use crate::mixing::Shelf;
use crate::ndi::Library;
use crate::program::Came;

/// The longest wait for a picture, before the thread looks whether something changed.
pub(crate) const TURN: Duration = Duration::from_millis(100);
/// The time after a failure before it is tried again.
const AGAIN: Duration = Duration::from_secs(1);

/// What came from a guest.
pub enum Fed {
    /// With its stamp, in 100 ns since the Unix epoch.
    Picture(Layer, u64),
    /// Only from one that is to be heard.
    Sound(Sound),
}

/// Where the pictures of a guest come from.
pub trait Feed: Send {
    /// Waits for the next picture from `address`, about [`TURN`] at most, and makes a layer of it. Sound that comes
    /// before it is given at once.
    fn next(&mut self, address: &str, layers: &mut Layers) -> anyhow::Result<Option<Fed>>;

    /// Whether the camera is seen where the next pictures cover nothing. A page is made to lie over a camera, so
    /// only NDI asks for it.
    fn be_transparent(&mut self, _is_it: bool) {}

    /// Whether its sound is wanted. A page has none.
    fn be_heard(&mut self, _is_it: bool) {}

    /// Lets go of everything: it is not used now, or the card is another one.
    fn leave(&mut self);
}

/// Gives a source its feed, when it is a page or an NDI source.
pub type Feeds = Box<dyn Fn(&Source) -> Option<Box<dyn Feed>> + Send>;

/// The real ones. `share` is where `vswitcher-pages` offers its pictures; without it there are no pages. `library`
/// takes the sources of NDI.
pub fn feeds(share: Option<PathBuf>, library: Library) -> Feeds {
    Box::new(move |source| match (source.kind, &share) {
        (SourceKind::Page, Some(share)) => Some(Box::new(Page::new(share, &source.id))),
        (SourceKind::Ndi, _) => Some(Box::new(Ndi::new(library))),
        _ => None,
    })
}

/// A page or an NDI source as the program uses it.
pub struct Guest {
    id: SourceId,
    shelf: Shelf,
    /// The slots in a second.
    rate: u64,
    held: Arc<Mutex<Held>>,
    ending: Arc<Ending>,
    thread: Option<JoinHandle<()>>,
    /// The last one told in the log.
    signal: Signal,
    /// What was heard for the last slot.
    hearing: Option<Hearing>,
}

/// What the thread of the guest and the program share.
struct Held {
    /// Empty when the guest is not used.
    address: String,
    is_transparent: bool,
    is_heard: bool,
    /// The source was deleted.
    is_over: bool,
    track: Track<Layer>,
    /// It listens as long as pictures come.
    ear: Ear,
}

impl Held {
    /// Whether pictures from this address are still wanted.
    fn wants(&self, address: &str) -> bool {
        !self.is_over && self.address == address
    }
}

struct Reception {
    id: SourceId,
    shelf: Shelf,
    grid: Grid,
    held: Arc<Mutex<Held>>,
    ending: Arc<Ending>,
    feed: Box<dyn Feed>,
    patience: Duration,
    /// Why nothing came the last time, so that the log tells it once.
    trouble: String,
}

impl Guest {
    /// The card may take `patience` for one layer. After more than that it rests for a while.
    pub fn start(
        id: SourceId,
        grid: Grid,
        shelf: Shelf,
        feed: Box<dyn Feed>,
        patience: Duration,
        ending: Arc<Ending>,
    ) -> std::io::Result<Self> {
        let held = Arc::new(Mutex::new(Held {
            address: String::new(),
            is_transparent: true,
            is_heard: false,
            is_over: false,
            track: Track::new(grid.rate()),
            ear: Ear::default(),
        }));
        let reception = Reception {
            id: id.clone(),
            shelf: shelf.clone(),
            grid,
            held: Arc::clone(&held),
            ending: Arc::clone(&ending),
            feed,
            patience,
            trouble: String::new(),
        };
        let thread = thread::Builder::new()
            .name(id.as_str().to_owned())
            .spawn(move || reception.run())?;
        Ok(Self {
            id,
            shelf,
            rate: grid.rate(),
            held,
            ending,
            thread: Some(thread),
            signal: Signal::Off,
            hearing: None,
        })
    }

    pub fn id(&self) -> &SourceId {
        &self.id
    }

    /// From where its pictures come from now on. Never waits. What came from another address is not shown
    /// any more.
    pub fn follow(&self, address: &str) {
        let mut held = lock(&self.held);
        if held.address != address {
            address.clone_into(&mut held.address);
            held.track = Track::new(self.rate);
            held.ear = Ear::default();
        }
    }

    /// Whether the camera is seen where its pictures cover nothing. Never waits. The picture that is awaited just now
    /// can still be as before.
    pub fn be_transparent(&self, is_it: bool) {
        lock(&self.held).is_transparent = is_it;
    }

    /// Whether its sound is wanted. Never waits.
    pub fn be_heard(&self, is_it: bool) {
        let mut held = lock(&self.held);
        if held.is_heard != is_it {
            held.is_heard = is_it;
            held.ear = Ear::default();
        }
    }

    /// What was heard of it when it was taken. `None` when its sound is not wanted, or when it had no pictures that
    /// sound could come with.
    pub fn heard(&self) -> Option<Hearing> {
        self.hearing
    }

    /// What it has for a slot: its own picture, or the last one before it. A page paints only when
    /// something changes, so a slot without a new picture is nothing bad; a second without one is.
    pub fn take(&mut self, wanted: Slot) -> Came<Layer> {
        let inputs = self.shelf.now();
        let mut held = lock(&self.held);
        let mut picture = held.track.take(wanted).cloned();
        if (picture.as_ref()).is_some_and(|layer| !inputs.has_layer(layer)) {
            // It was made on a card that was open before, and cannot be shown any more.
            held.track = Track::new(self.rate);
            picture = None;
        }
        let signal = match &picture {
            None => Signal::Off,
            Some(_) if held.track.silence() >= self.rate => Signal::Lost,
            Some(_) => Signal::Ok,
        };
        if signal != Signal::Ok {
            // When it comes back, its first sound may be a moment behind its first picture.
            held.ear = Ear::default();
        }
        let hearing = held.is_heard.then(|| held.ear.tell()).flatten();
        drop(held);
        match (self.hearing, hearing) {
            (Some(Hearing::Level(_)), Some(Hearing::Nothing)) => {
                warn!("{}: its pictures come without sound", self.id);
            }
            (Some(Hearing::Nothing), Some(Hearing::Level(_))) => {
                info!("{}: its sound comes again", self.id);
            }
            _ => {}
        }
        self.hearing = hearing;
        if signal != self.signal {
            info!("{}: {:?}, was {:?}", self.id, signal, self.signal);
            self.signal = signal;
        }
        Came {
            source: self.id.clone(),
            picture,
            signal,
        }
    }
}

impl Guest {
    /// The source was deleted. Its thread ends by itself, because the one who says it cannot wait.
    pub fn leave(mut self) {
        lock(&self.held).is_over = true;
        self.thread = None;
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.ending.wait(thread);
        }
    }
}

/// It stays whole even when a thread panics while it holds it: at worst one picture is gone.
fn lock(held: &Mutex<Held>) -> MutexGuard<'_, Held> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Reception {
    fn run(mut self) {
        let mut layers = None;
        while !self.ending.is_told() {
            let held = lock(&self.held);
            if held.is_over {
                break;
            }
            let (is_transparent, is_heard) = (held.is_transparent, held.is_heard);
            let address = held.address.clone();
            drop(held);
            if address.is_empty() {
                self.feed.leave();
                layers = None;
                thread::sleep(TURN);
                continue;
            }
            self.feed.be_transparent(is_transparent);
            self.feed.be_heard(is_heard);
            self.go_on(&address, &mut layers);
        }
    }

    /// Takes the next picture. When that fails, it says why, lets go of the source and rests.
    ///
    /// The place on the card stays. To make a new one is to call the driver, and when another program is in it just
    /// then, the program of vswitcher waits too. For a source that is off that would be at every attempt (#132).
    fn go_on(&mut self, address: &str, layers: &mut Option<Layers>) {
        let turn = AssertUnwindSafe(|| self.turn(address, layers));
        let why = match catch_unwind(turn) {
            Ok(Ok(())) => return,
            Ok(Err(why)) => format!("{why:#}"),
            // The panic itself is in the log already.
            Err(_) => {
                *layers = None;
                "it broke".into()
            }
        };
        self.tell(why);
        self.feed.leave();
        self.rest(address);
    }

    fn turn(&mut self, address: &str, layers: &mut Option<Layers>) -> anyhow::Result<()> {
        let inputs = self.shelf.now();
        let layers = match layers {
            Some(open) if open.are_of(&inputs) => open,
            _ => {
                self.feed.leave();
                *layers = None;
                layers.insert(inputs.layers(self.patience)?)
            }
        };
        let (layer, stamp) = match self.feed.next(address, layers)? {
            Some(Fed::Picture(layer, stamp)) => (layer, stamp),
            Some(Fed::Sound(sound)) => {
                let mut held = lock(&self.held);
                if held.wants(address) {
                    held.ear.hear(sound, Instant::now());
                }
                return Ok(());
            }
            None => return Ok(()),
        };
        self.tell(String::new());
        let slot = self.grid.slot_of_stamp(stamp);
        let now = self.grid.slot_at(Ticks::now());
        let mut held = lock(&self.held);
        // It may have been sent elsewhere meanwhile.
        if held.wants(address) {
            held.track.put(slot, now, layer);
            held.ear.see(Instant::now());
        }
        Ok(())
    }

    /// Waits before the next attempt, but not when it gets another address.
    fn rest(&self, address: &str) {
        let turns = AGAIN.as_millis() / TURN.as_millis();
        for _ in 0..turns {
            if self.ending.is_told() || !lock(&self.held).wants(address) {
                return;
            }
            thread::sleep(TURN);
        }
    }

    /// Says once why nothing comes, and that it comes again.
    fn tell(&mut self, trouble: String) {
        if self.trouble != trouble {
            match trouble.as_str() {
                "" => info!("{}: its pictures come again", self.id),
                why => warn!("{}: {why}", self.id),
            }
            self.trouble = trouble;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use anyhow::bail;
    use av_ndi::library::NdiLibrary;
    use vs_core::Switcher;
    use vs_gpu::{Choice, Setup, Size};

    use super::*;
    use crate::mixing::Mixing;

    const LONG: Duration = Duration::from_secs(20);

    /// A source that is switched off.
    struct Nobody;

    impl Feed for Nobody {
        fn next(&mut self, address: &str, _: &mut Layers) -> anyhow::Result<Option<Fed>> {
            match address {
                "broken" => panic!("on purpose"),
                _ => bail!("nobody is there"),
            }
        }

        fn leave(&mut self) {}
    }

    /// To make a place on the card is to call the driver. When another program is in it just then, the program waits
    /// with the source (#132).
    #[test]
    fn a_source_that_is_off_keeps_its_place_on_the_card() {
        let setup = Setup {
            choice: Choice::Software,
            size: Size {
                width: 8,
                height: 4,
            },
            pictures: 1,
            layers: 1,
            slots: 1,
        };
        let mixing = Mixing::start(setup, LONG, LONG).unwrap();
        let grid = Grid::new(NonZeroU32::new(30).unwrap());
        let held = Held {
            address: String::new(),
            is_transparent: true,
            is_heard: false,
            is_over: false,
            track: Track::new(grid.rate()),
            ear: Ear::default(),
        };
        let mut reception = Reception {
            id: "sp-program".into(),
            shelf: mixing.shelf(),
            grid,
            held: Arc::new(Mutex::new(held)),
            ending: Arc::new(Ending::new(LONG)),
            feed: Box::new(Nobody),
            patience: LONG,
            trouble: String::new(),
        };
        let mut layers = None;
        reception.go_on("RESOLUME", &mut layers);
        assert_eq!(reception.trouble, "nobody is there");
        assert!(layers.is_some());
        // Nobody knows what is left of it after this.
        reception.go_on("broken", &mut layers);
        assert_eq!(reception.trouble, "it broke");
        assert!(layers.is_none());
    }

    #[test]
    fn nothing_is_wanted_from_another_address_or_after_the_end() {
        let mut held = Held {
            address: "http://a/".into(),
            is_transparent: true,
            is_heard: false,
            is_over: false,
            track: Track::new(30),
            ear: Ear::default(),
        };
        assert!(held.wants("http://a/") && !held.wants("http://b/"));
        held.is_over = true;
        assert!(!held.wants("http://a/"));
    }

    #[test]
    fn pages_need_a_place_where_they_are_offered() {
        let setup = vs_desk::strih("test", "0.0.0");
        let sources = Switcher::new(setup).unwrap().state().sources;
        let library = crate::library(NdiLibrary::Sdk, "/nowhere/mark".into());
        let ids = |feeds: Feeds| -> Vec<&str> {
            let with = sources.iter().filter(|it| feeds(it).is_some());
            with.map(|it| it.id.as_str()).collect()
        };
        let pages = [
            "bible",
            "camera-info",
            "ableset",
            "presenter",
            "moderatori-page",
        ];
        let all = [&pages[..], &["moderatori-ndi", "sp-program"]].concat();
        assert_eq!(ids(feeds(Some("/run/vstack/share".into()), library)), all);
        assert_eq!(ids(feeds(None, library)), ["moderatori-ndi", "sp-program"]);
    }
}
