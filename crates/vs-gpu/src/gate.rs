//! For the tests: a card that does not get on with its work.

use std::sync::Arc;
use std::time::Duration;

use ash::vk;
use card_compute::{Kit, point};

use crate::card::Work;
use crate::kept::Home;

/// More than the card needs for what waited.
const LIMIT: Duration = Duration::from_secs(20);

/// Holds up everything of one kind that is handed to the card after it, until it is dropped.
pub(crate) struct Gate {
    home: Arc<Home>,
    /// The commands of the work that waits.
    _kit: Kit,
    work: Work,
    semaphore: vk::Semaphore,
}

impl Gate {
    pub(crate) fn close(home: &Arc<Home>, work: Work) -> Self {
        let card = &home.card;
        let mut kit = card.kit();
        let commands = kit.command_buffers(1).unwrap()[0];
        let mut kind =
            vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
        let info = vk::SemaphoreCreateInfo::default().push_next(&mut kind);
        // SAFETY: `info` lives through the call. The commands are new and do nothing, and what they wait for
        // lives until they are done.
        let semaphore = unsafe {
            let semaphore = card.device().create_semaphore(&info, None).unwrap();
            let job = card.begin(commands, None).unwrap();
            (card.submit(work, job, &[point(semaphore, 1)], &[])).unwrap();
            semaphore
        };
        Self {
            home: Arc::clone(home),
            _kit: kit,
            work,
            semaphore,
        }
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        let card = &self.home.card;
        let info = vk::SemaphoreSignalInfo::default()
            .semaphore(self.semaphore)
            .value(1);
        // SAFETY: nobody else signals it, and it is destroyed when the card no longer waits for it.
        unsafe {
            card.device().signal_semaphore(&info).unwrap();
            assert!(card.finished(self.work, LIMIT));
            card.device().destroy_semaphore(self.semaphore, None);
        }
    }
}
