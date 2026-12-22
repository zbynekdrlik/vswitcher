use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use camera_box_jxs::jxs_recv::{JxsReceiver, ReceiverConfig};
use svt_jpegxs_sys::YuvPlanes;
use tracing::{info, warn};
use vs_api::Signal;

use crate::grid::{Grid, Slot};
use crate::report::Times;
use crate::ticks::Ticks;
use crate::track::{Counts, Track};

/// How long the receiver waits for a picture before it looks whether it should stop.
const PATIENCE: Duration = Duration::from_millis(100);

/// Why a decoded picture was not kept.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("no free place for a picture")]
    Full,
    #[error("a picture of {width}x{height} does not fit the mix")]
    Unfit { width: u32, height: u32 },
}

/// One camera: a thread that receives and decodes its JPEG XS and puts the pictures on the grid.
#[derive(Debug)]
pub struct Camera<P> {
    held: Arc<Mutex<Held<P>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// What the thread of the camera and the program share.
#[derive(Debug)]
struct Held<P> {
    track: Track<P>,
    ages: Times,
}

impl<P: Clone + Send + 'static> Camera<P> {
    /// Starts to receive. `keep` copies a decoded picture to where the mixing reads it. It runs on
    /// the camera's own thread, so that a slow copy holds up no other camera.
    pub fn start(
        name: &str,
        config: ReceiverConfig,
        grid: Grid,
        keep: impl FnMut(&YuvPlanes) -> Result<P, Refused> + Send + 'static,
    ) -> io::Result<Self> {
        let receiver = JxsReceiver::bind(config)
            .map_err(|e| io::Error::new(e.kind(), format!("{name} at {}: {e}", config.listen)))?;
        info!("{name}: {}", receiver.listen_line()?);
        let held = Arc::new(Mutex::new(Held {
            track: Track::new(grid.rate()),
            ages: Times::default(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let reception = Reception {
            name: name.to_owned(),
            grid,
            held: Arc::clone(&held),
            stop: Arc::clone(&stop),
            keep,
            refused: None,
        };
        let thread = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || reception.run(receiver))?;
        Ok(Self {
            held,
            stop,
            thread: Some(thread),
        })
    }

    /// The picture for a slot, see [`Track::take`].
    pub fn take(&self, wanted: Slot) -> Option<P> {
        lock(&self.held).track.take(wanted).cloned()
    }

    pub fn signal(&self) -> Signal {
        lock(&self.held).track.signal()
    }

    pub fn counts(&self) -> Counts {
        lock(&self.held).track.counts()
    }

    /// How old the pictures were when they were ready, since the last question: from the start of the slot
    /// in which they were captured.
    pub fn take_ages(&self) -> Times {
        std::mem::take(&mut lock(&self.held).ages)
    }
}

impl<P> Drop for Camera<P> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // A panic of the thread is already in the log, and here nothing is left to save.
            let _ = thread.join();
        }
    }
}

/// A track stays whole even when a thread panics while it holds it: at worst one picture is gone.
fn lock<P>(held: &Mutex<Held<P>>) -> MutexGuard<'_, Held<P>> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Reception<P, K> {
    name: String,
    grid: Grid,
    held: Arc<Mutex<Held<P>>>,
    stop: Arc<AtomicBool>,
    keep: K,
    /// Why the last picture was refused, so that the log tells it once.
    refused: Option<Refused>,
}

impl<P, K: FnMut(&YuvPlanes) -> Result<P, Refused>> Reception<P, K> {
    fn run(mut self, mut receiver: JxsReceiver) {
        while !self.stop.load(Ordering::Relaxed) {
            match receiver.poll(PATIENCE) {
                Ok(Some(frame)) => self.put(frame.timecode_100ns, &frame.planes),
                Ok(None) => {}
                Err(e) => {
                    warn!("{}: cannot receive: {e}", self.name);
                    thread::sleep(PATIENCE);
                }
            }
            if let Some(line) = receiver.take_window_line() {
                info!("{}: {line}", self.name);
                if let Some(e) = receiver.take_last_error() {
                    warn!("{}: {e}", self.name);
                }
            }
        }
    }

    fn put(&mut self, stamp: u64, planes: &YuvPlanes) {
        let refused = match (self.keep)(planes) {
            Ok(picture) => {
                let slot = self.grid.slot_of_stamp(stamp);
                let now = Ticks::now();
                let age = now.saturating_sub(stamp) * 100;
                let mut held = lock(&self.held);
                held.ages.push(Duration::from_nanos(age));
                held.track.put(slot, self.grid.slot_at(now), picture);
                None
            }
            Err(e) => Some(e),
        };
        if self.refused != refused {
            match &refused {
                Some(e) => warn!("{}: {e}", self.name),
                None => info!("{}: its pictures are taken again", self.name),
            }
            self.refused = refused;
        }
    }
}
