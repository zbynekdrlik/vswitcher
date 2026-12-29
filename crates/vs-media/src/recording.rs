//! One recording: a thread that takes the pictures and has them encoded, and one that puts them into a file
//! together with the sound.

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use dlink::tape::{Frame, Tape};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use recording_file::{Busy, Codec, Film, Head, Later, Sound, pcm};
use rig_core::slots::{Grid, Slot, Ticks};
use thiserror::Error;
use tracing::info;
use vs_api::{Recorded, SourceId, TroubleReason};

use crate::cuts::Footage;
use crate::disk::{Store, ending};
use crate::held;
use crate::slots::{Due, Slots};
use crate::time_code::TimeCode;
use crate::track::Track;

/// How long one wait for a picture or a packet is.
const TURN: Duration = Duration::from_millis(100);
/// Without a picture for so long, or with nothing that gets to the file, the operator is told.
const PATIENCE: Duration = Duration::from_secs(2);
/// How long the last packets may take. It is for a card that hangs.
const LAST: Duration = Duration::from_secs(2);
/// So many ns the sound may come too late. The encoder keeps the packets of two seconds meanwhile.
const LATE: i64 = 500_000_000;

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

/// How much of its colour a picture keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    /// One value for four pixels (4:2:0).
    Quarter,
    /// One for each pixel (4:4:4).
    Full,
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
    /// So many slots have the picture before once more. The next report is soon enough for that.
    repeated: AtomicU64,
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

/// What is in the file of a recording, for whoever reads along. A recording that is over has given it away.
#[derive(Debug, Default)]
pub(crate) struct Content {
    /// As it was when it began.
    begun: OnceLock<Footage>,
    pictures: AtomicU64,
}

impl Content {
    /// There is a file now. To be called once.
    pub fn begin(&self, footage: Footage) {
        let _ = self.begun.set(footage);
    }

    /// One more picture is in it.
    pub fn grow(&self) {
        self.pictures.fetch_add(1, Ordering::Relaxed);
    }

    /// As far as it has come. `None` without a file.
    pub fn footage(&self) -> Option<Footage> {
        Some(Footage {
            pictures: self.pictures.load(Ordering::Relaxed),
            ..self.begun.get()?.clone()
        })
    }
}

/// Runs until it is stopped or something fails.
pub(crate) struct Recording {
    stop: Arc<AtomicBool>,
    told: Arc<Mutex<Told>>,
    pace: Arc<Pace>,
    content: Arc<Content>,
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
        let content = Arc::<Content>::default();
        let teller = Teller {
            told: Arc::clone(&told),
            news: Arc::new(news),
        };
        let thread = thread::Builder::new().name("pictures".into()).spawn({
            let (stop, pace) = (Arc::clone(&stop), Arc::clone(&pace));
            let content = Arc::clone(&content);
            move || {
                let ended = record(order, &place, &stop, &teller, &pace, content);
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
            content,
            thread,
        })
    }

    pub fn content(&self) -> Arc<Content> {
        Arc::clone(&self.content)
    }

    pub fn told(&self) -> Told {
        let mut told = held(&self.told).clone();
        if let Some(file) = &mut told.file {
            file.repeated = self.pace.repeated.load(Ordering::Relaxed);
        }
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
    content: Arc<Content>,
) -> Result<(), Failure> {
    let source = order.source.clone();
    let mut reel = place.card.reel(&source).because(CannotEncode)?;
    let grid = Grid::new(order.quality.rate);
    // This one says how large they are.
    if first(&mut *reel, Slot(0), &grid, stop, teller)?.is_none() {
        return Ok(());
    }
    let encoding = reel.begin(&order.quality).because(CannotEncode)?;
    // The card holds up everybody while it opens an encoder, and the engine leaves out slots. The file begins
    // after that.
    let opened = grid.slot_at(Ticks::now());
    let Some(first) = first(&mut *reel, opened, &grid, stop, teller)? else {
        return Ok(());
    };
    let binding = Binding {
        track: Track {
            tape: Arc::clone(&place.tape),
            grid,
            delay_ms: order.sound_delay_ms,
        },
        order,
        first,
        folder: Arc::clone(&place.folder),
        teller: teller.clone(),
        pace: Arc::clone(pace),
        content,
    };
    let binder = thread::Builder::new().name("file".into());
    let binder = binder.spawn(move || binding.bind(encoding));
    let binder = binder.because(CannotWrite)?;
    let taken = take(&mut *reel, first, &grid, stop, teller, &pace.repeated);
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

/// Waits for a picture of the slot `from` or a later one. Gives its slot, or nothing when the recording ends before.
fn first(
    reel: &mut dyn Reel,
    from: Slot,
    grid: &Grid,
    stop: &AtomicBool,
    teller: &Teller,
) -> Result<Option<Slot>, Failure> {
    let asked = Instant::now();
    loop {
        let came = reel.next(TURN).because(CannotEncode)?;
        // It may have been asked to end meanwhile. Nobody wants a file with one picture.
        if stop.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let is_late = asked.elapsed() >= PATIENCE;
        if let Some(time) = came {
            let slot = slot_of(grid, time);
            // When only older ones come, the clock was set back.
            if slot >= from || is_late {
                return Ok(Some(slot));
            }
        } else if is_late {
            teller.tell(|told| told.trouble = Some(NoPicture));
        }
    }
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
    repeated: &AtomicU64,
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
            repeated.fetch_add(1, Ordering::Relaxed);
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
    /// Its grid is the one of the pictures.
    track: Track,
    first: Slot,
    folder: Arc<dyn Store>,
    teller: Teller,
    pace: Arc<Pace>,
    content: Arc<Content>,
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
        let grid = &self.track.grid;
        let start = grid.start_ns(self.first);
        let begun = zoned(start).because(CannotWrite)?;
        let head = Head {
            codec: Codec::H265,
            width,
            height,
            rate: self.order.quality.rate,
            sound: Sound::Pcm,
            start_ns: start,
            time_code: Some(TimeCode::of(self.first, &begun, grid).to_string()),
        };
        let source = &self.order.source;
        let begin = || self.folder.begin(start, &ending(source));
        let (file, name) = self.pace.disk.with(begin).because(CannotWrite)?;
        let recorded = Recorded {
            source: source.clone(),
            since: begun.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
            file: name.clone(),
            repeated: 0,
        };
        info!("{source} is recorded to {name}, {:?}", self.order.quality);
        let (later, writing) =
            Later::new(file, Arc::clone(&self.pace.disk)).because(CannotWrite)?;
        let mut film = Film::begin(later, &head, &packet.data).because(CannotWrite)?;
        self.content.begin(Footage {
            source: source.clone(),
            file: name.clone(),
            first: self.first,
            start: begun,
            size: (width, height),
            pictures: 0,
        });
        self.teller.tell(|told| told.file = Some(recorded));

        loop {
            let at = packet.grid_ns - start;
            film.picture(at, packet.key, &packet.data)
                .because(CannotWrite)?;
            film.sound(at, pcm(&self.sound(packet.grid_ns)))
                .because(CannotWrite)?;
            self.content.grow();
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
    fn sound(&self, grid_ns: i64) -> Vec<Frame> {
        let slot = slot_of(&self.track.grid, grid_ns);
        self.track.settle(slot, LATE);
        self.track.of(slot)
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
}
