use std::time::{Duration, Instant};

const SECOND: Duration = Duration::from_secs(1);

/// Says once a second that a second has passed. It goes by the time and not by the slots, because a box that is too
/// slow leaves out always the same ones.
#[derive(Debug)]
pub(crate) struct Pulse {
    last: Instant,
}

impl Pulse {
    pub(crate) fn new(now: Instant) -> Self {
        Self { last: now }
    }

    pub(crate) fn is_due(&mut self, now: Instant) -> bool {
        let is_due = now.duration_since(self.last) >= SECOND;
        if is_due {
            self.last = now;
        }
        is_due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box that needs longer than a slot for each one makes only every second or third.
    #[test]
    fn it_comes_every_second_also_when_slots_are_missed() {
        let start = Instant::now();
        for step in 1..=3 {
            for first in 0..step {
                let mut pulse = Pulse::new(start);
                let slots = (first..300).step_by(step as usize);
                let at = |slot: u64| start + Duration::from_nanos(slot * 33_333_334);
                let times: Vec<_> = slots
                    .filter(|&slot| pulse.is_due(at(slot)))
                    .map(|slot| slot / 30)
                    .collect();
                assert!((8..=11).contains(&times.len()), "{step} {first}: {times:?}");
                let is_even = times.windows(2).all(|pair| pair[1] - pair[0] <= 2);
                assert!(is_even, "{step} {first}: {times:?}");
            }
        }
    }
}
