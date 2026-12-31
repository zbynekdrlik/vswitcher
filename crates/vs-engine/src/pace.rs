//! Whether vswitcher keeps up: what the thread of the program knows of it, second by second.

use std::collections::VecDeque;
use std::time::Duration;

use grid_source::Traffic;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use vs_api::{
    CameraReserve, Computer, LeftOut, Loss, LossKind, NoSignal, Performance, Reception, Second,
    SourceId, Stream,
};

use crate::quality::{Grade, Measure};

/// So many seconds of the program are told.
const MINUTE: usize = 60;
/// The lost pictures of a camera are counted over so many seconds.
const HOUR: usize = 3600;
/// The reserve of a camera is the shortest of so many seconds. After so many without a picture it is off, and
/// what it loses in the first ones after that is no fault: vswitcher begins to listen in the middle of a picture.
/// The time in which it sent while its way was cut is one of them.
/// What the program misses in the first seconds of vswitcher is counted apart. And losses that are not so far apart
/// are one.
const LATELY: usize = 10;

/// Collects it. Every slot is told, and once a second the cameras and the end of the second.
pub(crate) struct Pace {
    slot: Duration,
    zone: TimeZone,
    /// The one that is not over.
    second: Second,
    seconds: VecDeque<Second>,
    missed: u64,
    missed_at: Option<Timestamp>,
    missed_at_start: u64,
    /// So many of the first seconds are still to come, and when they were over.
    starting: usize,
    ready_at: Option<Timestamp>,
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
            slot,
            zone: TimeZone::system(),
            second: Second::default(),
            seconds: VecDeque::with_capacity(MINUTE + 1),
            missed: 0,
            missed_at: None,
            missed_at_start: 0,
            starting: LATELY,
            ready_at: None,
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
        if self.is_at_start() {
            self.missed_at_start += missed;
        } else {
            self.ready_at.get_or_insert(now);
        }
    }

    /// Whether these are the first seconds of vswitcher, in which all of it is only being set up.
    pub fn is_at_start(&self) -> bool {
        self.starting > 0
    }

    /// What came from a camera in this second: the age of its oldest picture when it was ready, and what is counted
    /// since the start. The cameras are numbered as they were given.
    pub fn camera(
        &mut self,
        number: usize,
        oldest: Option<Duration>,
        reception: &Reception,
        traffic: &Traffic,
        now: Timestamp,
    ) {
        if let Some(camera) = self.cameras.get_mut(number) {
            let counted = Counted {
                cut: self.slot.mul_f64(traffic.cut as f64),
                ..Counted::of(reception)
            };
            camera.second(oldest, counted, now);
            camera.says(reception.left_out, reception.has_signal, now);
            let bits = traffic
                .volume
                .and_then(|volume| camera.measure.second(volume));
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
        self.starting = self.starting.saturating_sub(1);
        self.seconds.push_back(std::mem::take(&mut self.second));
        if self.seconds.len() > MINUTE {
            self.seconds.pop_front();
        }
        Performance {
            slot_ms: ms(self.slot),
            seconds: self.seconds.iter().copied().collect(),
            missed: self.missed,
            missed_at: self.missed_at.map(|at| here(at, &self.zone)),
            missed_at_start: Some(self.missed_at_start),
            ready_at: self.ready_at.map(|at| here(at, &self.zone)),
            cameras: (self.cameras.iter())
                .map(|camera| camera.told(&self.zone))
                .collect(),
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

/// The time as people at the box say it.
fn here(at: Timestamp, zone: &TimeZone) -> String {
    let at = at.to_zoned_datetime(zone.clone());
    at.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

/// The pictures that were not seen as they were captured, since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counted {
    late: u64,
    damaged: u64,
    lost: u64,
    /// For so long the camera has sent while its way was cut.
    cut: Duration,
}

impl Counted {
    /// What a camera sends over the slots of the program is no loss, nor is what it does not send.
    fn of(reception: &Reception) -> Self {
        let unsaid = |count: Option<u64>| count.unwrap_or(0);
        Self {
            late: reception.dropped.saturating_sub(unsaid(reception.surplus)),
            damaged: unsaid(reception.damaged),
            lost: unsaid(reception.lost).saturating_sub(unsaid(reception.left_out)),
            cut: Duration::ZERO,
        }
    }

    fn all(self) -> u64 {
        self.late + self.damaged + self.lost
    }

    /// The worst of what was counted after this.
    fn worst(self, now: Self) -> LossKind {
        if now.lost > self.lost {
            LossKind::Lost
        } else if now.damaged > self.damaged {
            LossKind::Damaged
        } else {
            LossKind::Late
        }
    }
}

/// Pictures of one kind that were counted in the last hour.
struct Hourly {
    /// What was counted until the last second, and how much of it does not matter.
    counted: u64,
    excused: u64,
    /// The rest at the end of each second.
    ends: VecDeque<u64>,
    last: Option<Last>,
}

/// The last pictures that were counted, each soon after the one before.
#[derive(Clone, Copy, Debug)]
struct Last {
    at: Timestamp,
    /// So many seconds are over since then.
    ago: usize,
    pictures: u64,
}

impl Hourly {
    fn new() -> Self {
        Self {
            counted: 0,
            excused: 0,
            ends: VecDeque::from([0]),
            last: None,
        }
    }

    /// So many are counted since the start when a second is over. When there are more of them, it says whether they
    /// go together with the last ones.
    fn second(&mut self, counted: u64, is_excused: bool, now: Timestamp) -> Option<bool> {
        let more = counted.saturating_sub(self.counted);
        self.counted = counted;
        if is_excused {
            self.excused += more;
        }
        self.ends.push_back(counted.saturating_sub(self.excused));
        if self.ends.len() > HOUR + 1 {
            self.ends.pop_front();
        }

        if let Some(last) = &mut self.last {
            last.ago += 1;
        }
        self.last = self.last.filter(|last| last.ago < HOUR);
        if more == 0 || is_excused {
            return None;
        }
        let same = self.last.filter(|last| last.ago < LATELY);
        self.last = Some(Last {
            at: now,
            ago: 0,
            pictures: more + same.map_or(0, |last| last.pictures),
        });
        Some(same.is_some())
    }

    /// The last ones, but none that are more than an hour old.
    fn last(&self) -> Option<Last> {
        self.last.map(|last| Last {
            pictures: last.pictures.min(self.in_hour()),
            ..last
        })
    }

    fn in_hour(&self) -> u64 {
        let first_and_last = self.ends.front().zip(self.ends.back());
        first_and_last.map_or(0, |(first, last)| last.saturating_sub(*first))
    }
}

/// A time in which the box of a camera got no picture from it.
#[derive(Clone, Copy, Debug)]
struct Dark {
    since: Timestamp,
    until: Option<Timestamp>,
    /// So many seconds it lasts, or lasted.
    seconds: u64,
    /// So many are over since the end.
    ago: usize,
}

/// What came from a camera in the last seconds.
struct Lately {
    camera: SourceId,
    latency: Duration,
    oldest: VecDeque<Option<Duration>>,
    /// It has come again for so many seconds.
    since: usize,
    counted: Counted,
    losses: Hourly,
    /// The worst of the last ones.
    kind: LossKind,
    /// What the camera did not send, once it says so.
    left_out: Option<Hourly>,
    dark: Option<Dark>,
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
            counted: Counted::default(),
            losses: Hourly::new(),
            kind: LossKind::Late,
            left_out: None,
            dark: None,
            measure: Measure::default(),
            grade: Grade::default(),
        }
    }

    fn second(&mut self, oldest: Option<Duration>, counted: Counted, now: Timestamp) {
        self.oldest.pop_front();
        self.oldest.push_back(oldest);
        self.since = match self.oldest.iter().any(Option::is_some) {
            true => self.since + 1,
            false => 0,
        };
        let before = std::mem::replace(&mut self.counted, counted);
        // While its way was cut the camera itself was there.
        let cut = counted.cut.saturating_sub(before.cut);
        self.since += cut.as_secs_f64().ceil() as usize;
        let was_off = self.since <= LATELY;
        if let Some(is_same) = self.losses.second(counted.all(), was_off, now) {
            let kind = before.worst(counted);
            self.kind = if is_same { self.kind.max(kind) } else { kind };
        }
    }

    /// What the camera itself says at the end of the same second: how many pictures it did not send since the start,
    /// and whether its box gets one.
    fn says(&mut self, left_out: Option<u64>, has_signal: Option<bool>, now: Timestamp) {
        if let Some(left_out) = left_out {
            let has_just_come = self.since <= LATELY;
            let ours = self.left_out.get_or_insert_with(Hourly::new);
            ours.second(left_out, has_just_come, now);
        }
        let is_dark = self.since > 0 && has_signal == Some(false);
        // The clock can be set back.
        let seconds = |since: Timestamp| now.duration_since(since).as_secs().max(0) as u64;
        self.dark = match self.dark {
            Some(dark) if is_dark && dark.ago < LATELY => Some(Dark {
                until: None,
                seconds: seconds(dark.since),
                ago: 0,
                ..dark
            }),
            _ if is_dark => Some(Dark {
                since: now,
                until: None,
                seconds: 0,
                ago: 0,
            }),
            Some(dark) if dark.until.is_none() => Some(Dark {
                until: Some(now),
                seconds: seconds(dark.since),
                ..dark
            }),
            Some(dark) => Some(Dark {
                ago: dark.ago + 1,
                ..dark
            }),
            None => None,
        };
        self.dark = self.dark.filter(|dark| dark.ago < HOUR);
    }

    fn told(&self, zone: &TimeZone) -> CameraReserve {
        let oldest = self.oldest.iter().flatten().max();
        let left_out = self.left_out.as_ref();
        CameraReserve {
            camera: self.camera.clone(),
            reserve_ms: oldest.map(|age| self.latency.as_millis() as i64 - age.as_millis() as i64),
            lost_in_hour: self.losses.in_hour() + left_out.map_or(0, Hourly::in_hour),
            last_loss: self.losses.last().map(|last| Loss {
                at: here(last.at, zone),
                seconds_ago: last.ago as u64,
                pictures: last.pictures,
                kind: self.kind,
            }),
            left_out_in_hour: left_out.map(Hourly::in_hour),
            last_left_out: left_out.and_then(Hourly::last).map(|last| LeftOut {
                at: here(last.at, zone),
                seconds_ago: last.ago as u64,
                pictures: last.pictures,
            }),
            no_signal: self.dark.map(|dark| NoSignal {
                since: here(dark.since, zone),
                until: dark.until.map(|until| here(until, zone)),
                seconds: dark.seconds,
            }),
            quality: self.grade.told(),
        }
    }
}

#[cfg(test)]
mod tests {
    use grid_source::Volume;
    use vs_api::{Quality, Signal, Way};

    use super::*;

    const LATENCY: Duration = Duration::from_millis(80);
    const NOW: Timestamp = Timestamp::UNIX_EPOCH;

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
            left_out: None,
            has_signal: None,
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
        pace.slot(0, true, Duration::from_micros(6_240), NOW);
        pace.slot(0, true, Duration::from_micros(2_000), NOW);
        let told = pace.told(Computer::default());
        let second = |longest_ms, missed| Second { longest_ms, missed };
        assert_eq!((told.slot_ms, told.missed), (33.3, 0));
        assert_eq!(told.seconds, [second(6.2, 0)]);
        assert_eq!(told.missed_at, None);
        pace.slot(1, false, Duration::from_millis(70), NOW);
        pace.slot(1, true, Duration::from_millis(7), NOW);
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
    fn what_is_missed_in_the_first_ten_seconds_is_counted_apart() {
        let mut pace = pace();
        pace.zone = TimeZone::fixed(jiff::tz::offset(1));
        for second in 1..=12 {
            let now = Timestamp::from_second(second).unwrap();
            assert_eq!(pace.is_at_start(), second <= 10);
            pace.slot(1, true, Duration::ZERO, now);
            pace.slot(0, true, Duration::ZERO, now);
            let told = pace.told(Computer::default());
            let second = second as u64;
            assert_eq!(told.missed, second);
            assert_eq!(told.missed_at_start, Some(second.min(10)));
            let ready_at = (second > 10).then_some("1970-01-01T01:00:11+01:00");
            assert_eq!(told.ready_at.as_deref(), ready_at, "{second}");
        }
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
            card_celsius: Some(48),
            processor_celsius: Some(57),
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
            pace.camera(0, after(oldest), &whole, &Traffic::default(), NOW);
            assert_eq!(reserve(&mut pace), Some(expected));
        }
        for left in (0..10).rev() {
            pace.camera(0, None, &whole, &Traffic::default(), NOW);
            assert_eq!(reserve(&mut pace).is_some(), left > 0, "{left}");
        }
        pace.camera(2, after(1), &whole, &Traffic::default(), NOW);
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
            let traffic = Traffic {
                volume: Some(volume),
                ..Traffic::default()
            };
            pace.camera(0, after(60), &whole, &traffic, NOW);
            pace.camera(1, after(60), &whole, &Traffic::default(), NOW);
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
        let all = |reception: &Reception| Counted::of(reception).all();
        assert_eq!(all(&reception(Some(1), Some(20), 300)), 321);
        assert_eq!(all(&reception(None, None, 4)), 4);
        let faster = Reception {
            surplus: Some(298),
            ..reception(None, None, 300)
        };
        assert_eq!(all(&faster), 2, "a slot can take only one");
        let honest = Reception {
            left_out: Some(18),
            ..reception(Some(1), Some(20), 0)
        };
        assert_eq!(all(&honest), 3, "the camera did not send the others");
    }

    #[test]
    fn what_a_camera_did_not_send_is_no_loss_and_has_its_time() {
        let mut camera = Lately::new("cam2".into(), LATENCY);
        let mut time = 0;
        let mut after = |seconds, left_out| {
            for _ in 0..seconds {
                time += 1;
                let now = Timestamp::from_second(time).unwrap();
                camera.second(Some(LATENCY), Counted::default(), now);
                camera.says(left_out, None, now);
            }
            let told = camera.told(&TimeZone::UTC);
            let left_out = told.left_out_in_hour;
            assert_eq!(told.lost_in_hour, left_out.unwrap_or(0));
            assert_eq!(told.last_loss, None);
            (left_out, told.last_left_out)
        };
        let last = |at: &str, seconds_ago, pictures| {
            Some(LeftOut {
                at: format!("1970-01-01T{at}+00:00"),
                seconds_ago,
                pictures,
            })
        };
        assert_eq!(after(5, None), (None, None), "it does not say it");
        assert_eq!(after(5, Some(4)), (Some(0), None), "it has just come");
        assert_eq!(after(1, Some(6)), (Some(2), last("00:00:11", 0, 2)));
        assert_eq!(after(9, Some(7)), (Some(3), last("00:00:12", 8, 3)));
        assert_eq!(after(2, Some(7)), (Some(3), last("00:00:12", 10, 3)));
        assert_eq!(after(1, Some(8)), (Some(4), last("00:00:23", 0, 1)));
        let (in_hour, latest) = after(3599, Some(8));
        assert_eq!((in_hour, latest), (Some(1), last("00:00:23", 3599, 1)));
        assert_eq!(after(1, Some(8)), (Some(0), None));
    }

    #[test]
    fn a_camera_without_a_signal_says_since_when() {
        let mut camera = Lately::new("cam2".into(), LATENCY);
        let mut time = 0;
        let mut after = |seconds, comes: bool, has_signal| {
            for _ in 0..seconds {
                time += 1;
                let now = Timestamp::from_second(time).unwrap();
                camera.second(comes.then_some(LATENCY), Counted::default(), now);
                camera.says(None, has_signal, now);
            }
            camera.told(&TimeZone::UTC).no_signal
        };
        let dark = |since: &str, until: Option<&str>, seconds| {
            let at = |time| format!("1970-01-01T{time}+00:00");
            Some(NoSignal {
                since: at(since),
                until: until.map(at),
                seconds,
            })
        };
        let (yes, no) = (Some(true), Some(false));
        assert_eq!(after(3, true, yes), None);
        assert_eq!(after(1, true, no), dark("00:00:04", None, 0));
        assert_eq!(after(23, true, no), dark("00:00:04", None, 23));
        let over = dark("00:00:04", Some("00:00:28"), 24);
        assert_eq!(after(1, true, yes), over);
        assert_eq!(after(9, true, None), over);
        // Nine seconds after it, and then ten.
        assert_eq!(after(1, true, no), dark("00:00:04", None, 34));
        let over = dark("00:00:04", Some("00:00:39"), 35);
        assert_eq!(after(2, true, yes), over);
        // It is still the same one, however often that happens.
        assert_eq!(after(1, true, no), dark("00:00:04", None, 37));
        let over = dark("00:00:04", Some("00:00:42"), 38);
        assert_eq!(after(11, true, yes), over);
        assert_eq!(after(1, true, no), dark("00:00:53", None, 0));
        // Nothing comes, and after ten seconds it is off.
        assert_eq!(after(9, false, no), dark("00:00:53", None, 9));
        let over = dark("00:00:53", Some("00:01:03"), 10);
        assert_eq!(after(1, false, no), over);
        assert_eq!(after(3599, true, yes), over);
        assert_eq!(after(1, true, yes), None, "an hour ago");
    }

    /// The camera after seconds in which it came, or not, with what was counted at the end of each.
    fn lost(seconds: impl IntoIterator<Item = (bool, u64)>) -> u64 {
        let mut camera = Lately::new("cam2".into(), LATENCY);
        for (came, lost) in seconds {
            let counted = Counted {
                lost,
                ..Counted::default()
            };
            camera.second(came.then_some(LATENCY), counted, NOW);
        }
        let told = camera.told(&TimeZone::UTC);
        assert_eq!(told.last_loss.is_some(), told.lost_in_hour > 0, "{told:?}");
        told.lost_in_hour
    }

    #[test]
    fn the_last_loss_is_told_with_its_time_and_the_worst_that_was() {
        let mut pace = pace();
        pace.zone = TimeZone::fixed(jiff::tz::offset(1));
        let mut time = 0;
        let mut after = |seconds: i64, damaged, lost, late| {
            for second in 1..=seconds {
                // What is counted comes with the last of them.
                let is_last = second == seconds;
                let (damaged, lost, late) = match is_last {
                    true => (damaged, lost, late),
                    false => counted_before(&pace),
                };
                time += 1;
                let now = Timestamp::from_second(time).unwrap();
                let reception = reception(Some(damaged), Some(lost), late);
                pace.camera(0, Some(LATENCY), &reception, &Traffic::default(), now);
            }
            pace.told(Computer::default()).cameras[0].last_loss.clone()
        };
        let loss = |at: &str, seconds_ago, pictures, kind| {
            Some(Loss {
                at: format!("1970-01-01T01:{at}+01:00"),
                seconds_ago,
                pictures,
                kind,
            })
        };
        assert_eq!(after(10, 0, 5, 0), None, "it has just come");
        assert_eq!(after(1, 0, 5, 1), loss("00:11", 0, 1, LossKind::Late));
        assert_eq!(after(4, 0, 5, 1), loss("00:11", 4, 1, LossKind::Late));
        // Nine seconds after it, and then ten.
        assert_eq!(after(5, 2, 5, 1), loss("00:20", 0, 3, LossKind::Damaged));
        assert_eq!(after(9, 2, 5, 2), loss("00:29", 0, 4, LossKind::Damaged));
        assert_eq!(after(10, 3, 8, 3), loss("00:39", 0, 5, LossKind::Lost));
        assert_eq!(after(1, 4, 8, 3), loss("00:40", 0, 6, LossKind::Lost));
        assert_eq!(after(3570, 4, 8, 3), loss("00:40", 3570, 6, LossKind::Lost));
        // The others are not of the last hour any more.
        assert_eq!(after(29, 4, 8, 3), loss("00:40", 3599, 1, LossKind::Lost));
        assert_eq!(after(1, 4, 8, 3), None);
    }

    /// What was counted until now.
    fn counted_before(pace: &Pace) -> (u64, u64, u64) {
        let Counted {
            late,
            damaged,
            lost,
            ..
        } = pace.cameras[0].counted;
        (damaged, lost, late)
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
    fn what_was_lost_while_the_way_was_cut_is_not_excused() {
        let mut pace = pace();
        let mut time = 0;
        let mut after = |seconds: i64, comes: bool, lost, cut| {
            let traffic = Traffic {
                cut,
                ..Traffic::default()
            };
            for _ in 0..seconds {
                time += 1;
                let now = Timestamp::from_second(time).unwrap();
                let reception = reception(Some(0), Some(lost), 0);
                pace.camera(0, comes.then_some(LATENCY), &reception, &traffic, now);
            }
            let told = pace.told(Computer::default()).cameras.remove(0);
            let last = told.last_loss.map(|it| (it.pictures, it.kind));
            (told.lost_in_hour, last)
        };
        assert_eq!(after(11, true, 2, 0), (0, None));
        assert_eq!(after(20, false, 2, 0), (0, None));
        // One of the second in which it came again is told with them, and so are the next ones: it was not off.
        let cut = |lost| (lost, Some((lost, LossKind::Lost)));
        assert_eq!(after(1, true, 601, 598), cut(599));
        assert_eq!(after(9, true, 605, 598), cut(603));
        assert_eq!(after(20, false, 605, 598), cut(603));
        assert_eq!(after(10, true, 610, 598), cut(603), "now it was off");
        assert_eq!(after(1, true, 611, 598), (604, Some((1, LossKind::Lost))));
    }

    /// The camera was off, and the first pictures that it sent did not come.
    #[test]
    fn what_a_camera_lost_before_it_was_seen_makes_it_no_older_than_it_is() {
        // It was off, sends for a second with so many lost before it, and loses five more in the next.
        let lost_after = |cut: u64| {
            let mut pace = pace();
            let seconds = [
                (20, false, 0, 0),
                (1, true, cut, cut),
                (1, true, cut + 5, cut),
            ];
            for (seconds, comes, lost, cut) in seconds {
                let traffic = Traffic {
                    cut,
                    ..Traffic::default()
                };
                for _ in 0..seconds {
                    let reception = reception(Some(0), Some(lost), 0);
                    let now = Timestamp::from_second(1).unwrap();
                    pace.camera(0, comes.then_some(LATENCY), &reception, &traffic, now);
                }
            }
            pace.told(Computer::default())
                .cameras
                .remove(0)
                .lost_in_hour
        };
        assert_eq!(lost_after(3), 0);
        assert_eq!(
            lost_after(230),
            0,
            "it sent for eight seconds, and this is the tenth"
        );
        assert_eq!(lost_after(250), 5);
        assert_eq!(lost_after(280), 285);
        assert_eq!(lost_after(301), 306);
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
