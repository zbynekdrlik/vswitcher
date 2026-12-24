//! The outputs over NDI. Each has a thread of its own: it takes its picture from the engine, already packed as
//! NDI wants it, and sends it. The program has its sound with it.

mod library;
mod output;
mod voice;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::num::NonZeroU32;
use std::sync::mpsc::{Sender as Wishes, channel};
use std::sync::{Arc, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::warn;
use vs_api::{NdiTold, Signal, SourceId, State};
use vs_grid::Grid;

use crate::held;
use crate::tape::Tape;
pub use library::Ndi;
use output::{Output, Wanted, Wish};

/// Gives the pictures that go out.
pub trait Feeds: Send + Sync {
    /// The pictures of a source or a view from now on, by the names that an output can have.
    fn feed(&self, show: &SourceId) -> anyhow::Result<Box<dyn Feed>>;
}

pub trait Feed: Send {
    /// Waits for the picture after the last one. After an error it is of no use any more.
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<Packed<'_>>>;
}

/// A picture with U, Y, V and Y again for two pixels side by side and no gaps between the rows.
#[derive(Clone, Copy, Debug)]
pub struct Packed<'a> {
    pub width: u32,
    pub height: u32,
    /// Its time in ns since 1970.
    pub grid_ns: i64,
    pub pixels: &'a [u8],
}

/// NDI, as far as the outputs need it.
pub trait Network: Send + Sync {
    /// Begins a source with this name in the network. It ends when it is dropped.
    fn sender(&self, name: &str, rate: NonZeroU32) -> anyhow::Result<Box<dyn Sender>>;
}

pub trait Sender: Send {
    /// Leaves and comes back when the network is another one than before. After an error it is out of it until this is
    /// asked again.
    fn follow_network(&mut self) -> anyhow::Result<()>;
    /// How many take it now.
    fn receivers(&self) -> u32;
    /// Where it is. `None` when that is not known.
    fn port(&self) -> Option<u16>;
    fn picture(&mut self, picture: &Packed) -> anyhow::Result<()>;
    /// What sends the sound. It goes before the sender does.
    fn voice(&self) -> Box<dyn SoundSender>;
}

pub trait SoundSender: Send {
    /// Sound at [`SAMPLES`](crate::SAMPLES) a second: first all of the left side, then as much of the right one.
    fn sound(&mut self, grid_ns: i64, planes: &[f32]) -> anyhow::Result<()>;
}

/// The outputs that every strih has, by their ids, in the order in which they come into the network. Any others come
/// after these. Receivers go back to the port that they remember, and NDI cannot be asked for one: it gives out the lowest
/// that was given back, or else the next one. So one after another comes, and also leaves and comes back.
const ORDER: [&str; 5] = ["program", "crew", "multiview", "grading", "preview"];
/// The port of the first one.
const FIRST_PORT: u16 = 5961;

/// Where the receivers know an output.
fn known_port(id: &str) -> Option<u16> {
    let mut known = (FIRST_PORT..).zip(ORDER);
    known.find_map(|(port, known)| (known == id).then_some(port))
}

/// What every output needs.
#[derive(Clone)]
pub(crate) struct Studio {
    pub feeds: Arc<dyn Feeds>,
    pub network: Arc<dyn Network>,
    pub tape: Arc<Tape>,
    pub rate: NonZeroU32,
    /// The names that are in the network now. Two of the same name would get other ones there.
    pub names: Arc<Mutex<BTreeSet<String>>>,
    /// Those who come into the network or look at it again. Only the first one does it.
    queue: Arc<Mutex<VecDeque<Weak<()>>>>,
}

/// A place in the queue. Whoever lets go of it waits no more.
struct Place {
    ticket: Arc<()>,
    has_failed: bool,
}

impl Place {
    /// After a failure. One who fails keeps it once, because the next one would get its port.
    fn once_more(self) -> Option<Self> {
        let has_failed = true;
        (!self.has_failed).then_some(Self { has_failed, ..self })
    }
}

impl Studio {
    pub fn new(
        feeds: Arc<dyn Feeds>,
        network: Arc<dyn Network>,
        tape: Arc<Tape>,
        rate: NonZeroU32,
    ) -> Self {
        Self {
            feeds,
            network,
            tape,
            rate,
            names: Arc::default(),
            queue: Arc::default(),
        }
    }

    fn join_queue(&self) -> Place {
        let ticket = Arc::default();
        held(&self.queue).push_back(Arc::downgrade(&ticket));
        Place {
            ticket,
            has_failed: false,
        }
    }

    fn is_first(&self, place: &Place) -> bool {
        let mut queue = held(&self.queue);
        queue.retain(|other| other.strong_count() > 0);
        (queue.front()).is_some_and(|first| first.as_ptr() == Arc::as_ptr(&place.ticket))
    }

    pub fn grid(&self) -> Grid {
        Grid::new(self.rate)
    }
}

/// All outputs that vswitcher has, by their ids.
pub(crate) struct Outputs {
    studio: Studio,
    running: BTreeMap<String, Running>,
    /// Those that vswitcher does not have any more.
    ending: Vec<JoinHandle<()>>,
}

struct Running {
    wanted: Wanted,
    /// The output ends when this is gone.
    wishes: Wishes<Wish>,
    told: Arc<Mutex<NdiTold>>,
    thread: JoinHandle<()>,
}

impl Outputs {
    pub fn new(studio: Studio) -> Self {
        Self {
            studio,
            running: BTreeMap::new(),
            ending: Vec::new(),
        }
    }

    /// Takes over what vswitcher wants.
    pub fn follow(&mut self, state: &State) {
        self.ending.retain(|thread| !thread.is_finished());
        // One that broke begins anew. The panic is in the log.
        let gone = |id: &String, running: &mut Running| {
            !state.ndi.contains_key(id) || running.thread.is_finished()
        };
        let gone = self.running.extract_if(.., gone);
        self.ending.extend(gone.map(|(_, running)| running.thread));
        let mut outputs: Vec<_> = state.ndi.iter().collect();
        outputs.sort_by_key(|(id, _)| known_port(id).unwrap_or(u16::MAX));
        for (id, output) in outputs {
            let mut sources = state.sources.iter();
            let source = sources.find(|source| source.id == output.show);
            let wanted = Wanted {
                name: output.name.clone(),
                show: output.show.clone(),
                on: output.on,
                port: known_port(id),
                may_be_dark: source.is_some_and(|source| source.signal == Signal::Off),
                delay_ms: state.sound.delay_ms,
            };
            match self.running.get_mut(id) {
                Some(running) => running.wish(&self.studio, wanted),
                None => match Running::start(&self.studio, wanted) {
                    Ok(running) => drop(self.running.insert(id.clone(), running)),
                    Err(why) => warn!("the NDI output {id} does not start: {why}"),
                },
            }
        }
    }

    /// How it goes with those that are on.
    pub fn report(&self) -> BTreeMap<String, NdiTold> {
        let on = self.running.iter().filter(|(_, running)| running.wanted.on);
        on.map(|(id, running)| (id.clone(), running.told()))
            .collect()
    }

    /// Begins to end all of them.
    pub fn stop(&mut self) {
        let running = std::mem::take(&mut self.running).into_values();
        self.ending.extend(running.map(|running| running.thread));
    }

    /// Waits until all of them are gone from the network, at most `until` then.
    pub fn end(mut self, until: Instant) {
        self.stop();
        while !self.ending.iter().all(JoinHandle::is_finished) {
            if Instant::now() >= until {
                warn!("an NDI output does not come to its end");
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Running {
    fn start(studio: &Studio, wanted: Wanted) -> std::io::Result<Self> {
        let (wishes, waiting) = channel();
        // Nothing is known of it before its first turn, and that comes at once.
        let told = Arc::new(Mutex::new(NdiTold {
            signal: Signal::Ok,
            receivers: 0,
        }));
        let place = wanted.on.then(|| studio.join_queue());
        let output = Output::new(studio.clone(), wanted.clone(), Arc::clone(&told), place);
        let thread = thread::Builder::new()
            .name("ndi-output".into())
            .spawn(move || output.run(&waiting))?;
        Ok(Self {
            wanted,
            wishes,
            told,
            thread,
        })
    }

    fn wish(&mut self, studio: &Studio, wanted: Wanted) {
        if self.wanted != wanted {
            // With another name it leaves and comes back.
            let is_new = wanted.on && (!self.wanted.on || wanted.name != self.wanted.name);
            let place = is_new.then(|| studio.join_queue());
            self.wanted = wanted.clone();
            // It is gone only after a panic, and then a new one takes its place.
            let _ = self.wishes.send(Wish { wanted, place });
        }
    }

    fn told(&self) -> NdiTold {
        match self.thread.is_finished() {
            true => NdiTold {
                signal: Signal::Lost,
                receivers: 0,
            },
            false => *held(&self.told),
        }
    }
}
