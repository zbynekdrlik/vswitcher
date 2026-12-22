use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, ensure};
use camera_box_jxs::jxs_recv::ReceiverConfig;
use camera_box_jxs::jxs_send::LinkConfig;
use svt_jpegxs_sys::YuvPlanes;
use tokio::sync::mpsc;
use tracing::{info, warn};
use vs_api::{Signal, SourceId};
use vs_core::{Effect, OnAir};
use vs_desk::Desk;
use vs_gpu::{Choice, Error, Kept, Picture, Plan, Share, Size};
use vs_server::{Link, Request};

use crate::camera::{Camera, Refused};
use crate::grid::{Grid, Slot};
use crate::mixing::{Mixing, Shelf};
use crate::output::Output;
use crate::report::Report;
use crate::ticks::Ticks;

/// How many slots can be on the card at once. The engine waits for each before the next one, so the
/// second place is for a slot that the card did not finish in time.
const SLOTS: usize = 2;

/// The time between two attempts to open the card.
const OPEN_AGAIN: Duration = Duration::from_secs(5);

pub struct Config {
    pub setup: vs_core::Setup,
    /// The receivers of the cameras among the sources.
    pub cameras: Vec<(SourceId, ReceiverConfig)>,
    pub size: Size,
    pub card: Choice,
    /// How long a slot waits for the card before the processor makes it.
    pub patience: Duration,
    /// The program of a slot shows what the cameras captured so many slots before.
    pub delay: u64,
    pub program: LinkConfig,
    /// The file for settings and layouts.
    pub store: Option<PathBuf>,
}

/// The running engine. It stops when it is dropped.
pub struct Engine {
    /// For the server.
    pub link: Link,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(config: Config) -> anyhow::Result<Self> {
        let rate = config.setup.rate.try_into().context("the rate is zero")?;
        let grid = Grid::new(rate);
        let mixing = Mixing::start(
            vs_gpu::Setup {
                choice: config.card,
                size: config.size,
                pictures: places(config.cameras.len(), config.delay),
                slots: SLOTS,
            },
            config.patience,
            OPEN_AGAIN,
        )?;
        let mut desk = Desk::open(config.setup, config.store)?;
        desk.set_card_failed(!mixing.has_card());
        let cameras = config
            .cameras
            .into_iter()
            .map(|(id, receiver)| Input::start(id, receiver, grid, mixing.shelf()))
            .collect::<anyhow::Result<Vec<_>>>()?;
        for camera in &cameras {
            let known = desk.switcher().state().sources;
            let known = known.iter().any(|source| source.id == camera.id);
            ensure!(known, "camera {} is not among the sources", camera.id);
        }
        let (link, requests) = Link::new();
        let stop = Arc::new(AtomicBool::new(false));
        let program = Program {
            desk,
            requests,
            cameras,
            delay: config.delay,
            size: config.size,
            black: black(config.size),
            mixing,
            output: Output::start(config.program, grid, config.size)?,
            frame: 0,
            report: Report::new(Instant::now()),
        };
        let thread = thread::Builder::new().name("program".into()).spawn({
            let stop = Arc::clone(&stop);
            move || program.run(Ticks::new(grid), &stop)
        })?;
        Ok(Self {
            link,
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            // A panic of the thread is already in the log.
            let _ = thread.join();
        }
    }
}

/// How many pictures have a place at once. Of every camera there are those that wait for their slot
/// (one may come a slot early), the one on air and the one just being written; then the two pictures
/// of each slot on the card, and black.
fn places(cameras: usize, delay: u64) -> usize {
    cameras * (delay as usize + 4) + 2 * SLOTS + 1
}

/// Black in the limited range that the cameras use.
fn black(size: Size) -> Vec<u8> {
    let mut bytes = vec![128; size.bytes()];
    bytes[..size.bytes() / 2].fill(16);
    bytes
}

/// A camera as the program uses it.
struct Input {
    id: SourceId,
    camera: Camera<Kept>,
    signal: Signal,
    /// The picture of the slot that is made now.
    shown: Option<Kept>,
}

impl Input {
    fn start(
        id: SourceId,
        receiver: ReceiverConfig,
        grid: Grid,
        shelf: Shelf,
    ) -> anyhow::Result<Self> {
        let keep = move |planes: &YuvPlanes| {
            let picture = Picture {
                y: planes.y(),
                u: planes.u(),
                v: planes.v(),
            };
            shelf.keep(&picture).map_err(|e| match e {
                Error::Full => Refused::Full,
                _ => Refused::Unfit {
                    width: planes.width(),
                    height: planes.height(),
                },
            })
        };
        Ok(Self {
            camera: Camera::start(id.as_str(), receiver, grid, keep)?,
            id,
            signal: Signal::Off,
            shown: None,
        })
    }
}

/// The thread that makes the program, one slot after another.
struct Program {
    desk: Desk,
    requests: mpsc::Receiver<Request>,
    cameras: Vec<Input>,
    delay: u64,
    size: Size,
    black: Vec<u8>,
    mixing: Mixing,
    output: Output,
    /// Counts the slots from the start. Unlike them it never goes back, also when the clock does.
    frame: u64,
    report: Report,
}

impl Program {
    fn run(mut self, mut ticks: Ticks, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            let tick = ticks.wait();
            let started = Instant::now();
            self.frame += 1 + tick.missed;
            while let Ok(request) = self.requests.try_recv() {
                self.desk.serve(request, self.frame, act);
            }
            self.desk.step(self.frame);
            self.take_pictures(tick.slot.back(self.delay));
            if let Err(e) = self.make(tick.slot) {
                warn!("there is no program for a slot: {e}");
            }
            self.report.slot(tick.missed, started.elapsed());
            if let Some(report) = self.report.due(Instant::now()) {
                self.log(&report);
            }
        }
    }

    fn log(&self, report: &Report) {
        let sent = self.output.sent();
        let by_processor = self.mixing.by_processor();
        info!("{report}; since the start {sent:?}, {by_processor} made by the processor");
        for input in &self.cameras {
            let counts = input.camera.counts();
            let ages = input.camera.take_ages();
            info!(
                "{}: {:?}, ready after {ages} ms; since the start {counts:?}",
                input.id, input.signal
            );
        }
    }

    fn take_pictures(&mut self, wanted: Slot) {
        for input in &mut self.cameras {
            input.shown = input.camera.take(wanted);
            let signal = input.camera.signal();
            if signal != input.signal {
                info!("{}: {:?}, was {:?}", input.id, signal, input.signal);
                input.signal = signal;
                if let Err(e) = self.desk.set_signal(&input.id, signal) {
                    warn!("{e}");
                }
            }
        }
    }

    fn make(&mut self, slot: Slot) -> Result<(), Error> {
        let OnAir { program, fade } = self.desk.switcher().on_air();
        let to = self.picture(program.as_ref())?;
        let plan = match fade {
            None => Plan::cut(to),
            Some(fade) => {
                let from = self.picture(fade.from.as_ref())?;
                Plan::fade(from, to, Share::of(fade.passed, fade.frames))
            }
        };
        let output = &mut self.output;
        let had_card = self.mixing.has_card();
        self.mixing
            .make(self.frame, plan, |picture| output.send(slot, picture))?;
        if self.mixing.has_card() != had_card {
            self.desk.set_card_failed(had_card);
        }
        Ok(())
    }

    /// The picture of a camera, or black when there is none.
    fn picture(&self, camera: Option<&SourceId>) -> Result<Kept, Error> {
        let shown = self
            .cameras
            .iter()
            .find(|input| Some(&input.id) == camera)
            .and_then(|input| input.shown.clone());
        match shown {
            Some(shown) => Ok(shown),
            None => {
                let black = self.size.split(&self.black)?;
                self.mixing.shelf().keep(&black)
            }
        }
    }
}

/// The recorder and the pages come later (#6 and #5).
fn act(effect: Effect) -> Option<(SourceId, Signal)> {
    warn!("nobody does this yet: {effect:?}");
    None
}
