//! Whether vswitcher keeps up: what the thread of the program knows of it, second by second.

use std::collections::VecDeque;
use std::time::Duration;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use vs_api::{CameraReserve, Computer, Performance, Reception, Second, SourceId, Stream};

use crate::quality::{Grade, Measure, Volume};

/// So many seconds of the program are told.
const MINUTE: usize = 60;
/// The lost pictures of a camera are counted over so many seconds.
const HOUR: usize = 3600;
/// The reserve of a camera is the shortest of so many seconds. After so many without a picture it is off, and
/// what it loses in the first ones after that is no fault: vswitcher begins to listen in the middle of a picture.
const LATELY: usize = 10;

/// Collects it. Every slot is told, and once a second the cameras and the end of the second.
pub(crate) struct Pace {
    slot_ms: f64,
    zone: TimeZone,
    /// The one that is not over.
    second: Second,
    seconds: VecDeque<Second>,
    missed: u64,
    missed_at: Option<Timestamp>,
    cameras: Vec<Lately>,
    /// Where the program goes.
    target: String,
    /// How many times its link was replaced.
    renewed: u64,
    stream: Grade,
}

impl Pace {
    /// `slot` is how long a picture may take. The cameras have the time from the capture to the mix.
    pub fn new(
        slot: Duration,
        cameras: impl IntoIterator<Item = (SourceId, Duration)>,
        target: String,
    ) -> Self {
        let lately = |(camera, latency)| Lately::new(camera, latency);
        Self {
            slot_ms: ms(slot),
            zone: TimeZone::system(),
            second: Second::default(),
            seconds: VecDeque::with_capacity(MINUTE + 1),
            missed: 0,
            missed_at: None,
            cameras: cameras.into_iter().map(lately).collect(),
            target,
            renewed: 0,
            stream: Grade::default(),
        }
    }

    /// A picture took so long, and so many before it were not made in their time. Perhaps it was not made itself.
    pub fn slot(&mut self, missed: u64, is_made: bool, work: Duration, now: Timestamp) {
        let missed = missed + u64::from(!is_made);
        self.second.longest_ms = self.second.longest_ms.max(ms(work));
        self.second.missed += missed;
        self.missed += missed;
        if missed > 0 {
            self.missed_at = Some(now);
        }
    }

    /// What came from a camera in this second: the age of its oldest picture when it was ready, and what is counted
    /// since the start. The cameras are numbered as they were given.
    pub fn camera(
        &mut self,
        number: usize,
        oldest: Option<Duration>,
        reception: &Reception,
        volume: Option<Volume>,
    ) {
        if let Some(camera) = self.cameras.get_mut(number) {
            camera.second(oldest, not_whole(reception));
            let bits = volume.and_then(|volume| camera.measure.second(volume));
            camera.grade.second(bits);
        }
    }

    /// In how many bits a pixel the program went out in this second, if somebody took it, and how many times its
    /// link was replaced since the start.
    pub fn stream(&mut self, renewed: u64, bits: Option<u32>) {
        if renewed != self.renewed {
            self.renewed = renewed;
            self.stream.anew();
        }
        self.stream.second(bits);
    }

    /// The second is over.
    pub fn told(&mut self, computer: Computer) -> Performance {
        self.seconds.push_back(std::mem::take(&mut self.second));
        if self.seconds.len() > MINUTE {
            self.seconds.pop_front();
        }
        Performance {
            slot_ms: self.slot_ms,
            seconds: self.seconds.iter().copied().collect(),
            missed: self.missed,
            missed_at: self.missed_at.map(|at| {
                let at = at.to_zoned_datetime(self.zone.clone());
                at.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
            }),
            cameras: self.cameras.iter().map(Lately::told).collect(),
            stream: Some(Stream {
                address: self.target.clone(),
                quality: self.stream.told(),
            }),
            computer,
        }
    }
}

/// With one place after the point, which is enough for people.
fn ms(time: Duration) -> f64 {
    (time.as_secs_f64() * 1e4).round() / 10.0
}

/// The pictures that were not seen as they were captured. What a camera sends over the slots of the program is no
/// loss.
fn not_whole(reception: &Reception) -> u64 {
    let unsaid = |count: Option<u64>| count.unwrap_or(0);
    let dropped = reception.dropped.saturating_sub(unsaid(reception.surplus));
    unsaid(reception.lost) + unsaid(reception.damaged) + dropped
}

/// What came from a camera in the last seconds.
struct Lately {
    camera: SourceId,
    latency: Duration,
    oldest: VecDeque<Option<Duration>>,
    /// It has come again for so many seconds.
    since: usize,
    /// What was counted until the last second, and how much of it is no fault.
    counted: u64,
    excused: u64,
    /// The faults at the end of each second.
    hour: VecDeque<u64>,
    measure: Measure,
    grade: Grade,
}

impl Lately {
    fn new(camera: SourceId, latency: Duration) -> Self {
        Self {
            camera,
            latency,
            oldest: [None; LATELY].into(),
            since: 0,
            counted: 0,
            excused: 0,
            hour: VecDeque::from([0]),
            measure: Measure::default(),
            grade: Grade::default(),
        }
    }

    fn second(&mut self, oldest: Option<Duration>, counted: u64) {
        self.oldest.pop_front();
        self.oldest.push_back(oldest);
        self.since = match self.oldest.iter().any(Option::is_some) {
            true => self.since + 1,
            false => 0,
        };
        if self.since <= LATELY {
            self.excused += counted.saturating_sub(self.counted);
        }
        self.counted = counted;
        self.hour.push_back(counted.saturating_sub(self.excused));
        if self.hour.len() > HOUR + 1 {
            self.hour.pop_front();
        }
    }

    fn told(&self) -> CameraReserve {
        let oldest = self.oldest.iter().flatten().max();
        let first_and_last = self.hour.front().zip(self.hour.back());
        CameraReserve {
            camera: self.camera.clone(),
            reserve_ms: oldest.map(|age| self.latency.as_millis() as i64 - age.as_millis() as i64),
            lost_in_hour: first_and_last.map_or(0, |(first, last)| last.saturating_sub(*first)),
            quality: self.grade.told(),
        }
    }
}

#[cfg(test)]
mod tests {
    use vs_api::{Quality, Signal, Way};

    use super::*;

    const LATENCY: Duration = Duration::from_millis(80);

    fn pace() -> Pace {
        Pace::new(
            Duration::from_nanos(33_333_333),
            [("cam2".into(), LATENCY), ("cam6".into(), LATENCY)],
            "stream.lan:7100".into(),
        )
    }

    fn after(ms: u64) -> Option<Duration> {
        Some(Duration::from_millis(ms))
    }

    fn reception(damaged: Option<u64>, lost: Option<u64>, dropped: u64) -> Reception {
        Reception {
            camera: "cam2".into(),
            way: Way::JpegXs,
            address: String::new(),
            signal: Signal::Ok,
            received: 1000,
            damaged,
            lost,
            shown: 1000,
            repeated: 1000,
            dropped,
            surplus: Some(0),
            off_clock: 1000,
            latency_ms: Some(80),
            resends: None,
        }
    }

    #[test]
    fn a_minute_is_told_second_by_second() {
        let mut pace = pace();
        let now = Timestamp::UNIX_EPOCH;
        pace.slot(0, true, Duration::from_micros(6_240), now);
        pace.slot(0, true, Duration::from_micros(2_000), now);
        let told = pace.told(Computer::default());
        let second = |longest_ms, missed| Second { longest_ms, missed };
        assert_eq!((told.slot_ms, told.missed), (33.3, 0));
        assert_eq!(told.seconds, [second(6.2, 0)]);
        assert_eq!(told.missed_at, None);
        pace.slot(1, false, Duration::from_millis(70), now);
        pace.slot(1, true, Duration::from_millis(7), now);
        for _ in 0..59 {
            pace.told(Computer::default());
        }
        let told = pace.told(Computer::default());
        assert_eq!(told.seconds.len(), 60);
        assert_eq!(told.seconds[0], second(70.0, 3));
        assert_eq!(told.seconds[1..], [second(0.0, 0); 59]);
        assert_eq!(pace.told(Computer::default()).seconds[0], second(0.0, 0));
    }

    #[test]
    fn the_time_of_the_last_missed_picture_stays() {
        let mut pace = pace();
        pace.zone = TimeZone::fixed(jiff::tz::offset(1));
        for (second, missed) in [(100, 1), (3_600, 2), (7_200, 0)] {
            let now = Timestamp::from_second(second).unwrap();
            pace.slot(missed, true, Duration::ZERO, now);
        }
        let told = pace.told(Computer::default());
        assert_eq!(told.missed, 3);
        assert_eq!(told.missed_at.unwrap(), "1970-01-01T02:00:00+01:00");
    }

    #[test]
    fn the_computer_is_passed_on() {
        let computer = Computer {
            clock_locked: Some(true),
            card_percent: Some(35),
            memory_percent: Some(48),
            memory_locked: Some(true),
            processor_percent: None,
        };
        assert_eq!(pace().told(computer).computer, computer);
    }

    #[test]
    fn a_camera_has_the_shortest_reserve_of_the_last_seconds() {
        let mut pace = pace();
        let reserve = |pace: &mut Pace| {
            let told = pace.told(Computer::default()).cameras;
            assert_eq!(told[0].camera, "cam2".into());
            assert_eq!(told[1].reserve_ms, None, "another camera");
            told[0].reserve_ms
        };
        assert_eq!(reserve(&mut pace), None);
        let whole = reception(Some(0), Some(0), 0);
        for (oldest, expected) in [(61, 19), (75, 5), (60, 5), (83, -3)] {
            pace.camera(0, after(oldest), &whole, None);
            assert_eq!(reserve(&mut pace), Some(expected));
        }
        for left in (0..10).rev() {
            pace.camera(0, None, &whole, None);
            assert_eq!(reserve(&mut pace).is_some(), left > 0, "{left}");
        }
        pace.camera(2, after(1), &whole, None);
    }

    #[test]
    fn every_stream_has_a_quality_of_its_own() {
        let mut pace = pace();
        let whole = reception(Some(0), Some(0), 0);
        let mut told = pace.told(Computer::default());
        // At 6 bits a pixel, and the program at 8 until nobody takes it.
        for second in 1..=5 {
            let volume = Volume {
                bytes: second * 30 * 75_000,
                pictures: second * 30,
                pixels: 100_000,
            };
            pace.camera(0, after(60), &whole, Some(volume));
            pace.camera(1, after(60), &whole, None);
            pace.stream(0, (second < 5).then_some(8));
            told = pace.told(Computer::default());
            let stream = told.stream.as_ref().unwrap();
            assert_eq!(stream.address, "stream.lan:7100");
            let expected = (second < 5).then_some(Quality {
                bits_per_pixel: 8,
                lowest_in_hour: 8,
            });
            assert_eq!(stream.quality, expected);
        }
        let expected = Quality {
            bits_per_pixel: 6,
            lowest_in_hour: 6,
        };
        assert_eq!(told.cameras[0].quality, Some(expected));
        assert_eq!(told.cameras[1].quality, None, "it comes over NDI");
    }

    #[test]
    fn the_way_up_of_a_new_link_is_no_fall() {
        let mut pace = pace();
        let mut lowest = |renewed, bits: &[Option<u32>]| {
            for bits in bits {
                pace.stream(renewed, *bits);
            }
            let stream = pace.told(Computer::default()).stream;
            stream.unwrap().quality.map(|told| told.lowest_in_hour)
        };
        assert_eq!(lowest(0, &[Some(8); 60]), Some(8));
        assert_eq!(lowest(0, &[Some(7), Some(8)]), Some(7));
        // It takes nothing for three seconds, and the new one says its quality after five.
        assert_eq!(lowest(0, &[None; 3]), None);
        assert_eq!(lowest(1, &[None; 5]), None);
        assert_eq!(lowest(1, &[Some(4), Some(5), Some(8)]), Some(7));
        // The same link goes down.
        assert_eq!(lowest(1, &[Some(6), Some(8)]), Some(6));
    }

    #[test]
    fn everything_that_was_not_seen_whole_is_lost() {
        assert_eq!(not_whole(&reception(Some(1), Some(20), 300)), 321);
        assert_eq!(not_whole(&reception(None, None, 4)), 4);
        let faster = Reception {
            surplus: Some(298),
            ..reception(None, None, 300)
        };
        assert_eq!(not_whole(&faster), 2, "a slot can take only one");
    }

    /// The camera after seconds in which it came, or not, with what was counted at the end of each.
    fn lost(seconds: impl IntoIterator<Item = (bool, u64)>) -> u64 {
        let mut camera = Lately::new("cam2".into(), LATENCY);
        for (came, counted) in seconds {
            camera.second(came.then_some(LATENCY), counted);
        }
        camera.told().lost_in_hour
    }

    #[test]
    fn a_camera_that_has_just_come_may_lose_some() {
        let first = (1..=10).map(|n| (true, n));
        assert_eq!(lost(first.clone()), 0);
        assert_eq!(lost(first.clone().chain([(true, 11)])), 1);
        // It was off, and it is on again.
        let off = [(false, 11); 10];
        let again = first.clone().chain(off).chain([(true, 15), (false, 16)]);
        assert_eq!(lost(again.clone()), 1, "the one as it went off");
        assert_eq!(lost(again.chain([(true, 20); 9]).chain([(true, 21)])), 2);
        // A second without a picture is a fault.
        let short = first.chain([(false, 40), (true, 41)]);
        assert_eq!(lost(short), 31);
    }

    #[test]
    fn what_was_lost_is_forgotten_after_an_hour() {
        let first = [(true, 5); 11];
        let fault = [(true, 8)];
        let rest = |seconds| std::iter::repeat_n((true, 8), seconds);
        assert_eq!(lost(first.into_iter().chain(fault).chain(rest(3599))), 3);
        assert_eq!(lost(first.into_iter().chain(fault).chain(rest(3600))), 0);
    }
}
