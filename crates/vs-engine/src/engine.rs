use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use camera_box_jxs::jxs_recv::ReceiverConfig;
use camera_box_jxs::jxs_send::LinkConfig;
use svt_jpegxs_sys::YuvPlanes;
use tracing::{info, warn};
use vs_api::{Signal, SourceId, SourceKind, State};
use vs_desk::Desk;
use vs_gpu::{Choice, Error, Kept, Picture, Size};
use vs_server::Link;

use crate::camera::{Camera, Refused};
use crate::gallery::{Gallery, Wall};
use crate::grid::{Grid, Slot};
use crate::guest::ndi::Ndi;
use crate::guest::page::Page;
use crate::guest::{Feed, Guest};
use crate::mixing::{Mixing, Shelf};
use crate::output::Output;
use crate::program::{Came, Program, Shown};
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
    /// How long after its start a slot of the cameras is mixed. Their pictures must be decoded by then.
    pub delay: Duration,
    pub program: LinkConfig,
    /// The file for settings and layouts.
    pub store: Option<PathBuf>,
    /// The directory in which other programs on this computer find the views. `None` offers them nothing.
    pub share: Option<PathBuf>,
    /// The time between two reports in the log.
    pub report: Duration,
}

/// The running engine. It stops when it is dropped.
pub struct Engine {
    /// For the server.
    pub link: Link,
    /// Where the views are taken.
    pub wall: Wall,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(config: Config) -> anyhow::Result<Self> {
        let rate = config.setup.rate.try_into().context("the rate is zero")?;
        let grid = Grid::new(rate);
        let slot = Duration::from_nanos(grid.slot_length() * 100);
        let delay = config.delay.as_nanos() / slot.as_nanos();
        let delay = u64::try_from(delay).context("the delay is too long")?;
        let guests = guests(&config.setup, config.share.as_deref())?;
        let mixing = Mixing::start(
            vs_gpu::Setup {
                choice: config.card,
                size: config.size,
                pictures: places(config.cameras.len(), delay),
                layers: rooms(guests.len(), delay),
                slots: SLOTS,
            },
            config.patience,
            OPEN_AGAIN,
        )?;
        let desk = Desk::open(config.setup, config.store)?;
        let sources = desk.switcher().state().sources;
        for (n, (id, _)) in config.cameras.iter().enumerate() {
            match sources.iter().find(|source| source.id == *id) {
                Some(source) if source.kind == SourceKind::Camera => {}
                _ => bail!("there is no camera {id} among the sources"),
            }
            let twice = config.cameras[..n].iter().any(|(other, _)| other == id);
            ensure!(!twice, "camera {id} is given twice");
        }
        let cameras = config
            .cameras
            .into_iter()
            .map(|(id, receiver)| Input::start(id, receiver, grid, mixing.shelf()))
            .collect::<anyhow::Result<Vec<_>>>()?;
        let guests = guests
            .into_iter()
            .map(|(id, feed)| Guest::start(id, grid, mixing.shelf(), feed))
            .collect::<Result<_, _>>()?;
        let output = Output::start(config.program, grid, config.size)?;
        let gallery = Gallery::start(mixing.shelf(), VIEWS_PATIENCE, config.share)?;
        let wall = gallery.wall().clone();
        let (link, requests) = Link::new();
        let stop = Arc::new(AtomicBool::new(false));
        let line = Line {
            grid,
            cameras,
            guests,
            known: None,
            delay,
            program: Program::new(desk, requests, mixing, config.size),
            output,
            gallery,
            report: Report::new(config.report, Instant::now()),
        };
        let thread = thread::Builder::new().name("program".into()).spawn({
            let stop = Arc::clone(&stop);
            move || line.run(Ticks::delayed(grid, config.delay), &stop)
        })?;
        Ok(Self {
            link,
            wall,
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

/// The places of the mix itself: the two pictures of each of the [`SLOTS`] on the card, and black.
const MIXED: usize = 5;

/// How long the views of a slot may take. They leave slots out much earlier; this is for a card that hangs.
const VIEWS_PATIENCE: Duration = Duration::from_secs(1);

/// The slots that the views hold: the one that was drawn last and the one that is drawn now.
const VIEWED: usize = 2;

/// How many pictures have a place at once. Of every camera there are those that wait for their slot
/// (the whole slots of the delay and the one that has begun, and one may come a slot early), the one on
/// air and the one just being written. The views hold the pictures of their slots longer, and with them
/// those that they took over from another card.
fn places(cameras: usize, delay: u64) -> usize {
    cameras * (delay as usize + 4) + MIXED + VIEWED * (cameras + 3)
}

/// The same for the pages and the NDI sources. The slots on the card and those of the views can each hold
/// one that is not shown any more.
fn rooms(guests: usize, delay: u64) -> usize {
    guests * (delay as usize + 4 + SLOTS + VIEWED)
}

/// The pages and the NDI sources, and where their pictures come from. Without a `share` there are no pages.
fn guests(
    setup: &vs_core::Setup,
    share: Option<&Path>,
) -> anyhow::Result<Vec<(SourceId, Box<dyn Feed>)>> {
    let mut guests: Vec<(SourceId, Box<dyn Feed>)> = Vec::new();
    for source in &setup.sources {
        match (source.kind, share) {
            (SourceKind::Page, Some(share)) => {
                let page = Page::new(share, &source.id)?;
                guests.push((source.id.clone(), Box::new(page)));
            }
            (SourceKind::Ndi, _) => {
                guests.push((source.id.clone(), Box::new(Ndi::default())));
            }
            _ => {}
        }
    }
    Ok(guests)
}

/// A camera as the program uses it.
struct Input {
    id: SourceId,
    camera: Camera<Kept>,
    /// The last one told in the log.
    signal: Signal,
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
            let (width, height) = (planes.width(), planes.height());
            shelf.keep(&picture).map_err(|e| refused(&e, width, height))
        };
        Ok(Self {
            camera: Camera::start(id.as_str(), receiver, grid, keep)?,
            id,
            signal: Signal::Off,
        })
    }

    fn take(&mut self, wanted: Slot) -> Came<Kept> {
        let picture = self.camera.take(wanted);
        let signal = self.camera.signal();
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

/// Why the mix did not keep a picture of this size.
fn refused(error: &Error, width: u32, height: u32) -> Refused {
    match error {
        Error::Full => Refused::Full,
        _ => Refused::Unfit { width, height },
    }
}

/// The thread of the program: what the cameras have for each slot goes through the mix to the output.
struct Line {
    grid: Grid,
    cameras: Vec<Input>,
    guests: Vec<Guest>,
    /// The state from which the guests have their addresses.
    known: Option<Arc<State>>,
    /// From the slot of the cameras to the slot of the program that shows it.
    delay: u64,
    program: Program,
    output: Output,
    gallery: Gallery,
    report: Report,
}

impl Line {
    fn run(mut self, mut ticks: Ticks, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            let tick = ticks.wait();
            let started = Instant::now();
            self.send_guests();
            let shown = Shown {
                cameras: self.cameras.iter_mut().map(|c| c.take(tick.slot)).collect(),
                layers: self.guests.iter_mut().map(|g| g.take(tick.slot)).collect(),
            };
            let slot = tick.slot.later(self.delay);
            let output = &mut self.output;
            let send = |picture: &Picture| output.send(slot, picture);
            let made = self.program.make(tick.missed, &shown, send);
            self.program.set_unheard(self.output.is_lost());
            self.report.slot(tick.missed, started.elapsed());
            match made {
                // Only now: the views would share the way to the card with the program (#4).
                Ok(()) => {
                    let grid_ns = self.grid.start_ns(slot);
                    if let Some(moment) = self.program.moment(grid_ns, shown) {
                        self.gallery.show(moment);
                    }
                }
                Err(e) => warn!("there is no program for a slot: {e}"),
            }
            if let Some(report) = self.report.due(Instant::now()) {
                self.log(&report);
            }
        }
    }

    /// Tells the pages and the NDI sources where they are now, when something changed.
    fn send_guests(&mut self) {
        let state = self.program.state();
        if (self.known.as_ref()).is_some_and(|known| Arc::ptr_eq(known, &state)) {
            return;
        }
        for guest in &self.guests {
            let source = state.sources.iter().find(|s| s.id == *guest.id());
            let address = source.and_then(|s| s.address.as_deref());
            guest.follow(address.unwrap_or_default());
        }
        self.known = Some(state);
    }

    fn log(&self, report: &Report) {
        let sent = self.output.sent();
        let by_processor = self.program.mixing().by_processor();
        let left_out = self.gallery.left_out();
        info!(
            "{report}; since the start {sent:?}, {by_processor} made by the processor, \
             {left_out} without views"
        );
        for input in &self.cameras {
            let counts = input.camera.counts();
            let ages = input.camera.take_ages();
            info!(
                "{}: {:?}, ready after {ages} ms; since the start {counts:?}",
                input.id, input.signal
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_picture_has_a_place() {
        // Of each of the seven cameras: two whole slots of delay, the slot that has begun, one that came
        // early, the one on air and the one being written. Two plans of two pictures on the card. Black.
        // Two slots of the views, each with all cameras and the three that it can have taken over.
        assert_eq!(places(7, 2), 7 * 6 + 4 + 1 + 2 * 10);
        assert_eq!(places(0, 5), SLOTS * 2 + 1 + 2 * 3);
        // The same six of each guest, and one for each of the slots of the program and of the views.
        assert_eq!(rooms(6, 2), 6 * 6 + 6 * 4);
        assert_eq!(rooms(0, 2), 0);
    }

    #[test]
    fn pages_need_a_place_where_they_are_offered() {
        let setup = vs_desk::strih("test", "0.0.0");
        let ids = |share| -> Vec<String> {
            let guests = guests(&setup, share).unwrap();
            guests.into_iter().map(|(id, _)| id.0).collect()
        };
        let pages = [
            "bible",
            "camera-info",
            "ableset",
            "presenter",
            "moderatori-page",
        ];
        let all = [&pages[..], &["sp-program"]].concat();
        assert_eq!(ids(Some(Path::new("/run/vstack/share"))), all);
        assert_eq!(ids(None), ["sp-program"]);
    }

    #[test]
    fn no_place_is_something_else_than_a_wrong_size() {
        assert_eq!(refused(&Error::Full, 8, 2), Refused::Full);
        let (width, height) = (8, 2);
        let wrong = Error::WrongPlanes(Size::FULL_HD);
        assert_eq!(refused(&wrong, 8, 2), Refused::Unfit { width, height });
    }
}
