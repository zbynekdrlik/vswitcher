use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crate::card::Work;
use crate::kept::Home;
use crate::kit::Kit;

/// How long letting go of the card waits for its last work.
pub(crate) const LAST_WORK: Duration = Duration::from_secs(1);

/// What the card may still use for one kind of work. Dropping it gives nothing back. The card reads the
/// pictures in `P`, or writes them.
pub(crate) struct InUse<P> {
    work: Work,
    things: ManuallyDrop<Things<P>>,
}

/// In the order in which they are given back.
struct Things<P> {
    _kit: Kit,
    _pictures: P,
    home: Arc<Home>,
}

impl<P: Send + 'static> InUse<P> {
    pub(crate) fn new(work: Work, kit: Kit, pictures: P, home: &Arc<Home>) -> Self {
        let things = ManuallyDrop::new(Things {
            _kit: kit,
            _pictures: pictures,
            home: Arc::clone(home),
        });
        Self { work, things }
    }

    /// Gives everything back when the card is done with it. For a card that hangs a thread does the
    /// waiting: destroying what the card may still use is not allowed, and waiting longer would hold up the
    /// one who lets go.
    pub(crate) fn let_go(self) {
        let card = &self.things.home.card;
        if card.finished(self.work, LAST_WORK) {
            drop(ManuallyDrop::into_inner(self.things));
        } else {
            self.leave();
        }
    }

    /// The same for a card that hangs, by one who cannot wait at all.
    pub(crate) fn leave(self) {
        let card = &self.things.home.card;
        tracing::error!(card = card.name, work = ?self.work, "the card hangs, its memory stays taken");
        let waiting = thread::Builder::new()
            .name("hanging-card".into())
            .spawn(move || {
                self.give_back();
                tracing::info!("the card that hung is done");
            });
        if let Err(e) = waiting {
            tracing::error!("nobody waits for the card, its memory is lost: {e}");
        }
    }

    /// Waits for the card, for ever if it must be, and only then gives everything back.
    pub(crate) fn give_back(self) {
        while !self.things.home.card.finished(self.work, LAST_WORK) {
            // Not every failure of the wait takes its time.
            thread::sleep(Duration::from_millis(100));
        }
        drop(ManuallyDrop::into_inner(self.things));
    }
}
