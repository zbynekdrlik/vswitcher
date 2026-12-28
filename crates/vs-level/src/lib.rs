//! How loud a sound is, for the eyes: [`Bars`] move the same way for the program and for the stream. [`Ear`]
//! listens to a source whose pictures should come with sound, and says so when they come without it.

use std::time::{Duration, Instant};

use vs_api::ChannelLevel;

/// How fast a bar falls, in dB for a second: 20 dB in 1.7 s, as the meters of studios do (IEC 60268-10).
const FALL: f64 = 20.0 / 1.7;
/// How long the highest peak stays.
const HOLD: Duration = Duration::from_millis(1500);
/// Nothing is louder, in dB. A damaged sample would hold a bar at its top for ever.
const MOST: f64 = 40.0;
/// Pictures without sound for this long have none.
const PATIENCE: Duration = Duration::from_secs(1);

/// The left bar and the right one.
#[derive(Clone, Copy, Debug, Default)]
pub struct Bars([Bar; 2]);

impl Bars {
    /// `peaks` are the highest ones in so much time, in dB.
    pub fn rise(&mut self, peaks: [f64; 2], time: Duration) {
        for (bar, peak) in self.0.iter_mut().zip(peaks) {
            bar.rise(peak, time);
        }
    }

    pub fn channels(&self) -> [ChannelLevel; 2] {
        self.0.map(|bar| ChannelLevel {
            peak_db: tenths(bar.peak),
            held_db: tenths(bar.held),
        })
    }
}

/// In dB.
#[derive(Clone, Copy, Debug)]
struct Bar {
    peak: f64,
    held: f64,
    since: Duration,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            peak: ChannelLevel::BOTTOM_DB,
            held: ChannelLevel::BOTTOM_DB,
            since: Duration::ZERO,
        }
    }
}

impl Bar {
    fn rise(&mut self, peak: f64, time: Duration) {
        let fallen = self.peak - FALL * time.as_secs_f64();
        self.peak = peak.max(fallen).clamp(ChannelLevel::BOTTOM_DB, MOST);
        let is_highest = self.peak >= self.held;
        self.since = if is_highest {
            Duration::ZERO
        } else {
            self.since + time
        };
        if is_highest || self.since >= HOLD {
            self.held = self.peak;
        }
    }
}

/// As exactly as a level is told.
pub fn tenths(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// A piece of sound as it comes with pictures: how loud it was, and how long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sound {
    /// Of the first two channels, in dB. One channel alone is heard on both sides.
    peaks: [f64; 2],
    time: Duration,
}

impl Sound {
    /// `samples` are the first one of each channel, then the second one of each. 1 is the loudest. `rate` is how many
    /// of a channel there are in a second.
    pub fn of(rate: u32, channels: u32, samples: &[f32]) -> Self {
        let channels = channels.max(1) as usize;
        let mut peaks = [0f32; 2];
        for frame in samples.chunks(channels) {
            for (peak, sample) in peaks.iter_mut().zip(frame.iter().chain(frame)) {
                *peak = peak.max(sample.abs());
            }
        }
        let long = samples.len() as f64 / channels as f64;
        Self {
            peaks: peaks.map(|peak| 20.0 * f64::from(peak).log10()),
            time: Duration::from_secs_f64(long / f64::from(rate.max(1))),
        }
    }
}

/// What is heard of a source whose pictures come.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hearing {
    Level([ChannelLevel; 2]),
    /// Its pictures come without any sound, not even a silent one.
    Nothing,
}

/// Listens to one source.
#[derive(Debug, Default)]
pub struct Ear {
    bars: Bars,
    /// When there was sound the last time, or when the pictures began.
    sound: Option<Instant>,
    /// When the last picture came.
    picture: Option<Instant>,
}

impl Ear {
    /// A picture came.
    pub fn see(&mut self, now: Instant) {
        self.sound.get_or_insert(now);
        self.picture = Some(now);
    }

    pub fn hear(&mut self, sound: Sound, now: Instant) {
        self.bars.rise(sound.peaks, sound.time);
        self.sound = Some(now);
    }

    /// `None` before the first picture. When nothing at all comes any more, it stays as it was: then the source is away,
    /// and not only its sound.
    pub fn tell(&self) -> Option<Hearing> {
        let quiet = self.picture?.saturating_duration_since(self.sound?);
        Some(if quiet < PATIENCE {
            Hearing::Level(self.bars.channels())
        } else {
            Hearing::Nothing
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_bar_rises_at_once_and_falls_slowly_and_its_peak_stays_a_while() {
        let mut bars = Bars::default();
        let mut after = |peak, time| {
            bars.rise([peak, -30.0], time);
            let [left, _] = bars.channels();
            [left.peak_db, left.held_db]
        };
        let sample = SECOND / 48_000;
        assert_eq!(after(-10.0, sample), [-10.0, -10.0]);
        // 20 dB in 1.7 s.
        assert_eq!(after(-80.0, SECOND), [-21.8, -10.0]);
        assert_eq!(after(-20.0, SECOND / 4), [-20.0, -10.0]);
        assert_eq!(after(-80.0, SECOND / 4), [-22.9, -22.9]);
        // From there it falls with the bar, until the bar rises again.
        assert_eq!(after(-80.0, SECOND / 10), [-24.1, -24.1]);
        assert_eq!(after(-20.0, SECOND / 10), [-20.0, -20.0]);
        assert_eq!(after(-80.0, SECOND / 10), [-21.2, -20.0]);
        assert_eq!(after(f64::NEG_INFINITY, 9 * SECOND), [-60.0, -60.0]);
        // The same peak again stays as long as the first one.
        assert_eq!(after(-10.0, sample), [-10.0, -10.0]);
        assert_eq!(after(-80.0, SECOND)[1], -10.0);
        assert_eq!(after(-10.0, sample), [-10.0, -10.0]);
        assert_eq!(after(-80.0, SECOND)[1], -10.0);
    }

    #[test]
    fn a_damaged_sample_does_not_hold_a_bar_up() {
        let mut bars = Bars::default();
        bars.rise([f64::INFINITY, f64::NAN], SECOND);
        let at = |bars: &Bars| bars.channels().map(|channel| channel.peak_db);
        assert_eq!(at(&bars), [40.0, -60.0]);
        bars.rise([f64::NEG_INFINITY; 2], 9 * SECOND);
        assert_eq!(at(&bars), [-60.0, -60.0]);
    }

    #[test]
    fn the_first_two_channels_are_heard_and_one_alone_on_both_sides() {
        let peaks = |channels, samples: &[f32]| Sound::of(48_000, channels, samples).peaks;
        let stereo = [0.1, 0.01, -1.0, 0.001];
        assert_eq!(peaks(2, &stereo).map(tenths), [0.0, -40.0]);
        assert_eq!(peaks(1, &[0.01, -0.1]).map(tenths), [-20.0; 2]);
        let four = [0.1, 0.0, 1.0, 1.0, 0.0, 0.01, 1.0, 1.0];
        assert_eq!(peaks(4, &four).map(tenths), [-20.0, -40.0]);
        assert_eq!(peaks(2, &[0.0; 4]), [f64::NEG_INFINITY; 2]);
        assert_eq!(peaks(0, &[1.0]), [0.0; 2], "nonsense is no failure");
    }

    #[test]
    fn a_piece_of_sound_is_as_long_as_its_samples() {
        assert_eq!(Sound::of(48_000, 2, &[0.0; 960]).time, SECOND / 100);
        assert_eq!(Sound::of(44_100, 1, &[0.0; 441]).time, SECOND / 100);
        assert_eq!(Sound::of(0, 0, &[0.0; 3]).time, 3 * SECOND, "nonsense");
    }

    #[test]
    fn a_source_is_heard_until_a_second_of_its_pictures_has_no_sound() {
        let silent = ChannelLevel {
            peak_db: -60.0,
            held_db: -60.0,
        };
        let loud = ChannelLevel {
            peak_db: -20.0,
            held_db: -20.0,
        };
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let sound = Sound::of(48_000, 2, &[0.1, 0.0]);
        let mut ear = Ear::default();
        ear.hear(sound, at(0));
        assert_eq!(ear.tell(), None, "sound alone is no source");

        // Its first picture can come before its sound.
        let mut ear = Ear::default();
        ear.see(at(0));
        ear.see(at(999));
        assert_eq!(ear.tell(), Some(Hearing::Level([silent; 2])));
        ear.see(at(1000));
        assert_eq!(ear.tell(), Some(Hearing::Nothing));

        ear.hear(sound, at(1500));
        let level = Some(Hearing::Level([loud, silent]));
        assert_eq!(ear.tell(), level);
        // Without a picture it is not known whether the sound alone is away.
        ear.see(at(2499));
        assert_eq!(ear.tell(), level);
        ear.see(at(2500));
        assert_eq!(ear.tell(), Some(Hearing::Nothing));
    }
}
