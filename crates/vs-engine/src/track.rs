use std::collections::VecDeque;

use vs_api::Signal;
use vs_grid::Slot;

/// What happened to the pictures of one camera since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// Slots that showed a new picture.
    pub new: u64,
    /// Slots that had to show the last picture again.
    pub repeated: u64,
    /// Pictures that were never shown: they came after their turn, or another took their place.
    pub dropped: u64,
    /// Those of them whose slot has got a newer one: the camera sends more than the program takes.
    pub surplus: u64,
    /// Pictures whose stamp was far from our clock.
    pub off_clock: u64,
}

/// The pictures of one camera, put on the grid. It answers which of them belongs to a slot, and
/// repeats the last one when that has not come. `P` is a decoded picture or a handle of it; the
/// track lets go of it as soon as no slot can need it.
#[derive(Debug)]
pub struct Track<P> {
    rate: u64,
    /// Pictures that wait for their slot, the oldest first.
    waiting: VecDeque<(Slot, P)>,
    shown: Option<(Slot, P)>,
    /// The slot asked for last.
    wanted: Option<Slot>,
    /// Slots since the last new picture.
    silent: u64,
    /// The last slots, one bit each, the newest lowest: whether it missed its own picture.
    misses: u64,
    late: bool,
    /// A picture off our clock came since the last slot.
    off_clock: bool,
    /// The last picture was older than the one on air.
    older: bool,
    counts: Counts,
}

impl<P> Track<P> {
    /// `rate` is the number of slots in a second, at most 64.
    pub fn new(rate: u64) -> Self {
        assert!((1..=64).contains(&rate), "{rate} slots in a second");
        Self {
            rate,
            waiting: VecDeque::new(),
            shown: None,
            wanted: None,
            silent: 0,
            misses: 0,
            late: false,
            off_clock: false,
            older: false,
            counts: Counts::default(),
        }
    }

    /// Takes a picture captured in `slot`, at the time when the slot `now` lasts.
    pub fn put(&mut self, slot: Slot, now: Slot, picture: P) {
        // Without a common clock no place on the grid is right. A picture in the wrong place is
        // still better than none, so it goes on at the next slot.
        let on_clock = slot <= now.next() && slot >= now.back(self.rate);
        let slot = if on_clock {
            slot
        } else {
            self.counts.off_clock += 1;
            self.off_clock = true;
            self.wanted.map_or(now, Slot::next)
        };
        let older = self.shown.as_ref().is_some_and(|(shown, _)| slot <= *shown);
        let again = std::mem::replace(&mut self.older, older);
        if older && !again {
            self.counts.dropped += 1;
            return;
        }
        if older {
            // One can be a straggler. Two in a row mean that the clock of the camera was set back.
            self.set_back(slot);
        }
        let at = self.waiting.partition_point(|(s, _)| *s < slot);
        match self.waiting.get_mut(at) {
            Some(same) if same.0 == slot => {
                same.1 = picture;
                self.counts.dropped += 1;
                self.counts.surplus += 1;
            }
            _ => self.waiting.insert(at, (slot, picture)),
        }
    }

    /// The picture for the slot `wanted`: its own, or the last one before it. None until the first
    /// picture comes.
    pub fn take(&mut self, wanted: Slot) -> Option<&P> {
        if self.wanted.is_some_and(|last| wanted < last) {
            self.set_back(wanted);
        }
        self.wanted = Some(wanted);
        let due = self.waiting.partition_point(|(s, _)| *s <= wanted);
        let newest = self.waiting.drain(..due).next_back();
        self.counts.dropped += due.saturating_sub(1) as u64;
        let off_clock = std::mem::take(&mut self.off_clock);
        if let Some(new) = newest {
            if self.shown.is_none() || self.is_lost() {
                // What was before the break says nothing about the camera now.
                self.misses = 0;
                self.late = false;
            }
            self.silent = 0;
            self.counts.new += 1;
            self.note(new.0 != wanted || off_clock);
            self.shown = Some(new);
        } else if self.shown.is_some() {
            self.silent += 1;
            self.counts.repeated += 1;
            self.note(true);
        }
        self.shown.as_ref().map(|(_, picture)| picture)
    }

    pub fn signal(&self) -> Signal {
        match () {
            () if self.shown.is_none() => Signal::Off,
            () if self.is_lost() => Signal::Lost,
            () if self.late => Signal::Late,
            () => Signal::Ok,
        }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// The slots asked for since the last new picture.
    pub fn silence(&self) -> u64 {
        self.silent
    }

    /// Half a second without a new picture.
    fn is_lost(&self) -> bool {
        self.silent >= self.rate.div_ceil(2)
    }

    /// One missed slot is no news. A tenth of a second within one second is, until a whole second
    /// is clean.
    fn note(&mut self, missed: bool) {
        let second = u64::MAX >> (64 - self.rate);
        self.misses = ((self.misses << 1) + u64::from(missed)) & second;
        let missed = u64::from(self.misses.count_ones());
        self.late = missed >= self.rate.div_ceil(10) || (self.late && missed > 0);
    }

    /// A clock was set back, and the next picture belongs to `next`. The places given by the old time mean
    /// nothing now; the picture on air stays.
    fn set_back(&mut self, next: Slot) {
        self.counts.dropped += self.waiting.len() as u64;
        self.waiting.clear();
        if let Some((slot, _)) = &mut self.shown {
            *slot = next.back(1);
        }
    }
}
