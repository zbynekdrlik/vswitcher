use std::fmt;
use std::time::{Duration, Instant};

/// Times of one window. Shown as the median, the 99th of a hundred and the longest, in ms.
#[derive(Clone, Debug, Default)]
pub struct Times(Vec<Duration>);

impl From<Vec<Duration>> for Times {
    fn from(times: Vec<Duration>) -> Self {
        Self(times)
    }
}

impl Times {
    pub fn push(&mut self, time: Duration) {
        self.0.push(time);
    }
}

impl fmt::Display for Times {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut times = self.0.clone();
        times.sort_unstable();
        let Some(last) = times.len().checked_sub(1) else {
            return f.write_str("-");
        };
        let at = |part: usize| times[last * part / 100].as_secs_f64() * 1e3;
        write!(f, "{:.1}/{:.1}/{:.1}", at(50), at(99), at(100))
    }
}

/// Collects what the log says about the program from time to time.
#[derive(Debug)]
pub(crate) struct Report {
    /// The time between two reports.
    every: Duration,
    since: Instant,
    slots: u64,
    missed: u64,
    work: Times,
}

impl Report {
    pub(crate) fn new(every: Duration, now: Instant) -> Self {
        Self {
            every,
            since: now,
            slots: 0,
            missed: 0,
            work: Times::default(),
        }
    }

    /// A slot is made. `missed` had none before it, `work` is how long it took.
    pub(crate) fn slot(&mut self, missed: u64, work: Duration) {
        self.slots += 1;
        self.missed += missed;
        self.work.push(work);
    }

    /// The report of a window that is over. The next one starts.
    pub(crate) fn due(&mut self, now: Instant) -> Option<Self> {
        let over = now.duration_since(self.since) >= self.every;
        over.then(|| std::mem::replace(self, Self::new(self.every, now)))
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self {
            slots,
            missed,
            work,
            ..
        } = self;
        write!(
            f,
            "program: {slots} slots, {missed} missed, made in {work} ms"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_the_middle_the_bad_and_the_worst() {
        let mut times = Times::default();
        assert_eq!(times.to_string(), "-");
        for ms in (0..=200).rev() {
            times.push(Duration::from_millis(ms));
        }
        assert_eq!(times.to_string(), "100.0/198.0/200.0");
    }

    #[test]
    fn a_report_comes_when_its_time_is_over() {
        const EVERY: Duration = Duration::from_secs(10);
        let start = Instant::now();
        let mut report = Report::new(EVERY, start);
        report.slot(0, Duration::from_millis(2));
        report.slot(3, Duration::from_millis(4));
        assert!(report.due(start + Duration::from_millis(9_999)).is_none());
        let window = report.due(start + EVERY).unwrap();
        assert_eq!(
            window.to_string(),
            "program: 2 slots, 3 missed, made in 2.0/2.0/4.0 ms"
        );
        assert!(report.due(start + EVERY).is_none(), "a new window");
        let empty = report.due(start + 2 * EVERY).unwrap();
        assert_eq!(
            empty.to_string(),
            "program: 0 slots, 0 missed, made in - ms"
        );
    }
}
