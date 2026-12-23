//! How loud the sound of the program is, for the operator's eyes.

use std::io;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::Duration;

use ebur128::{EbuR128, Mode};
use tracing::error;
use vs_api::{ChannelLevel, Level};

use crate::tape::{Frame, SAMPLES, Tape};

/// As often as the multiview is drawn.
const EVERY: Duration = Duration::from_millis(33);
/// How fast a bar falls, in dB for a sample: 20 dB in 1.7 s, as the meters of studios do (IEC 60268-10).
const FALL: f64 = 20.0 / 1.7 / SAMPLES as f64;
/// For how many samples the highest peak stays.
const HOLD: usize = SAMPLES as usize * 3 / 2;
/// Under it R 128 takes everything for silence, in LUFS.
const SILENCE: f64 = -70.0;

/// Tells how loud the tape is, on a thread of its own, until it is dropped.
pub(crate) struct Watching {
    /// Says nothing, only ends.
    _ends: Sender<()>,
}

impl Watching {
    /// `tell` gets the newest level as long as sound comes.
    pub fn start(tape: Arc<Tape>, tell: impl Fn(Level) + Send + 'static) -> io::Result<Self> {
        let (ends, end) = channel();
        thread::Builder::new()
            .name("meter".into())
            .spawn(move || watch(&tape, &tell, &end))?;
        Ok(Self { _ends: ends })
    }
}

fn watch(tape: &Tape, tell: &impl Fn(Level), end: &Receiver<()>) {
    let mut meter = match Meter::new() {
        Ok(meter) => meter,
        Err(why) => return error!("there is no meter of the sound: {why}"),
    };
    let mut at = 0;
    while end.recv_timeout(EVERY) == Err(RecvTimeoutError::Timeout) {
        let (frames, next) = tape.since(at);
        at = next;
        if !frames.is_empty() {
            tell(meter.hear(&frames));
        }
    }
}

struct Meter {
    loudness: EbuR128,
    bars: [Bar; 2],
}

impl Meter {
    fn new() -> Result<Self, ebur128::Error> {
        Ok(Self {
            loudness: EbuR128::new(2, SAMPLES, Mode::S | Mode::TRUE_PEAK)?,
            bars: [Bar::default(); 2],
        })
    }

    /// The level after these frames, which follow the ones before.
    fn hear(&mut self, frames: &[Frame]) -> Level {
        let of_two = "a meter of two channels that was asked for this";
        (self.loudness.add_frames_f32(frames.as_flattened())).expect(of_two);
        for (channel, bar) in (0..).zip(&mut self.bars) {
            let peak = self.loudness.prev_true_peak(channel).expect(of_two);
            bar.rise(20.0 * peak.log10(), frames.len());
        }
        let lufs = self.loudness.loudness_shortterm().expect(of_two);
        Level {
            channels: self.bars.map(|bar| ChannelLevel {
                peak_db: tenths(bar.peak),
                held_db: tenths(bar.held),
            }),
            lufs: (lufs >= SILENCE).then(|| tenths(lufs)),
        }
    }
}

/// The bar of a channel, in dB.
#[derive(Clone, Copy)]
struct Bar {
    peak: f64,
    held: f64,
    /// For how many samples.
    since: usize,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            peak: ChannelLevel::BOTTOM_DB,
            held: ChannelLevel::BOTTOM_DB,
            since: 0,
        }
    }
}

impl Bar {
    /// `peak` is the highest one in so many samples.
    fn rise(&mut self, peak: f64, samples: usize) {
        let fallen = self.peak - FALL * samples as f64;
        self.peak = peak.max(fallen).max(ChannelLevel::BOTTOM_DB);
        let is_highest = self.peak >= self.held;
        self.since = if is_highest { 0 } else { self.since + samples };
        if is_highest || self.since >= HOLD {
            self.held = self.peak;
        }
    }
}

fn tenths(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::time::Instant;

    use super::*;

    const TENTH: usize = SAMPLES as usize / 10;

    /// So many samples of a tone of 1 kHz with this peak on both sides.
    fn tone(db: f32, samples: usize) -> Vec<Frame> {
        let peak = 10f32.powf(db / 20.0);
        let wave = |n: usize| peak * (TAU * (n % 48) as f32 / 48.0).sin();
        (0..samples).map(|n| [wave(n); 2]).collect()
    }

    fn near(is: f64, wanted: f64) -> bool {
        (is - wanted).abs() <= 0.15
    }

    /// The first two measurements of EBU Tech 3341.
    #[test]
    fn a_tone_is_as_loud_as_the_norm_says() {
        for db in [-23.0, -33.0] {
            let mut meter = Meter::new().unwrap();
            let level = (0..50)
                .map(|_| meter.hear(&tone(db, TENTH)))
                .last()
                .unwrap();
            assert!(near(level.lufs.unwrap(), db.into()), "{level:?}");
            for channel in level.channels {
                assert!(near(channel.peak_db, db.into()), "{level:?}");
                assert!(near(channel.held_db, db.into()), "{level:?}");
            }
        }
    }

    #[test]
    fn each_side_has_its_own_bar() {
        let mut meter = Meter::new().unwrap();
        let left: Vec<_> = tone(-6.0, TENTH).iter().map(|f| [f[0], 0.0]).collect();
        let level = meter.hear(&left);
        assert!(near(level.channels[0].peak_db, -6.0), "{level:?}");
        assert_eq!(level.channels[1].peak_db, ChannelLevel::BOTTOM_DB);
    }

    #[test]
    fn silence_has_no_loudness() {
        let mut meter = Meter::new().unwrap();
        let level = (0..40).map(|_| meter.hear(&[[0.0; 2]; TENTH])).last();
        let bottom = ChannelLevel {
            peak_db: ChannelLevel::BOTTOM_DB,
            held_db: ChannelLevel::BOTTOM_DB,
        };
        let silent = Level {
            channels: [bottom; 2],
            lufs: None,
        };
        assert_eq!(level, Some(silent));
    }

    #[test]
    fn a_bar_rises_at_once_and_falls_slowly_and_its_peak_stays_a_while() {
        let second = SAMPLES as usize;
        let mut bar = Bar::default();
        let mut after = |peak, samples| {
            bar.rise(peak, samples);
            [bar.peak, bar.held].map(tenths)
        };
        assert_eq!(after(-10.0, 1), [-10.0, -10.0]);
        // 20 dB in 1.7 s.
        assert_eq!(after(-80.0, second), [-21.8, -10.0]);
        assert_eq!(after(-20.0, second / 4), [-20.0, -10.0]);
        assert_eq!(after(-80.0, second / 4), [-22.9, -22.9]);
        // From there it falls with the bar, until the bar rises again.
        assert_eq!(after(-80.0, second / 10), [-24.1, -24.1]);
        assert_eq!(after(-20.0, second / 10), [-20.0, -20.0]);
        assert_eq!(after(-80.0, second / 10), [-21.2, -20.0]);
        assert_eq!(after(f64::NEG_INFINITY, 9 * second), [-60.0, -60.0]);
        // The same peak again stays as long as the first one.
        assert_eq!(after(-10.0, 1), [-10.0, -10.0]);
        assert_eq!(after(-80.0, second)[1], -10.0);
        assert_eq!(after(-10.0, 1), [-10.0, -10.0]);
        assert_eq!(after(-80.0, second)[1], -10.0);
    }

    #[test]
    fn it_tells_only_while_sound_comes() {
        let tape = Arc::new(Tape::default());
        let (tell, told) = channel();
        let watching = Watching::start(Arc::clone(&tape), move |level| {
            // Nobody listens any more when the test is over.
            let _ = tell.send(level);
        });
        let watching = watching.unwrap();
        let quiet = 5 * EVERY;
        assert!(told.recv_timeout(quiet).is_err(), "nothing on the tape");

        let mut at = 4_000_000_000;
        let start = Instant::now();
        let level = loop {
            tape.write(at, &tone(-12.0, 480));
            at += 480;
            if let Ok(level) = told.recv_timeout(EVERY) {
                break level;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "it says nothing");
        };
        assert!(near(level.channels[1].peak_db, -12.0), "{level:?}");

        while told.recv_timeout(quiet).is_ok() {
            assert!(start.elapsed() < Duration::from_secs(20), "it goes on");
        }
        drop(watching);
        assert!(told.recv_timeout(Duration::from_secs(20)).is_err());
        assert_eq!(Arc::strong_count(&tape), 1, "the thread has ended");
    }
}
