//! Records the program and single cameras: takes their pictures from the engine over the graphics card, encodes
//! them there and writes them to files with the sound of the program. Also sends pictures over NDI, the program
//! with its sound. What it is to do, it learns from API v1 of vswitcher, and there it says how it goes.
//!
//! `unsafe` is allowed only in `card`, which talks to Vulkan, and in `alone`, which asks the kernel about a file.
#![deny(clippy::undocumented_unsafe_blocks)]

#[allow(unsafe_code)]
mod alone;
#[allow(unsafe_code)]
mod card;
mod cuts;
mod disk;
#[cfg(test)]
#[path = "../tests/all/files.rs"]
mod files;
mod film;
mod h265;
mod lists;
mod memory;
mod meter;
mod ndi;
mod old;
mod recorder;
mod recording;
#[cfg(test)]
mod rehearsal;
mod slots;
mod sound;
mod tape;
mod time_code;
mod timeline;
mod track;

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use sd_notify::NotifyState;
use tracing::info;
use vs_api::{Command, Report, Signal, SoundCounts};
use vs_client::{News, Remote};

pub use card::{CardFeeds, GraphicsCard};
pub use h265::Colour;
pub use ndi::{Feed, Feeds, Ndi, Network, Packed, Sender as NdiSender, SoundSender};
pub use recording::{Card, Encoding, Next, Packet, Packets, Quality, Reel, Refused};
pub use sound::{Dante, Setup as SoundSetup};
pub use tape::{Frame, SAMPLES, Tape, place};

use disk::{Folder, Store};
use lists::Lists;
use memory::Memory;
use meter::Watching;
use ndi::{Outputs, Studio};
use old::Cleaner;
use recorder::Recorder;
use recording::Place;

/// How often vswitcher is told what is recorded.
const EVERY: Duration = Duration::from_secs(1);
/// How long the last pictures may take to get to the disk.
const LAST: Duration = Duration::from_secs(8);

pub struct Setup {
    /// The address of vswitcher, a host with a port.
    pub vswitcher: String,
    /// Where the files go.
    pub folder: PathBuf,
    /// The file that says after a start of the whole strih what was recorded before it. Without it nothing goes on.
    pub memory: Option<PathBuf>,
    /// The cameras end while there is still room for so many hours of the program.
    pub program_hours: u32,
    /// When fewer GB (10^9 bytes) are free, the oldest recordings are deleted. With 0 nothing ever is.
    pub keep_free_gb: u32,
    /// Pictures a second, as the engine makes them.
    pub rate: NonZeroU32,
}

/// Whom the sound of the program comes from.
pub trait Ears: Send {
    /// Whether it comes.
    fn signal(&mut self) -> Signal;

    /// What came and what did not, since the start. Nothing when there is no sound to take.
    fn counts(&mut self) -> Option<SoundCounts>;
}

impl<T: Ears + ?Sized> Ears for Box<T> {
    fn signal(&mut self) -> Signal {
        (**self).signal()
    }

    fn counts(&mut self) -> Option<SoundCounts> {
        (**self).counts()
    }
}

/// What the outputs over NDI are made of.
#[derive(Clone)]
pub struct Air {
    pub feeds: Arc<dyn Feeds>,
    pub network: Arc<dyn Network>,
}

/// No sound at all.
pub struct Deaf;

impl Ears for Deaf {
    fn signal(&mut self) -> Signal {
        Signal::Off
    }

    fn counts(&mut self) -> Option<SoundCounts> {
        None
    }
}

enum Wake {
    News(News),
    /// A recording has something new to say.
    Changed,
    Stop,
}

/// The program at work, on threads of its own.
pub struct Media {
    wakes: Sender<Wake>,
    thread: JoinHandle<()>,
    _meter: Watching,
}

impl Media {
    /// The `ears` put what they hear on the `tape`.
    pub fn start(
        setup: Setup,
        card: Arc<dyn Card>,
        air: Air,
        tape: Arc<Tape>,
        ears: impl Ears + 'static,
    ) -> std::io::Result<Self> {
        let (wakes, waiting) = channel();
        let news = wakes.clone();
        let news = move |news_of| news.send(Wake::News(news_of)).is_ok();
        let remote = Remote::start("vswitcher-media", setup.vswitcher, news)?;
        let meter = Watching::start(Arc::clone(&tape), {
            let remote = remote.clone();
            move |level| remote.send_level(level)
        })?;
        let Air { feeds, network } = air;
        let outputs = Outputs::new(Studio::new(feeds, network, Arc::clone(&tape), setup.rate));
        let folder: Arc<dyn Store> = Arc::new(Folder::new(&setup.folder));
        let lists = Lists::start(Arc::clone(&folder), setup.rate)?;
        let place = Place { card, folder, tape };
        let changed = wakes.clone();
        // Nobody listens any more only when the program ends.
        let changed = move || drop(changed.send(Wake::Changed));
        let mut recorder = Recorder::new(place, setup.rate, changed);
        recorder.list_cuts(lists);
        recorder.leave_for_the_program(setup.program_hours);
        if setup.keep_free_gb > 0 {
            let least = u64::from(setup.keep_free_gb) * 1_000_000_000;
            recorder.make_room(Cleaner::start(Folder::new(&setup.folder), least)?);
        }
        if let Some(path) = setup.memory {
            let (memory, before) = Memory::open(path)?;
            recorder.remember(memory, before);
        }
        let thread = thread::Builder::new()
            .name("recorder".into())
            .spawn(move || run(recorder, outputs, &remote, ears, &waiting))?;
        Ok(Self {
            wakes,
            thread,
            _meter: meter,
        })
    }

    /// Ends the recordings, so that their files are complete.
    pub fn stop(self) {
        // It is gone only after a panic, which is in the log.
        let _ = self.wakes.send(Wake::Stop);
        let _ = self.thread.join();
    }
}

fn run(
    mut recorder: Recorder,
    mut outputs: Outputs,
    remote: &Remote,
    mut ears: impl Ears,
    wakes: &Receiver<Wake>,
) {
    let _ = sd_notify::notify(&[NotifyState::Ready]);
    let mut due = Instant::now();
    loop {
        match wakes.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(Wake::News(News::State(state))) => {
                recorder.hear(&state);
                outputs.follow(&state);
                // One that has not heard of the recordings yet has to hear first what runs already. What somebody
                // asked for meanwhile begins after that: in the same report nobody could tell the two apart.
                if state.recorder.disk.is_some() {
                    recorder.follow(&state);
                    continue;
                }
            }
            // What is recorded and what goes out goes on without vswitcher.
            Ok(Wake::News(News::Away)) => {
                recorder.lose();
                continue;
            }
            Ok(Wake::News(_)) => continue,
            Ok(Wake::Changed) => {}
            Ok(Wake::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                recorder.tend();
                due = Instant::now() + EVERY;
                let _ = sd_notify::notify(&[NotifyState::Watchdog]);
            }
        }
        let report = Report {
            ndi: outputs.report(),
            sound_counts: ears.counts(),
            ..recorder.report(ears.signal())
        };
        remote.send(Command::Recorder(report));
    }
    info!("the recordings end");
    let until = Instant::now() + LAST;
    outputs.stop();
    recorder.end(until);
    outputs.end(until);
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Whoever holds one only puts whole values there, so a panic has broken nothing.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A trouble that is said once and not with every attempt.
#[derive(Default)]
struct Said(String);

impl Said {
    /// Whether it is another one than the last time. An empty one is said when the trouble is over.
    fn is_new(&mut self, trouble: &str) -> bool {
        let is_new = self.0 != trouble;
        self.0 = trouble.to_owned();
        is_new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_trouble_is_said_once() {
        let mut said = Said::default();
        let new = ["", "away", "away", "full", "away", "", ""].map(|it| said.is_new(it));
        assert_eq!(new, [false, true, false, true, true, true, false]);
    }

    /// Has heard three packets.
    struct Three;

    impl Ears for Three {
        fn signal(&mut self) -> Signal {
            Signal::Ok
        }

        fn counts(&mut self) -> Option<SoundCounts> {
            Some(SoundCounts {
                packets: 3,
                ..SoundCounts::default()
            })
        }
    }

    #[test]
    fn ears_in_a_box_say_what_they_heard() {
        let mut boxed: Box<dyn Ears> = Box::new(Three);
        let ears: &mut dyn Ears = &mut boxed;
        assert_eq!(ears.signal(), Signal::Ok);
        assert_eq!(ears.counts().map(|it| it.packets), Some(3));
    }

    #[test]
    fn who_takes_no_sound_counts_nothing() {
        assert_eq!(Deaf.signal(), Signal::Off);
        assert_eq!(Deaf.counts(), None);
    }
}
