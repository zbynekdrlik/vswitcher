use std::mem::replace;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, bail, ensure};
use camera_box_jxs::jxs_send::LinkConfig;
use grid_source::{Arrived, Counts, Ending, HalfSize, Traffic};
use jiff::Timestamp;
use rig_core::slots::{Grid, Slot, Ticks};
use sd_notify::NotifyState;
use tracing::{info, warn};
use vs_api::{
    MAX_GUESTS, MAX_LAYERS, Reception, Signal, Source, SourceId, SourceKind, State, ViewId, Way,
};
use vs_desk::Desk;
use vs_gpu::{Choice, Enlarger, Error, Kept, Layer, Picture, Side, Size};
use vs_level::Hearing;
use vs_link::Link;

use crate::computer::Watch;
use crate::detail::{Detail, Viewers};
use crate::gallery::{Gallery, Wall};
use crate::guest::{Feeds, Guest};
use crate::mixing::{Mixing, Shelf};
use crate::origin::{self, Origin};
use crate::output::Output;
use crate::pace::Pace;
use crate::program::{Came, Due, Program, Shown};
use crate::pulse::Pulse;
use crate::report::{Report, Times};
use crate::stand::Sharing;
use crate::takes::{self, Takes};

/// How many slots can be on the card at once. The engine waits for each before the next one, so the
/// second place is for a slot that the card did not finish in time.
const SLOTS: usize = 2;

/// So long the end waits for the sources that receive. The shortest search of NDI takes one second, and nothing ends
/// it before.
const RECEIVES: Duration = Duration::from_millis(1500);

const _: () = assert!(MAX_LAYERS <= Side::OVER, "a scene has what cannot be mixed");

/// The time between two attempts to open the card.
const OPEN_AGAIN: Duration = Duration::from_secs(5);

pub struct Config {
    pub setup: vs_core::Setup,
    /// Where the pictures of the cameras among the sources come from.
    pub cameras: Vec<(SourceId, Origin)>,
    pub size: Size,
    pub card: Choice,
    /// How long a slot waits for the card before the processor makes it.
    pub patience: Duration,
    /// How long after its start a slot of the cameras is mixed. Their pictures must be decoded by then.
    pub delay: Duration,
    pub program: LinkConfig,
    /// So many slots the program waits before it goes there.
    pub program_waits: usize,
    /// The file for settings and layouts.
    pub store: Option<PathBuf>,
    /// Where the pictures of the pages and the NDI sources come from.
    pub feeds: Feeds,
    /// Where other programs on this computer find the views and the pictures to record. `None` offers them
    /// nothing.
    pub sharing: Option<Sharing>,
    /// The address where the program that keeps the clock of the computer says how it goes.
    pub clock: String,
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
        let mixing = Mixing::start(
            vs_gpu::Setup {
                choice: config.card,
                size: config.size,
                pictures: places(config.cameras.len(), delay),
                layers: rooms(MAX_GUESTS, delay),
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
        let latency = u32::try_from(config.delay.as_millis()).context("the delay is too long")?;
        let ending = Arc::new(Ending::new(RECEIVES));
        let cameras = config
            .cameras
            .into_iter()
            .map(|(id, origin)| {
                let zoom = Arc::new(AtomicU32::new(zoom(&sources, &id)));
                Input::start(
                    id,
                    origin,
                    grid,
                    latency,
                    mixing.shelf(),
                    zoom,
                    ending.clone(),
                )
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let guests = Guests {
            feeds: config.feeds,
            grid,
            shelf: mixing.shelf(),
            ending,
            all: Vec::new(),
        };
        let target = config.program.target.clone();
        let output = Output::start(config.program, grid, config.size, config.program_waits)?;
        let gallery = Gallery::start(mixing.shelf(), VIEWS_PATIENCE, config.sharing.clone())?;
        let wall = gallery.wall().clone();
        let takes = Takes::start(mixing.shelf(), config.sharing)?;
        let (link, requests) = Link::new();
        let latencies = cameras.iter().map(|input| (input.id.clone(), config.delay));
        let pace = Pace::new(slot, latencies, target);
        let stop = Arc::new(AtomicBool::new(false));
        let line = Line {
            grid,
            cameras,
            guests,
            known: None,
            delay,
            size: config.size,
            detail: Detail::default(),
            program: Program::new(desk, requests, mixing, config.size),
            output,
            gallery,
            takes,
            pulse: Pulse::new(Instant::now()),
            pace,
            computer: Watch::start(config.clock)?,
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

/// How long a camera waits for the card to make its picture larger, before the processor does it. The card
/// needs less than two milliseconds for each, and all cameras may come at once.
const LARGER: Duration = Duration::from_millis(30);

/// How long the card may take for one picture of a page or of NDI. It does the program first.
const GUESTS_PATIENCE: Duration = Duration::from_millis(100);

/// How long the views of a slot may take. They leave slots out much earlier; this is for a card that hangs.
const VIEWS_PATIENCE: Duration = Duration::from_secs(1);

/// The slots that the views hold: the one that was drawn last and the one that is drawn now.
const VIEWED: usize = 2;

/// How many pictures of a camera that is made larger have a place as they came: the newest, the one just being
/// written, the one in the slot whose program is made now, and one in each slot that the views hold.
const UNCUT: usize = 5;

/// How many pictures have a place at once. Of every camera there are those that wait for their slot
/// (the whole slots of the delay and the one that has begun, and one may come a slot early), the one on
/// air, the one just being written, and one that the card did not make larger in time. The views hold the pictures of their slots longer, and with them
/// those that they took over from another card. The same holds for the takes: the slots that wait, the one in
/// hand, and the two pictures of each on the card.
fn places(cameras: usize, delay: u64) -> usize {
    let waiting = cameras * (delay as usize + 5);
    let viewed = VIEWED * (cameras + 3);
    let taken = (takes::WAITING + 1) * cameras + takes::PLACES * 2;
    waiting + MIXED + viewed + taken + UNCUT * cameras
}

/// The same for the pages and the NDI sources. The slots on the card, those of the views and those of the takes
/// can each hold one that is not shown any more.
fn rooms(guests: usize, delay: u64) -> usize {
    let taken = takes::WAITING + 1 + takes::PLACES;
    let of_each: usize = [delay as usize, 4, SLOTS, VIEWED, taken].iter().sum();
    guests * of_each
}

/// Why a picture was not kept.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
enum Refused {
    #[error("no free place for a picture")]
    Full,
    #[error("a picture of {0} does not fit the mix")]
    Unfit(Size),
}

/// How large the pictures of a camera are made, in percent.
pub(crate) fn zoom(sources: &[Source], camera: &SourceId) -> u32 {
    let source = sources.iter().find(|source| source.id == *camera);
    source.and_then(|source| source.zoom).unwrap_or(100)
}

/// A camera as the program uses it.
struct Input {
    id: SourceId,
    camera: grid_source::Source<Shot>,
    /// Tells it that half of the size is enough.
    half: Option<HalfSize>,
    way: Way,
    address: String,
    /// How long after it was captured its picture is mixed, in ms.
    latency: u32,
    /// The last one told in the log.
    signal: Signal,
    /// How large its picture is made, in percent, for the thread of the camera.
    zoom: Arc<AtomicU32>,
    uncut: Uncut,
}

/// A picture of a camera for the mix.
#[derive(Clone)]
struct Shot {
    picture: Kept,
    /// Whether its edges were cut off.
    is_larger: bool,
}

fn is_larger(percent: u32) -> bool {
    percent > 100
}

/// The newest picture of a camera as it came.
#[derive(Clone, Default)]
struct Uncut(Arc<Mutex<Option<Kept>>>);

impl Uncut {
    /// What was there is let go only when nobody waits here any more: that can take a while.
    fn set(&self, picture: Option<Kept>) {
        let _before = replace(&mut *self.lock(), picture);
    }

    fn get(&self) -> Option<Kept> {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Option<Kept>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Input {
    fn start(
        id: SourceId,
        origin: Origin,
        grid: Grid,
        latency: u32,
        shelf: Shelf,
        zoom: Arc<AtomicU32>,
        ending: Arc<Ending>,
    ) -> anyhow::Result<Self> {
        let (way, address) = match &origin {
            Origin::JpegXs(config) => (Way::JpegXs, config.listen.to_string()),
            Origin::Ndi(source, _) => (Way::Ndi, source.clone()),
        };
        let (percent, mut enlarger) = (Arc::clone(&zoom), Enlarger::new(LARGER));
        let uncut = Uncut::default();
        let came = uncut.clone();
        let keep = move |arrived: &Arrived| {
            let percent = percent.load(Ordering::Relaxed);
            let decoded = origin::decoded(arrived.picture);
            let picture = shelf
                .keep_enlarged(decoded, percent, &mut enlarger)
                .map_err(|e| refused(&e, origin::size(arrived.size)))?;
            let is_larger = is_larger(percent);
            came.set(if is_larger {
                // The program does without it, so a failure is none of the camera.
                shelf.keep(decoded).ok()
            } else {
                Some(picture.clone())
            });
            Ok::<_, Refused>(Shot { picture, is_larger })
        };
        let (camera, half) = origin.start(id.as_str(), grid, keep, ending)?;
        Ok(Self {
            camera,
            half,
            id,
            way,
            address,
            latency,
            signal: Signal::Off,
            zoom,
            uncut,
        })
    }

    /// How its pictures come, and the traffic of the same moment.
    fn reception(&self) -> (Reception, Traffic) {
        let traffic = self.camera.traffic();
        let empty = Reception {
            camera: self.id.clone(),
            way: self.way,
            address: self.address.clone(),
            signal: self.signal,
            received: 0,
            damaged: None,
            lost: None,
            left_out: None,
            has_signal: None,
            shown: 0,
            repeated: 0,
            dropped: 0,
            surplus: Some(0),
            off_clock: 0,
            latency_ms: Some(self.latency),
            resends: None,
        };
        (counted(empty, self.camera.counts(), traffic), traffic)
    }

    /// Adds what the camera has for this slot.
    fn take(&mut self, wanted: Slot, shown: &mut Shown) {
        let shot = self.camera.take(wanted);
        let signal = origin::signal(self.camera.signal());
        if signal != self.signal {
            info!("{}: {:?}, was {:?}", self.id, signal, self.signal);
            self.signal = signal;
        }
        if shot.as_ref().is_some_and(|shot| shot.is_larger) {
            shown.uncut.insert(self.id.clone(), self.uncut.get());
        }
        shown.cameras.push(Came {
            source: self.id.clone(),
            picture: shot.map(|shot| shot.picture),
            signal,
        });
    }
}

/// Why the mix did not keep a picture of this size.
fn refused(error: &Error, size: Size) -> Refused {
    match error {
        Error::Full => Refused::Full,
        _ => Refused::Unfit(size),
    }
}

/// The pages and the NDI sources. They come and go with the sources.
struct Guests {
    feeds: Feeds,
    grid: Grid,
    shelf: Shelf,
    ending: Arc<Ending>,
    all: Vec<(SourceKind, Guest)>,
}

impl Guests {
    /// What they have for a slot.
    fn take(&mut self, slot: Slot) -> Vec<Came<Layer>> {
        let all = self.all.iter_mut();
        all.map(|(_, guest)| guest.take(slot)).collect()
    }

    /// What is heard of the one that is the stream.
    fn heard(&self) -> Option<Hearing> {
        self.all.iter().find_map(|(_, guest)| guest.heard())
    }

    /// Tells each where it is now. It never waits: the program is made in this thread. Only the NDI source that shows
    /// the stream is listened to.
    fn follow(&mut self, sources: &[Source], stream: Option<&SourceId>) {
        // Another one can have the same id by now.
        let is_one = |(kind, guest): &(SourceKind, Guest), source: &Source| {
            source.id == *guest.id() && source.kind == *kind
        };
        let is_gone = |own: &mut (SourceKind, Guest)| !sources.iter().any(|s| is_one(own, s));
        for (_, gone) in self.all.extract_if(.., is_gone) {
            info!("{}: deleted", gone.id());
            gone.leave();
        }
        for source in sources {
            let known = self.all.iter().position(|own| is_one(own, source));
            let Some(at) = known.or_else(|| self.start(source)) else {
                continue;
            };
            let (_, guest) = &self.all[at];
            // Before the address, so that it holds for the first picture too.
            guest.be_transparent(source.transparent.unwrap_or(true));
            // A page has no sound that could be missed.
            guest.be_heard(source.kind == SourceKind::Ndi && stream == Some(&source.id));
            guest.follow(source.address.as_deref().unwrap_or_default());
        }
    }

    /// Gives its place. `None` when it is no guest, or when there is no thread for it: with the next change it is
    /// tried again.
    fn start(&mut self, source: &Source) -> Option<usize> {
        let feed = (self.feeds)(source)?;
        let started = Guest::start(
            source.id.clone(),
            self.grid,
            self.shelf.clone(),
            feed,
            GUESTS_PATIENCE,
            Arc::clone(&self.ending),
        );
        match started {
            Ok(guest) => self.all.push((source.kind, guest)),
            Err(why) => {
                warn!("{}: it cannot be received: {why}", source.id);
                return None;
            }
        }
        Some(self.all.len() - 1)
    }
}

/// The thread of the program: what the cameras have for each slot goes through the mix to the output.
struct Line {
    grid: Grid,
    cameras: Vec<Input>,
    guests: Guests,
    /// The state from which the guests have their addresses and the cameras their zoom, and who looked at something
    /// then.
    known: Option<(Arc<State>, Viewers)>,
    /// From the slot of the cameras to the slot of the program that shows it.
    delay: u64,
    /// Of the program.
    size: Size,
    detail: Detail,
    program: Program,
    output: Output,
    gallery: Gallery,
    takes: Takes,
    pulse: Pulse,
    pace: Pace,
    computer: Watch,
    report: Report,
}

impl Line {
    fn run(mut self, mut ticks: Ticks, stop: &AtomicBool) {
        while !stop.load(Ordering::Relaxed) {
            let tick = ticks.wait();
            let started = Instant::now();
            self.follow_state();
            let mut shown = Shown {
                layers: self.guests.take(tick.slot),
                stream: self.guests.heard(),
                ..Shown::default()
            };
            for camera in &mut self.cameras {
                camera.take(tick.slot, &mut shown);
            }
            let slot = tick.slot.later(self.delay);
            let due = Due {
                missed: tick.missed,
                is_at_start: self.pace.is_at_start(),
                slot: slot.0,
                grid_ns: self.grid.start_ns(slot),
            };
            let output = &mut self.output;
            let send = |picture: &Picture| output.send(slot, picture);
            let made = self.program.make(due, &shown, send);
            self.program.set_unheard(self.output.is_lost());
            let (missed, took) = (tick.missed, started.elapsed());
            self.pace.slot(missed, made.is_ok(), took, Timestamp::now());
            // Once a second is enough for people and for the rig test.
            if self.pulse.is_due(started) {
                self.tell();
                // This is the thread that must not stand still.
                let _ = sd_notify::notify(&[NotifyState::Watchdog]);
            }
            self.report.slot(tick.missed, started.elapsed());
            match made {
                // Only now: these would share the way to the card with the program (#4).
                Ok(()) => {
                    if let Some(moment) = self.program.moment(shown) {
                        self.takes.add(&moment);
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

    /// How the pictures of the cameras come and whether all of it keeps up, for whoever asks.
    fn tell(&mut self) {
        let mut cameras = Vec::new();
        for (number, input) in self.cameras.iter().enumerate() {
            let (reception, traffic) = input.reception();
            let oldest = input.camera.take_oldest();
            self.pace
                .camera(number, oldest, &reception, &traffic, Timestamp::now());
            cameras.push(reception);
        }
        self.pace.stream(self.output.renewed(), self.output.bits());
        self.program.set_cameras(cameras);
        let performance = self.pace.told(self.computer.now());
        self.program.set_performance(performance);
    }

    /// Tells the pages and the NDI sources where they are now, and the cameras how large they are and are seen,
    /// when something changed.
    fn follow_state(&mut self) {
        let state = self.program.state();
        let cameras = self.cameras.iter().map(|camera| camera.id.clone());
        let viewers = Viewers {
            alone: self.takes.alone(cameras),
            shading_big: self.gallery.wall().is_taken(ViewId::ShadingBig),
        };
        let known = self.known.as_ref();
        if known.is_some_and(|known| is_same(known, &state, &viewers)) {
            return;
        }
        let stream = state.stream.as_ref().map(|stream| &stream.source);
        self.guests.follow(&state.sources, stream);
        for camera in &self.cameras {
            (camera.zoom).store(zoom(&state.sources, &camera.id), Ordering::Relaxed);
        }
        let over_jxs = (self.cameras.iter()).filter(|camera| camera.way == Way::JpegXs);
        let over_jxs = over_jxs.map(|camera| camera.id.clone()).collect();
        let small = (self.detail).small(&state, over_jxs, &viewers, self.size, Instant::now());
        for camera in &self.cameras {
            if let Some(half) = &camera.half {
                half.set(small.contains(&camera.id));
            }
        }
        self.known = Some((state, viewers));
    }

    fn log(&self, report: &Report) {
        let sent = self.output.sent();
        let by_processor = self.program.mixing().by_processor();
        let left_out = self.gallery.left_out();
        let not_taken = self.takes.left_out();
        info!(
            "{report}; since the start {sent:?}, {by_processor} made by the processor, \
             {left_out} without views, {not_taken} not given to the recorder"
        );
        for input in &self.cameras {
            let counts = input.camera.counts();
            let ages = Times::from(input.camera.take_ages());
            info!(
                "{}: {:?}, ready after {ages} ms; since the start {counts:?}",
                input.id, input.signal
            );
        }
    }
}

/// Whether it is the very same state, with the same people looking.
fn is_same((known, before): &(Arc<State>, Viewers), state: &Arc<State>, viewers: &Viewers) -> bool {
    Arc::ptr_eq(known, state) && before == viewers
}

/// The same with what was counted on the way and on the grid.
fn counted(reception: Reception, counts: Counts, traffic: Traffic) -> Reception {
    Reception {
        received: traffic.received,
        damaged: traffic.damaged,
        lost: traffic.lost,
        left_out: traffic.unsent,
        has_signal: traffic.has_signal,
        shown: counts.new,
        repeated: counts.repeated,
        dropped: counts.dropped + traffic.left_out,
        surplus: Some(counts.surplus),
        off_clock: counts.off_clock,
        resends: traffic.resends.map(origin::resends),
        ..reception
    }
}

#[cfg(test)]
mod tests {
    use grid_source::Resends;

    use super::*;

    #[test]
    fn a_picture_that_was_never_shown_is_dropped_wherever_it_ended() {
        let reception = Reception {
            camera: "cam2".into(),
            way: Way::JpegXs,
            address: "0.0.0.0:7002".into(),
            signal: Signal::Ok,
            received: 0,
            damaged: None,
            lost: None,
            left_out: None,
            has_signal: None,
            shown: 0,
            repeated: 0,
            dropped: 0,
            surplus: Some(0),
            off_clock: 0,
            latency_ms: Some(80),
            resends: None,
        };
        let resends = Some(Resends {
            resend_hold_ms: 27,
            asked: 8,
            asked_slices: 5,
            recovered: 7,
            too_late: 2,
        });
        let counts = Counts {
            new: 90,
            repeated: 4,
            dropped: 3,
            surplus: 1,
            off_clock: 1,
        };
        let traffic = Traffic {
            received: 98,
            damaged: Some(5),
            lost: Some(6),
            cut: 3,
            unsent: Some(2),
            has_signal: Some(true),
            left_out: 4,
            resends,
            volume: None,
        };
        let expected = Reception {
            received: 98,
            damaged: Some(5),
            lost: Some(6),
            left_out: Some(2),
            has_signal: Some(true),
            shown: 90,
            repeated: 4,
            dropped: 7,
            surplus: Some(1),
            off_clock: 1,
            resends: Some(vs_api::Resends {
                resend_hold_ms: 27,
                asked: 8,
                asked_slices: 5,
                recovered: 7,
                too_late: 2,
            }),
            ..reception.clone()
        };
        assert_eq!(counted(reception, counts, traffic), expected);
    }

    #[test]
    fn another_state_or_somebody_else_who_looks_is_something_new() {
        let state = || {
            Arc::new(
                vs_core::Switcher::new(vs_desk::strih("test", "0"))
                    .unwrap()
                    .state(),
            )
        };
        let viewers = |ids: &[&str], shading_big| Viewers {
            alone: ids.iter().copied().map(SourceId::from).collect(),
            shading_big,
        };
        let known = (state(), viewers(&["cam4"], false));
        assert!(is_same(&known, &known.0, &viewers(&["cam4"], false)));
        assert!(!is_same(&known, &known.0, &viewers(&[], false)));
        assert!(!is_same(&known, &known.0, &viewers(&["cam4"], true)));
        assert!(!is_same(&known, &state(), &viewers(&["cam4"], false)));
    }

    #[test]
    fn every_picture_has_a_place() {
        // Of each of the seven cameras: two whole slots of delay, the slot that has begun, one that came
        // early, the one on air and the one being written. Two plans of two pictures on the card. Black.
        // Two slots of the views, each with all cameras and the three that it can have taken over. Four slots
        // for the recorder, and four plans of two pictures on the card. Of each camera as it came: the newest, the
        // one being written, the one in the slot whose program is made now, and one in each slot of the views.
        let as_they_came = 5 * 7;
        assert_eq!(
            places(7, 2),
            7 * 7 + 4 + 1 + 2 * 10 + 4 * 7 + 4 * 2 + as_they_came
        );
        assert_eq!(places(0, 5), SLOTS * 2 + 1 + 2 * 3 + 4 * 2);
        // The same six of each guest, and one for each of the slots of the program and of the views.
        assert_eq!(rooms(6, 2), 6 * 6 + 6 * 4 + 6 * 8);
        assert_eq!(rooms(0, 2), 0);
    }

    #[test]
    fn only_more_than_the_whole_picture_is_larger() {
        assert_eq!([99, 100, 101].map(is_larger), [false, false, true]);
    }

    #[test]
    fn no_place_is_something_else_than_a_wrong_size() {
        let size = Size {
            width: 8,
            height: 2,
        };
        assert_eq!(refused(&Error::Full, size), Refused::Full);
        let wrong = Error::WrongPlanes(Size::FULL_HD);
        assert_eq!(refused(&wrong, size), Refused::Unfit(size));
    }
}
