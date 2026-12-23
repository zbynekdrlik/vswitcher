//! One recording: a thread that takes the pictures and has them encoded, and one that puts them into a file
//! together with the sound.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use thiserror::Error;
use tracing::info;
use vs_api::{Recorded, SourceId, TroubleReason};
use vs_grid::{Grid, Slot, Ticks};

use crate::disk::{Busy, Later, Store};
use crate::film::{Film, Head};
use crate::h265::Colour;
use crate::held;
use crate::slots::{Due, Slots};
use crate::tape::{self, Tape};

/// How long one wait for a picture or a packet is.
const TURN: Duration = Duration::from_millis(100);
/// Without a picture for so long, or with nothing that gets to the file, the operator is told.
const PATIENCE: Duration = Duration::from_secs(2);
/// How long the last packets may take. It is for a card that hangs.
const LAST: Duration = Duration::from_secs(2);
/// Sound is on the tape no later than this after it was to be heard.
const SETTLED: i64 = 50_000_000;
/// The longest wait for sound. Whoever waited longer would wait for a clock that was set.
const LONGEST: i64 = 1_000_000_000;

/// The graphics card, as far as a recording needs it.
pub trait Card: Send + Sync {
    /// The pictures of the source from now on.
    fn reel(&self, source: &SourceId) -> anyhow::Result<Box<dyn Reel>>;
}

/// The pictures of one source on the card, one after another, and what encodes them. When it goes, its packets
/// end, unless the card hangs.
pub trait Reel: Send {
    /// Waits for the picture after the last one and keeps it. Gives its time in ns since 1970.
    fn next(&mut self, within: Duration) -> anyhow::Result<Option<i64>>;
    /// Makes the encoder for pictures like the one that came last.
    fn begin(&mut self, quality: &Quality) -> anyhow::Result<Encoding>;
    /// Encodes the picture that came last, for this time.
    fn fresh(&mut self, grid_ns: i64) -> anyhow::Result<()>;
    /// Encodes the picture that was encoded last once more, for this time.
    fn again(&mut self, grid_ns: i64) -> anyhow::Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality {
    pub colour: Colour,
    pub mbps: u32,
    /// Pictures a second.
    pub rate: NonZeroU32,
}

pub struct Encoding {
    pub width: u32,
    pub height: u32,
    pub packets: Box<dyn Packets>,
}

/// Why an encoder that works takes no more pictures.
#[derive(Debug, Error)]
pub enum Refused {
    #[error("too many packets wait for the file")]
    TooManyWait,
    #[error("nobody takes the packets")]
    NobodyTakes,
}

/// The encoded pictures, in their order.
pub trait Packets: Send {
    /// Waits for the next one.
    fn next(&mut self, within: Duration) -> anyhow::Result<Next>;
}

pub enum Next {
    Packet(Packet),
    /// None came in this time.
    Nothing,
    /// The reel is gone, and this was all.
    End,
}

pub struct Packet {
    /// The time it was encoded for.
    pub grid_ns: i64,
    pub key: bool,
    /// An access unit with start codes. A key picture has the description of the stream in front.
    pub data: Vec<u8>,
}

/// What is to be recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Order {
    pub source: SourceId,
    pub quality: Quality,
    /// How much later than it comes the sound belongs to the picture.
    pub sound_delay_ms: i32,
}

/// What a recording needs, whichever it is.
#[derive(Clone)]
pub(crate) struct Place {
    pub card: Arc<dyn Card>,
    pub folder: Arc<dyn Store>,
    pub tape: Arc<Tape>,
}

/// What a recording says of itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Told {
    /// From the moment when something is written to it.
    pub file: Option<Recorded>,
    pub trouble: Option<TroubleReason>,
}

/// Whether anything gets to the file.
#[derive(Default)]
struct Pace {
    /// When the last packet came from the encoder.
    came: Mutex<Option<Instant>>,
    disk: Arc<Busy>,
    /// There will be no more pictures.
    is_over: AtomicBool,
}

impl Pace {
    /// Why nothing has got there for a while. `None` when it goes on. Without a file no packet is missed.
    fn stands(&self, has_file: bool) -> Option<TroubleReason> {
        if self.disk.is_for(PATIENCE) {
            return Some(CannotWrite);
        }
        let came = held(&self.came).filter(|_| has_file);
        let is_long_ago = came.is_some_and(|came| came.elapsed() >= PATIENCE);
        is_long_ago.then_some(CannotEncode)
    }

    /// Waits for the next packet. `None` when there are no more.
    fn next(&self, packets: &mut dyn Packets) -> anyhow::Result<Option<Packet>> {
        let mut since = Instant::now();
        let next = loop {
            match packets.next(TURN)? {
                Next::Packet(packet) => break Some(packet),
                Next::End => break None,
                Next::Nothing if !self.is_over.load(Ordering::Relaxed) => since = Instant::now(),
                Next::Nothing if since.elapsed() >= LAST => break None,
                Next::Nothing => {}
            }
        };
        // After the last one nothing waits for the encoder any more.
        *held(&self.came) = next.is_some().then(Instant::now);
        Ok(next)
    }
}

/// Whom it tells, and `news` for whoever waits for a change.
#[derive(Clone)]
struct Teller {
    told: Arc<Mutex<Told>>,
    news: Arc<dyn Fn() + Send + Sync>,
}

impl Teller {
    fn tell(&self, change: impl FnOnce(&mut Told)) {
        let changed = {
            let told = &mut *held(&self.told);
            let before = told.clone();
            change(told);
            *told != before
        };
        if changed {
            (self.news)();
        }
    }

    /// Nothing more is written.
    fn failed(&self, reason: TroubleReason) {
        self.tell(|told| {
            *told = Told {
                file: None,
                trouble: Some(reason),
            };
        });
    }
}

/// Runs until it is stopped or something fails.
pub(crate) struct Recording {
    stop: Arc<AtomicBool>,
    told: Arc<Mutex<Told>>,
    pace: Arc<Pace>,
    thread: JoinHandle<Result<(), Failure>>,
}

impl Recording {
    /// `news` is called when what it tells has changed.
    pub fn start(
        order: Order,
        place: Place,
        news: impl Fn() + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let told = Arc::default();
        let pace = Arc::<Pace>::default();
        let teller = Teller {
            told: Arc::clone(&told),
            news: Arc::new(news),
        };
        let thread = thread::Builder::new().name("pictures".into()).spawn({
            let (stop, pace) = (Arc::clone(&stop), Arc::clone(&pace));
            move || {
                let ended = record(order, &place, &stop, &teller, &pace);
                if let Err(failure) = &ended {
                    teller.failed(failure.reason);
                }
                ended
            }
        })?;
        Ok(Self {
            stop,
            told,
            pace,
            thread,
        })
    }

    pub fn told(&self) -> Told {
        let told = held(&self.told).clone();
        match self.pace.stands(told.file.is_some()) {
            None => told,
            // Perhaps there is a file, but nothing is being written to it.
            trouble => Told {
                file: None,
                trouble,
            },
        }
    }

    /// Whether it has begun its file, also while the file stands.
    pub fn has_file(&self) -> bool {
        held(&self.told).file.is_some()
    }

    /// Asks it to end. What is taken already still gets into the file.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn has_ended(&self) -> bool {
        self.thread.is_finished()
    }

    /// Why it ended, if it was not asked to. Waits for that.
    pub fn failure(self) -> Option<Failure> {
        let gone = |_| Err(anyhow::anyhow!("a thread is gone")).because(CannotEncode);
        self.thread.join().unwrap_or_else(gone).err()
    }
}

pub(crate) struct Failure {
    pub reason: TroubleReason,
    pub why: anyhow::Error,
}

/// Says for the operator what an error means.
trait Because<T> {
    fn because(self, reason: TroubleReason) -> Result<T, Failure>;
}

impl<T, E: Into<anyhow::Error>> Because<T> for Result<T, E> {
    fn because(self, reason: TroubleReason) -> Result<T, Failure> {
        self.map_err(|why| Failure {
            reason,
            why: why.into(),
        })
    }
}

use TroubleReason::{CannotEncode, CannotWrite, NoPicture};

fn record(
    order: Order,
    place: &Place,
    stop: &AtomicBool,
    teller: &Teller,
    pace: &Arc<Pace>,
) -> Result<(), Failure> {
    let source = order.source.clone();
    let mut reel = place.card.reel(&source).because(CannotEncode)?;
    let asked = Instant::now();
    let first = loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Some(time) = reel.next(TURN).because(CannotEncode)? {
            break time;
        }
        if asked.elapsed() >= PATIENCE {
            teller.tell(|told| told.trouble = Some(NoPicture));
        }
    };
    let grid = Grid::new(order.quality.rate);
    let first = slot_of(&grid, first);
    let encoding = reel.begin(&order.quality).because(CannotEncode)?;
    let binding = Binding {
        order,
        grid,
        first,
        folder: Arc::clone(&place.folder),
        tape: Arc::clone(&place.tape),
        teller: teller.clone(),
        pace: Arc::clone(pace),
    };
    let binder = thread::Builder::new().name("file".into());
    let binder = binder.spawn(move || binding.bind(encoding));
    let binder = binder.because(CannotWrite)?;
    let taken = take(&mut *reel, first, &grid, stop, teller);
    let taken = taken.map_err(|why| {
        let reason = match why.downcast_ref() {
            // The disk is too slow.
            Some(Refused::TooManyWait) => CannotWrite,
            // The file failed before, and tells its own reason below.
            Some(Refused::NobodyTakes) => {
                return Failure {
                    reason: CannotWrite,
                    why,
                };
            }
            None => CannotEncode,
        };
        // It is said before anything here waits for the card or the disk.
        teller.failed(reason);
        Failure { reason, why }
    });
    // Only now its packets end, and with them the file.
    pace.is_over.store(true, Ordering::Relaxed);
    drop(reel);
    let bound = binder.join();
    // Without a file nobody takes the packets, so the reel fails, too. The first reason is the right one.
    bound.unwrap_or_else(|_| Err(anyhow::anyhow!("a thread is gone")).because(CannotWrite))?;
    taken
}

fn slot_of(grid: &Grid, ns: i64) -> Slot {
    grid.slot_of_stamp(u64::try_from(ns / 100).unwrap_or(0))
}

/// Has a picture encoded for every slot, from the `first` one on, whose picture is there already.
fn take(
    reel: &mut dyn Reel,
    first: Slot,
    grid: &Grid,
    stop: &AtomicBool,
    teller: &Teller,
) -> anyhow::Result<()> {
    let mut slots = Slots::new(first, grid.rate());
    let mut seen = Instant::now();
    let mut due = Due {
        again: 0,
        new: true,
    };
    loop {
        for _ in 0..due.again {
            reel.again(grid.start_ns(slots.next()))?;
            slots.filled();
        }
        if due.new {
            reel.fresh(grid.start_ns(slots.next()))?;
            slots.filled();
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let came = reel.next(TURN)?;
        let next = match came {
            Some(time) => slots.picture(slot_of(grid, time)),
            None => slots.nothing(grid.slot_at(Ticks::now())),
        };
        due = match next {
            Ok(due) => due,
            Err(why) => {
                info!("a new file begins: {why}");
                return Ok(());
            }
        };
        if came.is_some() {
            seen = Instant::now();
        }
        let trouble = (seen.elapsed() >= PATIENCE).then_some(NoPicture);
        teller.tell(|told| told.trouble = trouble);
    }
}

/// Puts pictures and sound together.
struct Binding {
    order: Order,
    grid: Grid,
    first: Slot,
    folder: Arc<dyn Store>,
    tape: Arc<Tape>,
    teller: Teller,
    pace: Arc<Pace>,
}

impl Binding {
    fn bind(self, encoding: Encoding) -> Result<(), Failure> {
        let Encoding {
            width,
            height,
            mut packets,
        } = encoding;
        let mut next = || self.pace.next(&mut *packets).because(CannotEncode);
        let Some(mut packet) = next()? else {
            return Ok(());
        };
        let start = self.grid.start_ns(self.first);
        let begun = zoned(start).because(CannotWrite)?;
        let rate = self.grid.rate();
        let head = Head {
            width,
            height,
            colour: self.order.quality.colour,
            rate: self.order.quality.rate,
            start,
            time_code: format!("{}:{:02}", begun.strftime("%H:%M:%S"), self.first.0 % rate),
        };
        let source = &self.order.source;
        let begin = || self.folder.begin(source, &begun);
        let (file, recorded) = self.pace.disk.with(begin).because(CannotWrite)?;
        let name = recorded.file.clone();
        info!("{source} is recorded to {name}, {:?}", self.order.quality);
        let (later, writing) =
            Later::new(file, Arc::clone(&self.pace.disk)).because(CannotWrite)?;
        let mut film = Film::begin(later, &head, &packet.data).because(CannotWrite)?;
        self.teller.tell(|told| told.file = Some(recorded));

        loop {
            let at = packet.grid_ns - start;
            film.picture(at, packet.key, &packet.data)
                .because(CannotWrite)?;
            film.sound(at, &self.sound(packet.grid_ns))
                .because(CannotWrite)?;
            packet = match next()? {
                Some(next) => next,
                None => break,
            };
        }
        film.end().because(CannotWrite)?;
        writing.end().because(CannotWrite)?;
        info!("{name} is complete");
        Ok(())
    }

    /// The sound that belongs to the picture of this time.
    fn sound(&self, grid_ns: i64) -> Vec<tape::Frame> {
        let slot = slot_of(&self.grid, grid_ns);
        let end = self.grid.start_ns(slot.next());
        let delay = i64::from(self.order.sound_delay_ms) * 1_000_000;
        let now = i64::try_from(Ticks::now() * 100).unwrap_or(i64::MAX);
        thread::sleep(until_heard(end, delay, now));
        // The delay is taken off the places and not off the times, so that no sample comes twice or is left out.
        let places = tape::place(grid_ns)..tape::place(end);
        let count = places.end - places.start;
        let from = places.start.checked_add_signed(-tape::length(delay));
        self.tape.read(from.unwrap_or(0), count as usize)
    }
}

/// How long to wait until the sound that belongs to the pictures up to the time `end` is on the tape.
fn until_heard(end: i64, delay: i64, now: i64) -> Duration {
    let wait = (end - delay + SETTLED).saturating_sub(now);
    match wait {
        0..=LONGEST => Duration::from_nanos(wait.unsigned_abs()),
        _ => Duration::ZERO,
    }
}

fn zoned(ns: i64) -> anyhow::Result<jiff::ZonedDateTime> {
    let time = Timestamp::from_nanosecond(i128::from(ns)).context("the time of the picture")?;
    Ok(time.to_zoned_datetime(TimeZone::system()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The card waits so many turns before each packet. After the last one it hangs.
    struct Late {
        turns: usize,
        packets: usize,
        waited: usize,
    }

    impl Packets for Late {
        fn next(&mut self, within: Duration) -> anyhow::Result<Next> {
            self.waited += 1;
            if self.packets == 0 || self.waited <= self.turns {
                thread::sleep(within);
                return Ok(Next::Nothing);
            }
            self.waited = 0;
            self.packets -= 1;
            Ok(Next::Packet(Packet {
                grid_ns: self.packets as i64,
                key: true,
                data: Vec::new(),
            }))
        }
    }

    #[test]
    fn the_last_packets_get_their_time_and_a_card_that_hangs_no_more() {
        let pace = Pace::default();
        let mut late = Late {
            // Longer than the last ones may take, and it is not over yet.
            turns: 22,
            packets: 3,
            waited: 0,
        };
        let next = |late: &mut Late| {
            let packet = pace.next(late).unwrap();
            packet.map(|packet| packet.grid_ns)
        };
        assert_eq!(next(&mut late), Some(2));
        late.turns = 3;
        let mut next = || next(&mut late);
        pace.is_over.store(true, Ordering::Relaxed);
        assert_eq!([next(), next()], [Some(1), Some(0)]);
        let start = Instant::now();
        assert_eq!(next(), None);
        assert!(start.elapsed() >= LAST);
    }

    #[test]
    fn sound_gets_the_time_to_come() {
        let ms = |n: i64| n * 1_000_000;
        let wait = |end, now| until_heard(ms(end), 0, ms(now)).as_millis();
        assert_eq!(wait(1000, 1000), 50);
        assert_eq!(wait(1000, 990), 60);
        assert_eq!(wait(1000, 1049), 1);
        assert_eq!(wait(1000, 1051), 0);
        assert_eq!(wait(1900, 1000), 950);
        assert_eq!(wait(1951, 1000), 0, "a clock that was set holds up nothing");
        assert_eq!(until_heard(ms(1000), 0, i64::MAX), Duration::ZERO);
        // What belongs to a later picture is there sooner.
        let delayed = |by| until_heard(ms(1000), ms(by), ms(1000)).as_millis();
        assert_eq!([31, 60, -100].map(delayed), [19, 0, 150]);
    }
}
