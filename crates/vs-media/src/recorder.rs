//! What is recorded and what should be.

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::warn;
use vs_api::{Disk, Report, Signal, SourceId, State, Trouble, TroubleReason};

use crate::h265::Colour;
use crate::recording::{Failure, Order, Place, Quality, Recording};

/// The id that means the program picture itself.
const PROGRAM: &str = "program";
/// A disk with less room gets nothing more. The rest is for the box itself.
const FULL: u64 = 2_000_000_000;
/// After it was full there has to be this much before a recording begins.
const ROOM: u64 = 3_000_000_000;
/// The time after a failure before it is tried again.
const REST: Duration = Duration::from_secs(2);
/// The sound without compression, a little rounded up.
const SOUND_MBPS: u32 = 3;

pub(crate) struct Recorder {
    place: Place,
    rate: NonZeroU32,
    news: Arc<dyn Fn() + Send + Sync>,
    /// What vswitcher asked for last.
    wanted: BTreeMap<SourceId, Order>,
    running: BTreeMap<SourceId, Recording>,
    /// Those that were stopped and still write their last pictures.
    ending: Vec<Recording>,
    /// Those that failed and did not write anything since.
    failed: BTreeMap<SourceId, Failed>,
    /// The bytes that are left. `None` when the folder is not there.
    free: Option<u64>,
    is_full: bool,
    /// What is wrong with the folder, as it was said last.
    trouble: String,
    /// The rate that a recording of the program would have.
    program_mbps: u32,
}

struct Failed {
    at: Instant,
    reason: TroubleReason,
    /// As it was said.
    why: String,
}

impl Recorder {
    /// `news` is called from other threads when a recording has something new to say.
    pub fn new(place: Place, rate: NonZeroU32, news: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            place,
            rate,
            news: Arc::new(news),
            wanted: BTreeMap::new(),
            running: BTreeMap::new(),
            ending: Vec::new(),
            failed: BTreeMap::new(),
            free: None,
            is_full: false,
            trouble: String::new(),
            program_mbps: 0,
        }
    }

    /// Takes over what vswitcher wants.
    ///
    /// A vswitcher that has just started knows nothing of the recordings that run. It learns of them from the
    /// first report, and from then on the state has the disk in it. Until then nothing is stopped.
    pub fn follow(&mut self, state: &State) {
        let orders = self.orders(state);
        if state.recorder.disk.is_some() {
            self.wanted.retain(|source, _| orders.contains_key(source));
        }
        for (source, order) in orders {
            // One that runs keeps the rate it began with.
            self.wanted.entry(source).or_insert(order);
        }
        self.program_mbps = state.recorder.program_mbps;
        self.tend();
    }

    fn orders(&self, state: &State) -> BTreeMap<SourceId, Order> {
        let order = |source: SourceId, colour, mbps| {
            let order = Order {
                source: source.clone(),
                quality: Quality {
                    colour,
                    mbps,
                    rate: self.rate,
                },
                sound_delay_ms: state.sound.delay_ms,
            };
            (source, order)
        };
        let rates = &state.recorder;
        let program = state.recording.active;
        let program = program.then(|| order(PROGRAM.into(), Colour::Quarter, rates.program_mbps));
        let cameras = state.camera_recordings.iter();
        let cameras = cameras.filter(|(_, recording)| recording.active);
        let cameras = cameras.map(|(id, _)| order(id.clone(), Colour::Full, rates.camera_mbps));
        cameras.chain(program).collect()
    }

    /// Begins and ends recordings as it is needed now. To be called every second.
    pub fn tend(&mut self) {
        self.look_at_the_disk();
        self.ending.retain(|recording| !recording.has_ended());
        let ended = self
            .running
            .extract_if(.., |_, recording| recording.has_ended());
        for (source, recording) in ended {
            let Some(Failure { reason, why }) = recording.failure() else {
                continue;
            };
            let why = format!("{why:#}");
            let before = self.failed.get(&source);
            if before.is_none_or(|before| before.why != why) {
                warn!("the recording of {source} failed: {why}");
            }
            let at = Instant::now();
            self.failed.insert(source, Failed { at, reason, why });
        }
        let (wanted, is_full) = (&self.wanted, self.is_full);
        let is_wanted = |source: &SourceId| wanted.contains_key(source) && !is_full;
        for (_, recording) in self.running.extract_if(.., |source, _| !is_wanted(source)) {
            recording.stop();
            self.ending.push(recording);
        }
        let running = &self.running;
        let writes =
            |source: &SourceId| (running.get(source)).is_some_and(|r| r.told().file.is_some());
        self.failed
            .retain(|source, _| is_wanted(source) && !writes(source));
        if is_full || self.free.is_none() {
            return;
        }
        for (source, order) in &self.wanted {
            let failed = self.failed.get(source);
            let rests = failed.is_some_and(|failed| failed.at.elapsed() < REST);
            if rests || self.running.contains_key(source) {
                continue;
            }
            let news = Arc::clone(&self.news);
            match Recording::start(order.clone(), self.place.clone(), move || news()) {
                Ok(recording) => {
                    self.running.insert(source.clone(), recording);
                }
                Err(why) => warn!("the recording of {source} does not start: {why}"),
            }
        }
    }

    fn look_at_the_disk(&mut self) {
        let free = self.place.folder.free();
        let trouble = free.as_ref().err().map(ToString::to_string);
        let trouble = trouble.unwrap_or_default();
        if trouble != self.trouble {
            warn!("the folder of the recordings: {trouble}");
            self.trouble = trouble;
        }
        self.free = free.ok();
        let Some(free) = self.free else { return };
        let is_full = free < if self.is_full { ROOM } else { FULL };
        if is_full != self.is_full {
            warn!("the disk is full: {is_full}, it has {free} bytes left");
            self.is_full = is_full;
        }
    }

    pub fn report(&self, sound: Signal) -> Report {
        let told: BTreeMap<_, _> = self.running.iter().map(|(s, r)| (s, r.told())).collect();
        let trouble = |source| {
            let now = told.get(source).and_then(|told| told.trouble);
            // A new attempt has proved nothing yet.
            let before = self.failed.get(source).map(|failed| failed.reason);
            match self.free {
                None => Some(TroubleReason::CannotWrite),
                Some(_) if self.is_full => Some(TroubleReason::DiskFull),
                Some(_) => now.or(before),
            }
        };
        let troubles = self.wanted.keys().filter_map(|source| {
            Some(Trouble {
                source: source.clone(),
                reason: trouble(source)?,
            })
        });
        let files = told.values().filter_map(|told| told.file.clone());
        Report {
            troubles: troubles.collect(),
            recordings: files.collect(),
            disk: Disk::of(self.free.unwrap_or(0), self.mbps()),
            sound,
        }
    }

    /// The rate of all that is to be recorded, or of the program alone when nothing is.
    fn mbps(&self) -> u32 {
        let orders = self.wanted.values();
        match orders.map(|order| order.quality.mbps + SOUND_MBPS).sum() {
            0 => self.program_mbps + SOUND_MBPS,
            mbps => mbps,
        }
    }

    /// Ends everything and waits for the files, at most for `within`.
    pub fn end(mut self, within: Duration) {
        self.wanted.clear();
        self.tend();
        let until = Instant::now() + within;
        while !self.ending.iter().all(Recording::has_ended) {
            if Instant::now() >= until {
                warn!("a recording does not come to its end");
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
