//! The outputs over NDI. Each has a thread of its own: it takes its picture from the engine, already packed as
//! NDI wants it, and sends it. The program has its sound with it.

mod library;
mod output;
mod ports;
mod voice;

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::sync::mpsc::{Sender as Wishes, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rig_core::slots::Grid;
use tracing::{info, warn};
use vs_api::{NdiTold, Signal, SourceId, State};

use crate::tape::Tape;
use crate::{Said, held};
pub use library::Ndi;
use output::{Output, Wanted};
use ports::{Berth, Ports};

/// An output is lost when it does not come back to say how it goes for so long.
const STILL: Duration = Duration::from_secs(5);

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
    /// Leaves and comes back when the network is another one than before. After an error it is out of it and of no use any
    /// more.
    fn follow_network(&mut self) -> anyhow::Result<()>;
    /// How many take it now.
    fn receivers(&self) -> u32;
    /// Where it is. `None` when that is not known.
    fn port(&self) -> Option<u16>;
    fn picture(&mut self, picture: &Packed) -> anyhow::Result<()>;
    /// What sends the sound. It goes before the sender does.
    fn voice(&mut self) -> Box<dyn SoundSender>;
}

pub trait SoundSender: Send {
    /// Sound at [`SAMPLES`](crate::SAMPLES) a second: first all of the left side, then as much of the right one.
    fn sound(&mut self, grid_ns: i64, planes: &[f32]) -> anyhow::Result<()>;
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
    ports: Arc<Ports>,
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
            ports: Arc::default(),
        }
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
    wishes: Wishes<Wanted>,
    berth: Arc<Berth>,
    told: Arc<Mutex<Told>>,
    /// Whether it stands still.
    trouble: Said,
    thread: JoinHandle<()>,
}

/// How an output says that it goes.
struct Told {
    now: NdiTold,
    /// When it was not in anything that may not come back.
    lived: Instant,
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
        // The others wait for one that broke until the new one has its place.
        let gone: Vec<_> = self.running.extract_if(.., gone).collect();
        let mut outputs: Vec<_> = state.ndi.iter().collect();
        // Whoever comes has to know of those below it.
        outputs.sort_by_key(|(id, _)| ports::rank(id));
        for (id, output) in outputs {
            let mut sources = state.sources.iter();
            let source = sources.find(|source| source.id == output.show);
            let wanted = Wanted {
                name: output.name.clone(),
                show: output.show.clone(),
                on: output.on,
                may_be_dark: source.is_some_and(|source| source.signal == Signal::Off),
                delay_ms: state.sound.delay_ms,
            };
            match self.running.get_mut(id) {
                Some(running) => running.wish(wanted),
                None => match Running::start(&self.studio, id, wanted) {
                    Ok(running) => drop(self.running.insert(id.clone(), running)),
                    Err(why) => warn!("the NDI output {id} does not start: {why}"),
                },
            }
        }
        self.ending.extend(gone.into_iter().map(|(_, running)| {
            running.berth.want(false);
            running.thread
        }));
    }

    /// How it goes with those that are on.
    pub fn report(&mut self) -> BTreeMap<String, NdiTold> {
        let on = (self.running.iter_mut()).filter(|(_, running)| running.wanted.on);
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
    fn start(studio: &Studio, id: &str, wanted: Wanted) -> std::io::Result<Self> {
        let (wishes, waiting) = channel();
        // Nothing is known of it before its first turn, and that comes at once.
        let told = Arc::new(Mutex::new(Told {
            now: NdiTold {
                signal: Signal::Ok,
                receivers: 0,
            },
            lived: Instant::now(),
        }));
        let berth = Arc::new(Berth::new(&studio.ports, id));
        berth.want(wanted.on);
        let output = Output::new(
            studio.clone(),
            wanted.clone(),
            Arc::clone(&told),
            Arc::clone(&berth),
        );
        let thread = thread::Builder::new()
            .name("ndi-output".into())
            .spawn(move || output.run(&waiting))?;
        Ok(Self {
            wanted,
            wishes,
            berth,
            told,
            trouble: Said::default(),
            thread,
        })
    }

    fn wish(&mut self, wanted: Wanted) {
        if self.wanted != wanted {
            if wanted.is_elsewhere(&self.wanted) {
                self.berth.want(wanted.on);
            }
            let mut told = held(&self.told);
            if told.now.signal == Signal::Off {
                // It had nothing to say until now.
                told.lived = Instant::now();
            }
            drop(told);
            self.wanted = wanted.clone();
            // It is gone only after a panic, and then a new one takes its place.
            let _ = self.wishes.send(wanted);
        }
    }

    fn told(&mut self) -> NdiTold {
        let Told { now, lived } = *held(&self.told);
        // One that broke is in the log already.
        let has_ended = self.thread.is_finished();
        let stands = !has_ended && lived.elapsed() >= STILL;
        let name = &self.wanted.name;
        if self.trouble.is_new(if stands { "still" } else { "" }) {
            match stands {
                true => warn!("{name} stands still: something in it does not come back"),
                false => info!("{name} goes on"),
            }
        }
        match stands || has_ended {
            true => NdiTold {
                signal: Signal::Lost,
                receivers: 0,
            },
            false => now,
        }
    }
}
