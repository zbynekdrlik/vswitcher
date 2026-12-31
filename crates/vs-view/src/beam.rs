//! When the window gives a picture away, for a panel that another card drives than the one that draws.
//!
//! Nothing between the two cards waits for such a panel (vswitcher#142): a picture that comes while the panel is
//! being sent one is torn, new above and old below. So it has to come while nothing of it is sent.

use std::time::{Duration, Instant};

/// With less than this to spare, a picture may come too late for a blank. They are not all ready equally soon.
const SPARE: Duration = Duration::from_millis(4);

/// So many pictures in a row have to have that before they go for the sooner blank: a second of them.
const CALM: u32 = 30;

/// A picture that comes so long after the one before has nothing to do with it.
const TOGETHER: Duration = Duration::from_secs(1);

/// The time of a panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Blank {
    /// When a vertical blank of it began that is over: since then nothing of the picture before is sent.
    pub(crate) began: Instant,
    /// From one to the next.
    pub(crate) period: Duration,
}

impl Blank {
    /// From what the kernel says: when the last blank ends, by a clock that says `clock` now. While there is one, it
    /// is that one, and its end is still to come.
    pub(crate) fn of(ends: Duration, clock: Duration, now: Instant, times: Times) -> Option<Self> {
        let ago = (clock + times.blank).saturating_sub(ends);
        Some(Self {
            began: now.checked_sub(ago)?,
            period: times.period,
        })
    }
}

/// Picks the moment for each picture.
pub(crate) struct Beam {
    /// How long a picture is on its way from the window to the memory that the panel is sent from.
    way: Duration,
    /// The picture before: its slot in nanoseconds, and when it reaches the panel.
    before: Option<(i64, Instant)>,
    /// How many in a row could have come one blank sooner than the one before, with enough to spare.
    calm: u32,
}

impl Beam {
    pub(crate) fn new(way: Duration) -> Self {
        Self {
            way,
            before: None,
            calm: 0,
        }
    }

    /// When the picture of this slot has to go, which is ready now.
    pub(crate) fn goes(&mut self, grid_ns: i64, now: Instant, panel: Blank) -> Instant {
        let Blank { began, period } = panel;
        let soonest = now + self.way;
        let refreshes = (soonest.saturating_duration_since(began).as_nanos())
            .div_ceil(period.as_nanos().max(1));
        let first = began + period * u32::try_from(refreshes).unwrap_or_default();
        let next = first + period;
        // For some minutes in each round the pictures are ready just when they still reach a blank or not. When each
        // of them took the first one it reaches, some would be on the panel for one refresh and some for three.
        let is_sooner = self.expected(grid_ns).is_some_and(|at| {
            let apart = at.max(next) - at.min(next);
            apart < period / 2
        });
        let has_spare = first.saturating_duration_since(soonest) >= SPARE;
        self.calm = if is_sooner && has_spare {
            self.calm + 1
        } else {
            0
        };
        let arrives = if is_sooner && self.calm < CALM {
            next
        } else {
            first
        };
        self.before = Some((grid_ns, arrives));
        // Sooner than now it is only when the panel was not asked for an age.
        (arrives.checked_sub(self.way)).map_or(now, |goes| goes.max(now))
    }

    /// When the picture of this slot reaches the panel as evenly as the one before.
    fn expected(&self, grid_ns: i64) -> Option<Instant> {
        let (slot, arrived) = self.before?;
        let later = Duration::from_nanos(u64::try_from(grid_ns.checked_sub(slot)?).ok()?);
        (later < TOGETHER).then(|| arrived + later)
    }
}

/// The times of a mode: from one refresh to the next, and how long of it nothing is sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Times {
    pub(crate) period: Duration,
    pub(crate) blank: Duration,
}

impl Times {
    /// Of a mode with so many lines to be seen, so many in all, and so many pixels in each with what is not seen.
    pub(crate) fn of(seen: u16, lines: u16, pixels: u16, clock_khz: u32) -> Option<Self> {
        let lasts = |lines: u16| {
            let pixels = u64::from(lines) * u64::from(pixels);
            let ns = (pixels * 1_000_000).checked_div(clock_khz.into())?;
            Some(Duration::from_nanos(ns)).filter(|time| !time.is_zero())
        };
        Some(Self {
            period: lasts(lines)?,
            blank: lasts(lines.checked_sub(seen)?)?,
        })
    }
}

/// What the kernel calls an output that X calls so, when another card drives it than the one that draws. X puts
/// the number of that card before the number of the output: `eDP-1-2` is `eDP-2`.
pub(crate) fn behind(screen: &str) -> Option<String> {
    let mut parts = screen.rsplitn(3, '-');
    let [output, card, kind] = [parts.next()?, parts.next()?, parts.next()?];
    let is_number = |part: &str| part.parse::<u32>().is_ok();
    let kind = if kind == "HDMI" { "HDMI-A" } else { kind };
    (is_number(output) && is_number(card)).then(|| format!("{kind}-{output}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAY: Duration = Duration::from_millis(6);
    /// A panel of 1000 refreshes in 10 seconds, so that the numbers are round.
    const PERIOD: Duration = Duration::from_millis(10);

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// How long after `began` each picture reaches the panel, when they are ready at these times after it.
    fn arrive(ready: &[(i64, u64)]) -> Vec<u64> {
        let began = Instant::now();
        let mut beam = Beam::new(WAY);
        let period = PERIOD;
        let goes = ready.iter().map(|(slot_ms, ready)| {
            let now = began + ms(*ready);
            let goes = beam.goes(slot_ms * 1_000_000, now, Blank { began, period });
            assert!(goes >= now, "it is not there yet");
            (goes + WAY).duration_since(began).as_millis() as u64
        });
        goes.collect()
    }

    #[test]
    fn a_picture_reaches_the_panel_when_a_blank_begins() {
        assert_eq!(arrive(&[(0, 0)]), [10]);
        assert_eq!(arrive(&[(0, 3)]), [10]);
        // It just makes it.
        assert_eq!(arrive(&[(0, 4)]), [10]);
        assert_eq!(arrive(&[(0, 5)]), [20]);
        // The panel was asked long ago.
        assert_eq!(arrive(&[(0, 12_345)]), [12_360]);
    }

    #[test]
    fn pictures_that_are_ready_now_sooner_and_now_later_come_evenly() {
        // One missed the blank at 10. The next ones could reach those at 30 and 50, but would come unevenly.
        assert_eq!(
            arrive(&[(0, 5), (20, 23), (40, 41), (60, 65)]),
            [20, 40, 60, 80]
        );
        // Without one before that waited longer, nothing is lost.
        assert_eq!(arrive(&[(0, 3), (20, 23), (40, 43)]), [10, 30, 50]);
        // One that comes just between two of them takes the sooner.
        assert_eq!(arrive(&[(0, 5), (25, 33)]), [20, 40]);
    }

    #[test]
    fn after_a_second_with_time_to_spare_they_go_for_the_sooner_blank() {
        let last = |ready: &[(i64, u64)]| arrive(ready).into_iter().next_back().unwrap();
        // The first one is late, and the others have as much to spare as this.
        let with = |spare: u64, pictures: i64| {
            let others = (1..pictures).map(|k| (k * 20, k as u64 * 20 + 4 - spare));
            [(0, 5)].into_iter().chain(others).collect::<Vec<_>>()
        };
        assert_eq!(last(&with(4, 30)), 29 * 20 + 20);
        assert_eq!(last(&with(4, 31)), 30 * 20 + 10);
        assert_eq!(last(&with(3, 300)), 299 * 20 + 20);
        // One in between that has not makes them wait for another second.
        let mut broken = with(4, 40);
        broken[20].1 += 1;
        assert_eq!(last(&broken), 39 * 20 + 20);
    }

    /// The panel and the program have clocks of their own, so in half an hour each blank passes each moment of a slot.
    #[test]
    fn in_a_whole_round_the_pace_changes_once() {
        let began = Instant::now();
        let mut beam = Beam::new(WAY);
        let period = Duration::from_nanos(16_666_822);
        let blank = Blank { began, period };
        let refresh = |slot: u32| {
            // Ready 20 to 26 ms after the start of its slot, now sooner and now later.
            let ready = ms(20) + Duration::from_micros(u64::from(slot) * 7919 % 6000);
            let grid = Duration::from_nanos(u64::from(slot) * 1_000_000_000 / 30);
            let goes = beam.goes(grid.as_nanos() as i64, began + grid + ready, blank);
            let refreshes = ((goes + WAY - began).as_nanos()).div_euclid(period.as_nanos());
            (refreshes, goes - (began + grid + ready))
        };
        let came: Vec<_> = (0..30 * 60 * 31).map(refresh).collect();
        let uneven = came.windows(2).filter(|two| two[1].0 - two[0].0 != 2);
        assert!(uneven.count() <= 2);
        // Nobody waits for more than the refresh and what they had to spare.
        assert!(
            came.iter()
                .all(|(_, waited)| *waited < period + SPARE + ms(6))
        );
    }

    #[test]
    fn a_picture_long_after_the_last_one_starts_anew() {
        // A second between them, in which the view was away.
        assert_eq!(arrive(&[(0, 5), (1000, 1003)]), [20, 1010]);
        assert_eq!(arrive(&[(0, 5), (980, 983)]), [20, 1000]);
        // The clock of the slots was set back.
        assert_eq!(arrive(&[(180, 5), (0, 23)]), [20, 30]);
    }

    #[test]
    fn a_blank_is_known_also_while_it_is_there() {
        let now = Instant::now();
        let times = Times {
            period: PERIOD,
            blank: ms(2),
        };
        let began = |ends, clock| Blank::of(ms(ends), ms(clock), now, times).unwrap().began;
        assert_eq!(began(1000, 1005), now - ms(7));
        // It ends in one and began one ago.
        assert_eq!(began(1000, 999), now - ms(1));
        assert_eq!(began(1000, 998), now);
        // It cannot be known before.
        assert_eq!(began(1000, 900), now);
        assert_eq!(Blank::of(ms(0), ms(0), now, times).unwrap().period, PERIOD);
    }

    #[test]
    fn a_panel_that_says_nonsense_holds_nothing_back_for_long() {
        let now = Instant::now();
        let goes = |began, period| Beam::new(WAY).goes(0, now, Blank { began, period });
        // A blank that is still to come.
        assert_eq!(goes(now + ms(30), PERIOD), now + ms(24));
        // One without an end.
        assert_eq!(goes(now, Duration::ZERO), now);
    }

    #[test]
    fn the_times_of_a_mode() {
        // The panel of strih-snv, 2560x1600 at 60 Hz.
        let times = Times::of(1600, 1775, 2720, 289_680).unwrap();
        assert_eq!(times.period.as_micros(), 16_666);
        assert_eq!(times.blank.as_micros(), 1_643);
        assert_eq!(Times::of(1600, 1775, 2720, 0), None);
        assert_eq!(Times::of(1600, 1600, 2720, 289_680), None);
        assert_eq!(Times::of(1600, 1500, 2720, 289_680), None);
        assert_eq!(Times::of(1600, 1775, 0, 289_680), None);
    }

    #[test]
    fn an_output_of_a_second_card_is_known_by_its_name() {
        assert_eq!(behind("eDP-1-2").as_deref(), Some("eDP-2"));
        assert_eq!(behind("HDMI-1-1").as_deref(), Some("HDMI-A-1"));
        assert_eq!(behind("DVI-I-1-3").as_deref(), Some("DVI-I-3"));
        // Of the card that draws.
        for own in ["DP-2", "HDMI-0", "DVI-I-1", "eDP", "", "eDP-1-", "-"] {
            assert_eq!(behind(own), None, "{own}");
        }
    }
}
