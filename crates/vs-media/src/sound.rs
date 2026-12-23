//! The sound of the program: a Dante device of its own, whose two channels go to the tape.

use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, ensure};
use dlink::bridge::{Fifo, RxPull};
use dlink::{Block, Clock, Config, HostError, Kept, Link, Map, Place, Process, slots};
use dstack_resample::{Converter, Fixed};
use tracing::{info, warn};
use vs_api::{Signal, SoundCounts};

use crate::tape::{self, Frame, SAMPLES, Tape};
use crate::track::now_ns;
use crate::{Ears, held};

/// Of the latency of the device: what the network may take, and the room for this computer. Together they are the
/// 15 ms after which OBS heard the sound on the strih, and the usual delay of the sound comes from there.
const NETWORK: Duration = Duration::from_millis(1);
const BUFFER: Duration = Duration::from_millis(14);
/// How often the sound is taken from the device. On a busy computer it is later, and then the device gives all that
/// waits: up to 0.34 s (dstack#660). The outputs over NDI and the recordings wait for it (`track.rs`).
const TURN: Duration = Duration::from_millis(5);
/// How many samples of the network fit between the device and the tape: as many as it can give at once.
const ROOM: usize = 32_768;
/// How many of them are converted at once.
const PIECE: usize = 64;
/// Sound goes on where the last one ended as long as its time is no more than so many samples (2 ms) away.
const NEAR: u64 = SAMPLES as u64 / 500;
/// How many flows a device of dlink can have. For one that it does not have it counts 0.
const FLOWS: usize = 32;
/// A channel that brings nothing for so long is lost.
const SILENCE: Duration = Duration::from_secs(2);
/// When nothing at all happens in the device for so long, no sound comes, and the device does not count that.
const STILL: Duration = Duration::from_secs(1);

pub struct Setup {
    /// The name of the device in the Dante network. It belongs to dcontroller, and so do the labels.
    pub name: String,
    /// Left and right.
    pub labels: [String; 2],
    /// The network interface that faces Dante.
    pub interface: String,
    /// The rate of the Dante network.
    pub network_rate: u32,
    /// Which of the Dante devices on this computer it is, counted from 0. Each has ports of its own.
    pub slot: u16,
    /// Where the device keeps what is set over the network, such as where its sound comes from.
    pub state: PathBuf,
}

/// The Dante device. It starts again by itself, also when its network comes only later.
pub struct Dante {
    kept: Kept,
    watch: Watch,
    counted: Sum,
    still: Still,
    /// The rate of the Dante network.
    rate: u32,
    /// How often the sound did not go on where it ended.
    jumps: Arc<AtomicU64>,
}

/// What takes the sound out of the device, while there is one.
type Taker = Mutex<Option<(RxPull, Stylus)>>;

impl Dante {
    pub fn start(setup: Setup, tape: Arc<Tape>) -> anyhow::Result<Self> {
        let place = Place::Iface(setup.interface.clone());
        let config = config(setup);
        Self::keep(config, place, Clock::Linked, Arc::default(), tape)
    }

    fn keep(
        config: Config,
        place: Place,
        clock: Clock,
        taker: Arc<Taker>,
        tape: Arc<Tape>,
    ) -> anyhow::Result<Self> {
        let problems = config.device().err();
        ensure!(problems.is_none(), "the Dante device: {problems:?}");
        let rate = config.device_rate();
        let jumps = Arc::<AtomicU64>::default();
        Stylus::new(rate, Arc::clone(&jumps))?;
        thread::Builder::new().name("tape".into()).spawn({
            let taker = Arc::downgrade(&taker);
            move || record(&taker, &tape)
        })?;
        let counter = Arc::clone(&jumps);
        let kept = Kept::spawn(place, move |place| {
            // The one before may still hold the ports.
            *held(&taker) = None;
            let stylus = Stylus::new(rate, Arc::clone(&counter));
            let stylus = stylus.map_err(|why| HostError::Setup(why.to_string()))?;
            let map = Map {
                rx: vec![0, 1],
                tx: Vec::new(),
            };
            let fifo = Arc::clone(&stylus.fifo);
            let (link, pull) = Link::start_pulling_on(&config, place, map, Idle, fifo, clock)?;
            *held(&taker) = Some((pull, stylus));
            Ok(link)
        });
        Ok(Self {
            kept: kept.context("the Dante device")?,
            watch: Watch::default(),
            counted: Sum::default(),
            still: Still::default(),
            rate,
            jumps,
        })
    }
}

fn config(setup: Setup) -> Config {
    let (ports, process) = slots::slot(setup.slot);
    Config::new(setup.name, setup.state)
        .rx(setup.labels)
        .sample_rate(SAMPLES)
        .network_rate(setup.network_rate)
        .network_latency_ns(NETWORK.as_nanos() as u64)
        .receive_buffer_ns(BUFFER.as_nanos() as u64)
        .ports(ports)
        .process_id(process)
        .product("newlevel", "vswitcher")
}

impl Ears for Dante {
    fn signal(&mut self) -> Signal {
        let written = self.kept.with(|link| {
            let channels = link.rx_channels();
            channels.iter().map(|channel| channel.written).collect()
        });
        self.watch.look(written.unwrap_or_default(), Instant::now())
    }

    fn counts(&mut self) -> Option<SoundCounts> {
        let now = self.kept.with(counts);
        let still = (self.still).look(now.map_or(0, |(_, passed)| passed), Instant::now());
        if let Some((now, _)) = now {
            self.counted.add(now);
        }
        let all = self.counted.all();
        Some(SoundCounts {
            lost: lost(all.lost, self.rate, still),
            underruns: self.jumps.load(Ordering::Relaxed),
            ..all
        })
    }
}

/// The samples of ours that were not there: those that the device counted at the `rate` of the network, and all of
/// the time in which it was `still`.
fn lost(counted: u64, rate: u32, still: Duration) -> u64 {
    let samples = u64::from(SAMPLES);
    let still = still.as_millis() as u64 * samples / 1000;
    (counted * samples).div_ceil(u64::from(rate)) + still
}

/// What a device counted since it started, in samples of the network, and how many samples passed on the side that
/// has the fewest, with sound or without.
fn counts(link: &Link) -> (SoundCounts, u64) {
    let rx = &link.media().rx;
    let flows: Vec<_> = (0..FLOWS).map(|flow| rx.lane(flow)).collect();
    let sides = rx.rings().iter().map(|side| side.counters());
    let (lost, passed) = of_sides(sides.map(|side| (side.written, side.holes)));
    let counts = SoundCounts {
        packets: flows.iter().map(|flow| flow.packets).sum(),
        lost,
        gaps: flows.iter().map(|flow| flow.gaps).sum(),
        underruns: 0,
    };
    (counts, passed)
}

/// How many samples are missing, and how many passed on the side that has the fewest, from the written and the
/// missing ones of each side. Both sides come in the same packets, so what is missing is not counted twice.
fn of_sides(sides: impl Iterator<Item = (u64, u64)>) -> (u64, u64) {
    let each = sides.map(|(written, holes)| (holes, written + holes));
    let both = each.reduce(|one, other| (one.0.max(other.0), one.1.min(other.1)));
    both.unwrap_or_default()
}

/// The time in which nothing at all came, since the first sound. The device counts what is missing only between
/// what comes, and for two seconds after it: then it asks for the sound anew. While it starts again it is not there.
#[derive(Default)]
struct Still {
    /// How much had passed, and when that was so first.
    last: Option<(u64, Instant)>,
    /// The time of all that is over, and of the one that goes on.
    over: Duration,
    lasts: Duration,
}

impl Still {
    /// `passed` is 0 without a device.
    fn look(&mut self, passed: u64, now: Instant) -> Duration {
        let since = |then: Instant| now.duration_since(then);
        match self.last {
            Some((before, then)) if passed == 0 || passed == before => {
                if since(then) >= STILL {
                    self.lasts = since(then);
                }
            }
            None if passed == 0 => {}
            _ => {
                self.over += std::mem::take(&mut self.lasts);
                self.last = Some((passed, now));
            }
        }
        self.over + self.lasts
    }
}

/// The counts of all devices, one after another. Each of them counts from 0.
#[derive(Default)]
struct Sum {
    before: SoundCounts,
    now: SoundCounts,
}

impl Sum {
    fn add(&mut self, now: SoundCounts) {
        if now.packets < self.now.packets {
            self.before = self.all();
            self.before.gaps += 1;
        }
        self.now = now;
    }

    fn all(&self) -> SoundCounts {
        let (before, now) = (self.before, self.now);
        SoundCounts {
            packets: before.packets + now.packets,
            lost: before.lost + now.lost,
            gaps: before.gaps + now.gaps,
            underruns: 0,
        }
    }
}

/// Whether the counts of all channels go up.
#[derive(Default)]
struct Watch {
    /// The counts, and when all of them had gone up.
    last: Option<(Vec<u64>, Instant)>,
    comes: bool,
}

impl Watch {
    fn look(&mut self, written: Vec<u64>, now: Instant) -> Signal {
        let (counts, since) = self.last.get_or_insert_with(|| (written.clone(), now));
        let mut pairs = written.iter().zip(&*counts);
        if !written.is_empty() && written.len() == counts.len() && pairs.all(|(n, m)| n > m) {
            self.comes = true;
            self.last = Some((written, now));
        } else if now.duration_since(*since) >= SILENCE {
            self.comes = false;
            // A device that began anew counts from 0.
            *counts = written;
        }
        match self.comes {
            true => Signal::Ok,
            false => Signal::Lost,
        }
    }
}

/// The device's own thread has nothing to do. It wakes late on a busy computer, and the sound does not wait for it.
struct Idle;

impl Process for Idle {
    fn process(&mut self, _: &mut Block<'_>) {}
}

/// Takes the sound from the device to the tape until there is no device any more.
fn record(taker: &Weak<Taker>, tape: &Tape) {
    while let Some(taker) = taker.upgrade() {
        if let Some((pull, stylus)) = &mut *held(&taker) {
            // It gives what is to be heard until now. The computer can hold up this thread before it looks at
            // its clock, and after it.
            let before = now_ns();
            pull.pull();
            stylus.write(tape, before..=now_ns());
        }
        drop(taker);
        thread::sleep(TURN);
    }
}

/// Writes the samples of the network to the tape.
struct Stylus {
    /// What came and is not on the tape yet.
    fifo: Arc<Fifo>,
    converter: Converter,
    needle: Needle,
    /// One piece before the converter and after it: all of the left side, and then all of the right one.
    network: Vec<f64>,
    ours: Vec<f64>,
}

impl Stylus {
    /// For a network with so many samples in a second. It counts how often the sound jumps.
    fn new(rate: u32, jumps: Arc<AtomicU64>) -> anyhow::Result<Self> {
        let converter = Converter::new(rate, SAMPLES, 2, PIECE, Fixed::Input);
        let converter = converter.map_err(|why| anyhow!("the sound of the network: {why}"))?;
        Ok(Self {
            fifo: Arc::new(Fifo::new(2, ROOM)),
            needle: Needle { next: None, jumps },
            network: vec![0.0; 2 * PIECE],
            ours: vec![0.0; 2 * converter.output_frames_max()],
            converter,
        })
    }

    /// Writes what came. The last sample of it was to be heard at a time between these two.
    fn write(&mut self, tape: &Tape, now: RangeInclusive<i64>) {
        let room = self.ours.len() / 2;
        let mut frames = Vec::new();
        while self.fifo.pop_planar(&mut self.network, PIECE) {
            let made = (self.converter).process(&self.network, PIECE, &mut self.ours, room);
            let (_, count) = made.expect("the buffers are as long as it wants them");
            let (left, right) = self.ours.split_at(room);
            let both = left.iter().zip(right).take(count);
            frames.extend(both.map(|(left, right)| [*left as f32, *right as f32]));
        }
        // The converter is a little behind, and what does not fill a piece waits for the next time.
        let waits = self.fifo.len() as f64 * self.converter.ratio();
        let behind = (self.converter.delay_frames() + frames.len()) as u64 + waits as u64;
        let start = |ns| tape::place(ns).saturating_sub(behind);
        self.needle
            .write(tape, start(*now.start())..=start(*now.end()), &frames);
    }
}

/// Where the sound goes on.
#[derive(Default)]
struct Needle {
    next: Option<u64>,
    /// How often it did not go on where the last one ended.
    jumps: Arc<AtomicU64>,
}

impl Needle {
    /// Writes sound that begins between two places. Consecutive sound stays in one piece, although each time is
    /// a little off.
    fn write(&mut self, tape: &Tape, begins: RangeInclusive<u64>, frames: &[Frame]) {
        if frames.is_empty() {
            return;
        }
        let first = *begins.start();
        let near = first.saturating_sub(NEAR)..=begins.end() + NEAR;
        let at = match self.next {
            Some(next) if near.contains(&next) => next,
            Some(next) => {
                warn!("the sound jumps by {} samples", first as i64 - next as i64);
                self.jumps.fetch_add(1, Ordering::Relaxed);
                first
            }
            None => {
                info!("the sound comes");
                first
            }
        };
        tape.write(at, frames);
        self.next = Some(at + frames.len() as u64);
    }
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::net::Ipv4Addr;

    use super::*;

    const SECOND: i64 = 1_000_000_000;

    /// A second of the day that is far from the beginning of the tape.
    const NOON: i64 = 43_200 * SECOND;

    #[test]
    fn sound_goes_to_the_tape_by_the_time_of_its_last_sample() {
        for rate in [96_000, 48_000] {
            let tape = Tape::default();
            let mut stylus = Stylus::new(rate, Arc::default()).unwrap();
            // Silence, and then a step. It comes in pieces that fit nothing.
            let step = rate as usize / 2 + 7;
            let mut sent = 0;
            while sent < rate as usize {
                let count = (rate as usize - sent).min(777);
                let level = |n: usize| if n < step { 0.0 } else { 0.5 };
                let sides = [1.0, -1.0];
                let fifo = Arc::clone(&stylus.fifo);
                let took = fifo.push_with(count, |n, side| level(sent + n) * sides[side]);
                assert_eq!(took, count);
                sent += count;
                let now = NOON + sent as i64 * SECOND / i64::from(rate);
                stylus.write(&tape, now..=now);
            }
            let place = tape::place(NOON) + step as u64 * u64::from(SAMPLES) / u64::from(rate);
            let heard = tape.read(place - 200, 400);
            let rises = heard.iter().position(|frame| frame[0] >= 0.25).unwrap();
            assert!(rises.abs_diff(200) <= 2, "{rate}: {rises}");
            let near = |frame: &Frame, level: f32| {
                (frame[0] - level).abs() < 1e-3 && (frame[1] + level).abs() < 1e-3
            };
            assert!(heard[..100].iter().all(|frame| near(frame, 0.0)), "{rate}");
            assert!(heard[300..].iter().all(|frame| near(frame, 0.5)), "{rate}");
        }
    }

    #[test]
    fn sound_stays_in_one_piece_until_its_time_is_far_off() {
        let tape = Tape::default();
        let mut needle = Needle::default();
        let one = [[1.0, 1.0]; 48];
        let ms = |n: u64| 48_000_000 + n * 48;
        needle.write(&tape, ms(0)..=ms(9), &[]);
        assert_eq!(needle.next, None, "nothing came yet");
        needle.write(&tape, ms(0)..=ms(9), &one);
        assert_eq!(needle.next, Some(ms(1)));
        needle.write(&tape, ms(3)..=ms(4), &one);
        assert_eq!(needle.next, Some(ms(2)), "2 ms too early");
        needle.write(&tape, 0..=0, &[]);
        needle.write(&tape, ms(0)..=ms(0), &one);
        assert_eq!(needle.next, Some(ms(3)), "2 ms too late");
        // The computer held it up, so nobody knows the time so well.
        needle.write(&tape, ms(0)..=ms(1), &one);
        assert_eq!(needle.next, Some(ms(4)));
        assert_eq!(needle.jumps.load(Ordering::Relaxed), 0);
        needle.write(&tape, ms(6) + 1..=ms(20), &one);
        assert_eq!(needle.next, Some(ms(7) + 1), "one sample more");
        needle.write(&tape, ms(4)..=ms(5), &one);
        assert_eq!(needle.next, Some(ms(5)), "one sample less");
        assert_eq!(needle.jumps.load(Ordering::Relaxed), 2);
        let heard = tape.read(ms(3), 240);
        assert_eq!(heard[95], [1.0; 2]);
        assert_eq!([heard[96], heard[144]], [[0.0; 2]; 2]);
        assert_eq!(heard[145], [1.0; 2]);
    }

    /// Two levels, one on each side.
    struct Levels;

    impl Process for Levels {
        fn process(&mut self, block: &mut Block<'_>) {
            block.output(0).fill(0.5);
            block.output(1).fill(-0.25);
        }
    }

    /// Two slots after those of the real devices, and what keeps them for this run: the same test can run beside it.
    fn free_pair() -> (u16, File) {
        let take = |pair: u16| {
            let name = format!("vswitcher-dante-{pair}.lock");
            let lock = File::create(std::env::temp_dir().join(name)).ok()?;
            let is_free = |slot| slots::binds(Ipv4Addr::LOCALHOST, &slots::slot(slot).0);
            let is_ours = lock.try_lock().is_ok() && is_free(pair) && is_free(pair + 1);
            is_ours.then_some((pair, lock))
        };
        let mut pairs = (16..32).step_by(2);
        pairs.find_map(take).expect("no two slots are free")
    }

    /// Two real devices of this computer hear each other. Whoever takes the sound is held up as on a computer
    /// with too much work.
    #[test]
    fn a_thread_that_comes_late_loses_no_sound() {
        let dir = tempfile::tempdir().unwrap();
        let (pair, _lock) = free_pair();
        let config = |name: &str, slot| {
            let (ports, process) = slots::slot(slot);
            Config::new(name, dir.path().join(name))
                .network_rate(96_000)
                .ports(ports)
                .process_id(process)
        };
        let sends = format!("vswitcher-sends-{pair}");
        let hears = config(&format!("vswitcher-hears-{pair}"), pair + 1).rx(["L", "R"]);
        let hears = hears.sample_rate(SAMPLES);
        let hears = hears.subscribe(1, "L", &sends);
        let hears = hears.subscribe(2, "R", &sends);
        let sends = config(&sends, pair).tx(["L", "R"]);
        let sends = sends.sample_rate(96_000).work_margin_ns(12_000_000);
        let map = Map {
            rx: Vec::new(),
            tx: vec![0, 1],
        };
        let place = Place::Ip(Ipv4Addr::LOCALHOST);
        let sender = Link::start_on(&sends, &place, map, Levels, Clock::System).unwrap();

        let tape = Arc::new(Tape::default());
        let taker = Arc::new(Taker::default());
        let dante = Dante::keep(
            hears,
            place,
            Clock::System,
            Arc::clone(&taker),
            Arc::clone(&tape),
        );
        let mut dante = dante.unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while dante.signal() != Signal::Ok {
            assert!(Instant::now() < end, "no sound comes");
            thread::sleep(Duration::from_millis(20));
        }
        // The other device can be held up too, and then there is a hole in what it sends. One second without
        // one is enough: whoever loses sound when it is late never has one.
        loop {
            let start = tape::place(now_ns());
            for _ in 0..4 {
                let late = held(&taker);
                thread::sleep(Duration::from_millis(100));
                drop(late);
                thread::sleep(Duration::from_millis(150));
            }
            thread::sleep(Duration::from_millis(200));
            let heard = tape.read(start, SAMPLES as usize);
            let is_whole =
                |frame: &Frame| (frame[0] - 0.5).abs() < 1e-3 && (frame[1] + 0.25).abs() < 1e-3;
            let holes = heard.iter().filter(|frame| !is_whole(frame)).count();
            if holes == 0 {
                break;
            }
            assert!(Instant::now() < end, "{holes} samples are missing");
        }
        let before = dante.counts().unwrap();
        assert!(before.packets > 1000, "{before:?}");

        // The device keeps 0.34 s.
        let late = held(&taker);
        thread::sleep(Duration::from_millis(600));
        drop(late);
        let end = Instant::now() + Duration::from_secs(5);
        while dante.counts().unwrap().underruns == before.underruns {
            assert!(Instant::now() < end, "it is not told that it was late");
            thread::sleep(Duration::from_millis(20));
        }

        // Two seconds later the device does not count what is missing any more.
        let lost = dante.counts().unwrap().lost;
        let stopped = Instant::now();
        sender.stop();
        loop {
            let now = dante.counts().unwrap().lost - lost;
            let passed = stopped.elapsed();
            // Both sides are in the same time, and not twice.
            assert!(now <= (passed.as_secs() + 2) * u64::from(SAMPLES), "{now}");
            if now > 4 * u64::from(SAMPLES) {
                break;
            }
            assert!(passed.as_secs() < 10, "{now} samples after {passed:?}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_time_without_any_sound_is_lost_too() {
        let start = Instant::now();
        let mut still = Still::default();
        let mut look = |passed, ms| {
            let time = still.look(passed, start + Duration::from_millis(ms));
            time.as_millis()
        };
        assert_eq!([look(0, 0), look(0, 5000)], [0, 0], "nothing came yet");
        assert_eq!([look(50, 6000), look(90, 7500), look(90, 8499)], [0; 3]);
        assert_eq!([look(90, 8500), look(90, 9500)], [1000, 2000]);
        // There is no device, and then a new one, which counts from 0.
        assert_eq!([look(0, 9700), look(0, 10_000)], [2200, 2500]);
        assert_eq!([look(40, 10_500), look(40, 11_499)], [2500, 2500]);
        assert_eq!([look(40, 11_600), look(41, 12_000)], [3600, 3600]);
        assert_eq!(
            [look(0, 12_500), look(5, 12_900)],
            [3600, 3600],
            "too short"
        );
    }

    #[test]
    fn what_is_lost_is_told_in_our_samples() {
        let still = Duration::from_millis;
        assert_eq!(lost(0, 48_000, still(0)), 0);
        assert_eq!(lost(480, 48_000, still(0)), 480);
        assert_eq!(lost(100, 96_000, still(0)), 50);
        // A single one is not nothing.
        assert_eq!(lost(1, 96_000, still(0)), 1);
        assert_eq!(lost(480, 48_000, still(1500)), 72_480);
    }

    #[test]
    fn a_packet_without_both_sides_is_missing_once() {
        let sides = |both: &[(u64, u64)]| of_sides(both.iter().copied());
        assert_eq!(sides(&[]), (0, 0), "there is no device");
        assert_eq!(sides(&[(960, 0), (960, 0)]), (0, 960));
        assert_eq!(sides(&[(912, 48), (912, 48)]), (48, 960));
        // The one that stands still says that nothing comes.
        assert_eq!(sides(&[(960, 0), (400, 48)]), (48, 448));
        assert_eq!(sides(&[(400, 48), (960, 0)]), (48, 448));
    }

    #[test]
    fn a_device_that_began_anew_goes_on_counting() {
        let counts = |packets, lost, gaps| SoundCounts {
            packets,
            lost,
            gaps,
            underruns: 0,
        };
        let mut sum = Sum::default();
        assert_eq!(sum.all(), counts(0, 0, 0));
        sum.add(counts(10, 5, 1));
        sum.add(counts(20, 6, 3));
        sum.add(counts(20, 7, 3));
        assert_eq!(sum.all(), counts(20, 7, 3));
        sum.add(counts(4, 1, 2));
        sum.add(counts(9, 2, 2));
        assert_eq!(sum.all(), counts(29, 9, 6));
        sum.add(counts(1, 1, 1));
        assert_eq!(sum.all(), counts(30, 10, 8));
    }

    #[test]
    fn a_sound_that_stops_is_lost() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut watch = Watch::default();
        assert_eq!(watch.look(vec![], after(0)), Signal::Lost, "no device");
        assert_eq!(watch.look(vec![], after(2000)), Signal::Lost);
        assert_eq!(watch.look(vec![5, 5], after(2100)), Signal::Lost);
        assert_eq!(watch.look(vec![5, 5], after(4100)), Signal::Lost);
        assert_eq!(
            watch.look(vec![9, 5], after(4200)),
            Signal::Lost,
            "one side"
        );
        assert_eq!(watch.look(vec![10, 6], after(4300)), Signal::Ok);
        assert_eq!(watch.look(vec![10, 6], after(4301)), Signal::Ok, "too soon");
        assert_eq!(watch.look(vec![12, 6], after(6299)), Signal::Ok);
        assert_eq!(watch.look(vec![12, 6], after(6300)), Signal::Lost);
        assert_eq!(watch.look(vec![13, 7], after(6400)), Signal::Ok);
        // The device began anew.
        assert_eq!(watch.look(vec![1, 1], after(6500)), Signal::Ok);
        assert_eq!(watch.look(vec![2, 2], after(8400)), Signal::Lost);
        assert_eq!(watch.look(vec![3, 3], after(8500)), Signal::Ok);
    }

    fn setup(name: &str, dir: &tempfile::TempDir) -> Setup {
        Setup {
            name: name.into(),
            labels: ["L".into(), "R".into()],
            interface: "no-such-net".into(),
            network_rate: 96_000,
            slot: 3,
            state: dir.path().join("state.toml"),
        }
    }

    /// The usual delay between the sound and the picture counts with it.
    #[test]
    fn the_sound_is_heard_15_ms_after_it_was_sent() {
        let dir = tempfile::tempdir().unwrap();
        let latency = config(setup("vswitcher-test", &dir)).split().unwrap();
        assert_eq!(latency.latency_ns, 15_000_000);
    }

    #[test]
    fn a_device_waits_for_its_network() {
        let dir = tempfile::tempdir().unwrap();
        let mut dante = Dante::start(setup("vswitcher-test", &dir), Arc::default()).unwrap();
        assert_eq!(dante.signal(), Signal::Lost);
        assert!(dante.kept.stop().is_none(), "nothing ran");
        let bad = Dante::start(setup("no name for Dante", &dir), Arc::default());
        assert!(bad.err().unwrap().to_string().contains("name"));
    }
}
