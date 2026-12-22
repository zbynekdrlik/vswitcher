use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tracing::info;

/// The pictures between two lines in the log, about ten seconds.
const REPORT: u32 = 500;

/// How old pictures are when they go to the screen, counted from the start of their slot of the program.
pub struct Ages {
    /// What the pictures are called in the log.
    name: String,
    /// The picture that was shown last.
    last: i64,
    pictures: u32,
    sum: Duration,
    longest: Duration,
}

impl Ages {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            last: 0,
            pictures: 0,
            sum: Duration::ZERO,
            longest: Duration::ZERO,
        }
    }

    pub fn shown(&mut self, grid_ns: i64, now: SystemTime) {
        if self.last == grid_ns {
            return;
        }
        self.last = grid_ns;
        let slot = UNIX_EPOCH + Duration::from_nanos(grid_ns.unsigned_abs());
        let age = now.duration_since(slot).unwrap_or_default();
        self.pictures += 1;
        self.sum += age;
        self.longest = self.longest.max(age);
        if self.pictures == REPORT {
            info!("{}", self.report());
            (self.pictures, self.sum, self.longest) = Default::default();
        }
    }

    fn report(&self) -> String {
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        format!(
            "{} pictures of {}, {:.1} ms after the start of their slot, at most {:.1}",
            self.pictures,
            self.name,
            ms(self.sum / self.pictures.max(1)),
            ms(self.longest)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_counts_once() {
        let mut ages = Ages::new("the multiview");
        let at = |ms| UNIX_EPOCH + Duration::from_millis(ms);
        ages.shown(1_000_000_000, at(1010));
        // The mouse makes the window draw it again.
        ages.shown(1_000_000_000, at(1500));
        ages.shown(1_020_000_000, at(1050));
        // A clock that was set back.
        ages.shown(1_040_000_000, at(1030));
        let wanted =
            "3 pictures of the multiview, 13.3 ms after the start of their slot, at most 30.0";
        assert_eq!(ages.report(), wanted);
    }

    #[test]
    fn after_a_report_it_counts_anew() {
        let mut ages = Ages::new("the multiview");
        let now = UNIX_EPOCH + Duration::from_secs(1);
        for n in 1..=REPORT {
            assert_eq!(ages.pictures, n - 1);
            ages.shown(i64::from(n), now);
        }
        assert_eq!((ages.pictures, ages.sum, ages.longest), Default::default());
        ages.shown(1, now);
        assert_eq!(ages.pictures, 1);
    }
}
