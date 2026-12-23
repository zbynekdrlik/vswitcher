//! The sound of the program: a Dante device of its own, whose two channels go to the tape.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use dlink::{Block, Config, Kept, Link, Map, Process, slots};
use rtrb::{Consumer, Producer, RingBuffer};
use rustix::time::{ClockId, Timespec, clock_gettime};
use tracing::{info, warn};
use vs_api::Signal;

use crate::Ears;
use crate::tape::{self, Frame, SAMPLES, Tape};

/// Of the latency of the device: what the network may take, and the room for this computer. The same as OBS had
/// on the strih, where both were measured.
const NETWORK: Duration = Duration::from_millis(1);
const BUFFER: Duration = Duration::from_nanos(12_041_666);
/// How many samples travel at once from the device's thread to the one of the tape.
const PIECE: usize = 64;
/// More than a second. The tape's thread wakes every few milliseconds.
const PIECES: usize = 1024;
const TURN: Duration = Duration::from_millis(5);
/// Sound goes on where the last one ended as long as its time is no more than so many samples (2 ms) away.
const NEAR: u64 = SAMPLES as u64 / 500;
/// A channel that brings nothing for so long is lost.
const SILENCE: Duration = Duration::from_secs(2);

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
}

impl Dante {
    pub fn start(setup: Setup, tape: Arc<Tape>) -> anyhow::Result<Self> {
        let (ports, process) = slots::slot(setup.slot);
        let config = Config::new(setup.name, setup.state)
            .rx(setup.labels)
            .sample_rate(SAMPLES)
            .network_rate(setup.network_rate)
            .network_latency_ns(NETWORK.as_nanos() as u64)
            .receive_buffer_ns(BUFFER.as_nanos() as u64)
            .ports(ports)
            .process_id(process)
            .product("newlevel", "vswitcher");
        let problems = config.device().err();
        anyhow::ensure!(problems.is_none(), "the Dante device: {problems:?}");
        let (starts, rings) = channel();
        thread::Builder::new()
            .name("tape".into())
            .spawn(move || record(&rings, &tape))?;
        let place = dlink::Place::Iface(setup.interface);
        let kept = Kept::spawn(place, move |place| {
            let (to, from) = RingBuffer::new(PIECES);
            // The tape's thread ends only after this.
            let _ = starts.send(from);
            let map = Map {
                rx: vec![0, 1],
                tx: Vec::new(),
            };
            Link::start(&config, place, map, Ear(to))
        });
        Ok(Self {
            kept: kept.context("the Dante device")?,
            watch: Watch::default(),
        })
    }
}

impl Ears for Dante {
    fn signal(&mut self) -> Signal {
        let written = self.kept.with(|link| {
            let channels = link.rx_channels();
            channels.iter().map(|channel| channel.written).collect()
        });
        self.watch.look(written.unwrap_or_default(), Instant::now())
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

/// A piece of sound on its way to the tape.
#[derive(Clone, Copy)]
struct Piece {
    /// When it is to be heard, by the clock that is never set, in ns.
    play_at: i64,
    frames: [Frame; PIECE],
    count: usize,
}

/// The device's thread. It must not wait for anything.
struct Ear(Producer<Piece>);

impl Process for Ear {
    fn process(&mut self, block: &mut Block<'_>) {
        // Without a time nobody knows where it belongs. It is so only until the device has its clock.
        let Some(start) = block.play_at() else { return };
        let sides = [0, 1].map(|channel| block.input(channel).chunks(PIECE));
        let [left, right] = sides;
        for (n, (left, right)) in left.zip(right).enumerate() {
            let before = (n * PIECE) as i64 * 1_000_000_000 / i64::from(SAMPLES);
            let mut piece = Piece {
                play_at: start + before,
                frames: [[0.0; 2]; PIECE],
                count: left.len(),
            };
            for (frame, (left, right)) in piece.frames.iter_mut().zip(left.iter().zip(right)) {
                *frame = [*left as f32, *right as f32];
            }
            // When there is no place, the tape's thread hangs. The tape then stays silent there.
            let _ = self.0.push(piece);
        }
    }
}

/// Puts the sound on the tape until there is no device any more. Each start of the device has its own ring.
fn record(starts: &Receiver<Consumer<Piece>>, tape: &Tape) {
    let mut ring = None;
    let mut needle = Needle::default();
    loop {
        match starts.recv_timeout(TURN) {
            Ok(new) => ring = Some(new),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let offset = since_1970();
        while let Some(Ok(piece)) = ring.as_mut().map(Consumer::pop) {
            needle.write(tape, piece.play_at + offset, &piece.frames[..piece.count]);
        }
    }
}

/// Where the sound goes on.
#[derive(Default)]
struct Needle(Option<u64>);

impl Needle {
    /// Consecutive sound stays in one piece, although each time is a little off.
    fn write(&mut self, tape: &Tape, ns: i64, frames: &[Frame]) {
        let meant = tape::place(ns);
        let at = match self.0 {
            Some(next) if next.abs_diff(meant) <= NEAR => next,
            Some(next) => {
                warn!("the sound jumps by {} samples", meant as i64 - next as i64);
                meant
            }
            None => {
                info!("the sound comes");
                meant
            }
        };
        tape.write(at, frames);
        self.0 = Some(at + frames.len() as u64);
    }
}

/// How much the time of the day is ahead of the clock that is never set, in ns.
fn since_1970() -> i64 {
    ns(clock_gettime(ClockId::Realtime)) - ns(clock_gettime(ClockId::Monotonic))
}

fn ns(time: Timespec) -> i64 {
    time.tv_sec * 1_000_000_000 + time.tv_nsec
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: i64 = 1_000_000_000;

    #[test]
    fn the_time_of_the_device_becomes_the_time_of_the_day() {
        let time = Timespec {
            tv_sec: 2,
            tv_nsec: 5,
        };
        assert_eq!(ns(time), 2 * SECOND + 5);
        let heard = ns(clock_gettime(ClockId::Monotonic)) + since_1970();
        let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as i64;
        assert!((now - heard).abs() < SECOND, "{heard} is not {now}");
    }

    #[test]
    fn a_block_goes_to_the_tape_by_its_time() {
        let tape = Arc::new(Tape::default());
        let (starts, rings) = channel();
        let thread = thread::spawn({
            let tape = Arc::clone(&tape);
            move || record(&rings, &tape)
        });
        let (to, from) = RingBuffer::new(PIECES);
        starts.send(from).unwrap();

        // Two pieces and a half in one block, one side after the other.
        let frames = PIECE * 5 / 2;
        let left = (0..frames).map(|n| n as f64 / 1000.0);
        let input: Vec<f64> = left.clone().chain(left.map(|value| -value)).collect();
        // Now, by the clock of the device.
        let start = ns(clock_gettime(ClockId::Monotonic));
        let mut ear = Ear(to);
        ear.process(&mut Block::new(frames, &input, &mut []));
        ear.process(&mut Block::new(frames, &input, &mut []).played_at(start));

        // The offset of the clocks is measured twice, so the place may be the next one.
        let at = tape::place(start + since_1970()) - 2;
        let expected: Vec<Frame> = (0..frames)
            .map(|n| [n as f32 / 1000.0, -(n as f32) / 1000.0])
            .collect();
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let heard = tape.read(at, frames + 4);
            let found = heard.windows(frames).any(|part| part == expected);
            if found {
                break;
            }
            assert!(Instant::now() < end, "it is not there: {heard:?}");
            thread::sleep(Duration::from_millis(5));
        }
        drop(starts);
        thread.join().unwrap();
    }

    #[test]
    fn sound_stays_in_one_piece_until_its_time_is_far_off() {
        let tape = Tape::default();
        let mut needle = Needle::default();
        let one = [[1.0, 1.0]; 48];
        let ms = |n: i64| 1000 * SECOND + n * 1_000_000;
        needle.write(&tape, ms(0), &one);
        assert_eq!(needle.0, Some(48_000_048));
        needle.write(&tape, ms(3), &one);
        assert_eq!(needle.0, Some(48_000_096), "2 ms too late");
        needle.write(&tape, ms(0), &one);
        assert_eq!(needle.0, Some(48_000_144), "2 ms too early");
        needle.write(&tape, ms(5) + 21_000, &one);
        assert_eq!(needle.0, Some(48_000_289), "one sample more");
        let heard = tape.read(48_000_143, 100);
        let silent = heard.iter().position(|frame| *frame == [0.0; 2]);
        assert_eq!(silent, Some(1));
        assert_eq!(heard[97], [0.0; 2]);
        assert_eq!(heard[98], [1.0; 2]);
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

    #[test]
    fn a_device_waits_for_its_network() {
        let dir = tempfile::tempdir().unwrap();
        let setup = |name: &str| Setup {
            name: name.into(),
            labels: ["L".into(), "R".into()],
            interface: "no-such-net".into(),
            network_rate: 96_000,
            slot: 3,
            state: dir.path().join("state.toml"),
        };
        let mut dante = Dante::start(setup("vswitcher-test"), Arc::default()).unwrap();
        assert_eq!(dante.signal(), Signal::Lost);
        assert!(dante.kept.stop().is_none(), "nothing ran");
        let bad = Dante::start(setup("no name for Dante"), Arc::default());
        assert!(bad.err().unwrap().to_string().contains("name"));
    }
}
