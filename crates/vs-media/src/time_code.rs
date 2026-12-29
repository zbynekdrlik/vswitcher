//! The time code of a picture: hours, minutes, seconds and pictures of the day, as programs for editing count them.

use std::fmt;

use jiff::ZonedDateTime;
use rig_core::slots::{Grid, Slot};
use serde::{Serialize, Serializer};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TimeCode {
    /// Since midnight.
    pub pictures: u64,
    /// So many are a second.
    rate: u64,
}

impl TimeCode {
    /// Of the picture in this slot, which begins `at` this time of the box.
    pub fn of(slot: Slot, at: &ZonedDateTime, grid: &Grid) -> Self {
        let [hour, minute, second] = [at.hour(), at.minute(), at.second()].map(i8::unsigned_abs);
        let seconds = (u64::from(hour) * 60 + u64::from(minute)) * 60 + u64::from(second);
        let rate = grid.rate();
        Self {
            pictures: seconds * rate + slot.0 % rate,
            rate,
        }
    }

    /// So many pictures later. It counts on by itself, also when the clocks of the country are changed meanwhile, and
    /// begins anew at midnight.
    pub fn later(self, pictures: u64) -> Self {
        Self {
            pictures: (self.pictures + pictures) % (24 * 3600 * self.rate),
            ..self
        }
    }
}

impl fmt::Display for TimeCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.pictures / self.rate;
        let (minutes, second) = (seconds / 60, seconds % 60);
        let (hour, minute) = (minutes / 60, minutes % 60);
        let picture = self.pictures % self.rate;
        write!(f, "{hour:02}:{minute:02}:{second:02}:{picture:02}")
    }
}

impl Serialize for TimeCode {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_the_time_of_the_day_and_counts_on() {
        let grid = Grid::new(30.try_into().unwrap());
        let at: ZonedDateTime = "2026-12-27T23:58:59.9+01:00[Europe/Bratislava]"
            .parse()
            .unwrap();
        let second = at.timestamp().as_second() as u64;
        let code = TimeCode::of(Slot(second * 30 + 27), &at, &grid);
        assert_eq!(code.to_string(), "23:58:59:27");
        assert_eq!(code.pictures, ((23 * 60 + 58) * 60 + 59) * 30 + 27);
        let later = [0, 2, 3, 62 * 30, 63 * 30].map(|n| code.later(n).to_string());
        let expected = [
            "23:58:59:27",
            "23:58:59:29",
            "23:59:00:00",
            "00:00:01:27",
            "00:00:02:27",
        ];
        assert_eq!(later, expected);
        assert_eq!(serde_json::to_string(&code).unwrap(), r#""23:58:59:27""#);
    }
}
