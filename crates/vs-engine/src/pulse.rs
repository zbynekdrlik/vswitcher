use std::time::Instant;

use vs_grid::{Grid, Slot};

/// Says once a second that a second has passed.
#[derive(Debug)]
pub(crate) struct Pulse {
    grid: Grid,
}

impl Pulse {
    pub(crate) fn new(grid: Grid) -> Self {
        Self { grid }
    }

    pub(crate) fn is_due(&mut self, slot: Slot, _now: Instant) -> bool {
        slot.0.is_multiple_of(self.grid.rate())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// A box that needs longer than a slot for each one makes only every second or third.
    #[test]
    fn it_comes_every_second_also_when_slots_are_missed() {
        let grid = Grid::new(30.try_into().unwrap());
        let start = Instant::now();
        for step in 1..=3 {
            for first in 0..step {
                let mut pulse = Pulse::new(grid);
                let slots = (first..300).step_by(step as usize);
                let at = |slot: u64| start + Duration::from_nanos(slot * 33_333_334);
                let times: Vec<_> = slots
                    .filter(|&slot| pulse.is_due(Slot(slot), at(slot)))
                    .map(|slot| slot / 30)
                    .collect();
                assert!((8..=11).contains(&times.len()), "{step} {first}: {times:?}");
                let is_even = times.windows(2).all(|pair| pair[1] - pair[0] <= 2);
                assert!(is_even, "{step} {first}: {times:?}");
            }
        }
    }
}
