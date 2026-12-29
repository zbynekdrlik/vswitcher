//! Which picture goes into which slot of a file. A file has a picture for every slot, so that its sound stays with
//! the picture and every program counts its pictures right.

use rig_core::slots::Slot;
use thiserror::Error;

/// The clock of the box was set, or the recording stood still for so long that it looks the same: the graphics card
/// can hold everybody up while another program opens it. One file cannot hold such a step, so a new one has to begin.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("the clock of the box was set, or nothing went on for ten seconds")]
pub(crate) struct ClockWasSet;

/// What goes into the file next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Due {
    /// So many slots get the picture before once more.
    pub again: u64,
    /// After them the new picture gets its slot. Not when it came too late.
    pub new: bool,
}

#[derive(Debug)]
pub(crate) struct Slots {
    next: Slot,
    /// So many slots a picture may be late before the one before it takes its place.
    patience: u64,
    /// A step forward of so many slots is no delay any more. One back is never a delay, but a picture may come a
    /// little late.
    jump: u64,
}

impl Slots {
    /// Begins with the slot of the first picture.
    pub fn new(first: Slot, rate: u64) -> Self {
        Self {
            next: first,
            patience: rate,
            jump: 10 * rate,
        }
    }

    /// The slot that is filled next.
    pub fn next(&self) -> Slot {
        self.next
    }

    pub fn filled(&mut self) {
        self.next = self.next.next();
    }

    /// A picture of the slot came.
    pub fn picture(&self, slot: Slot) -> Result<Due, ClockWasSet> {
        self.check(slot)?;
        Ok(Due {
            again: slot.0.saturating_sub(self.next.0),
            new: slot >= self.next,
        })
    }

    /// No picture came, and it is the time of the slot `now`.
    pub fn nothing(&self, now: Slot) -> Result<Due, ClockWasSet> {
        self.check(now)?;
        Ok(Due {
            again: now.back(self.patience).0.saturating_sub(self.next.0),
            new: false,
        })
    }

    fn check(&self, slot: Slot) -> Result<(), ClockWasSet> {
        let usual = self.next.back(self.patience).0..=self.next.0 + self.jump;
        match usual.contains(&slot.0) {
            true => Ok(()),
            false => Err(ClockWasSet),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots() -> Slots {
        Slots::new(Slot(1000), 30)
    }

    const fn due(again: u64, new: bool) -> Due {
        Due { again, new }
    }

    #[test]
    fn every_slot_gets_a_picture() {
        let mut slots = slots();
        assert_eq!(slots.picture(Slot(1000)), Ok(due(0, true)), "the first");
        slots.filled();
        assert_eq!(slots.next(), Slot(1001));
        assert_eq!(slots.picture(Slot(1001)), Ok(due(0, true)), "the next one");
        assert_eq!(
            slots.picture(Slot(1004)),
            Ok(due(3, true)),
            "three are gone"
        );
        assert_eq!(slots.picture(Slot(1000)), Ok(due(0, false)), "too late");
    }

    #[test]
    fn without_pictures_the_file_goes_on_a_second_behind_the_clock() {
        let slots = slots();
        assert_eq!(slots.nothing(Slot(1000)), Ok(due(0, false)));
        assert_eq!(
            slots.nothing(Slot(1030)),
            Ok(due(0, false)),
            "it may come yet"
        );
        assert_eq!(slots.nothing(Slot(1031)), Ok(due(1, false)));
        assert_eq!(slots.nothing(Slot(1300)), Ok(due(270, false)));
    }

    #[test]
    fn a_clock_that_was_set_ends_the_file() {
        let slots = slots();
        for far in [969, 1301] {
            assert_eq!(slots.picture(Slot(far)), Err(ClockWasSet), "{far}");
            assert_eq!(slots.nothing(Slot(far)), Err(ClockWasSet), "{far}");
        }
        assert_eq!(slots.picture(Slot(970)), Ok(due(0, false)));
        assert_eq!(slots.picture(Slot(1300)), Ok(due(300, true)));
    }
}
