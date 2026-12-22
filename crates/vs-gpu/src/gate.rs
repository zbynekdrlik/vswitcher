//! For the tests: a card that does not get on with its work.

use std::sync::Arc;

use ash::vk;

use crate::card::{Work, held, timeline};
use crate::kept::Home;

/// Holds up everything of one kind that is handed to the card after it, until it is dropped.
pub(crate) struct Gate {
    home: Arc<Home>,
    work: Work,
    semaphore: vk::Semaphore,
}

impl Gate {
    pub(crate) fn close(home: &Arc<Home>, work: Work) -> Self {
        let home = Arc::clone(home);
        let card = &home.card;
        let semaphore = timeline(&card.device).unwrap();
        let lane = card.lane(work);
        let mut submitted = held(&lane.submitted);
        let number = *submitted + 1;
        let on = |semaphore, value| {
            [vk::SemaphoreSubmitInfo::default()
                .semaphore(semaphore)
                .value(value)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)]
        };
        let (wait, signal) = (on(semaphore, 1), on(lane.timeline, number));
        let info = vk::SubmitInfo2::default()
            .wait_semaphore_infos(&wait)
            .signal_semaphore_infos(&signal);
        // SAFETY: the lock keeps others off the queue, the number is the next one, and the semaphore lives
        // until the queue no longer waits for it.
        unsafe {
            card.device
                .queue_submit2(*held(&lane.queue), &[info], vk::Fence::null())
                .unwrap();
        }
        *submitted = number;
        drop(submitted);
        Self {
            home,
            work,
            semaphore,
        }
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        let device = &self.home.card.device;
        let info = vk::SemaphoreSignalInfo::default()
            .semaphore(self.semaphore)
            .value(1);
        // SAFETY: the semaphore is destroyed when the queue no longer waits for it, and the lock keeps others
        // off the queue.
        unsafe {
            device.signal_semaphore(&info).unwrap();
            let queue = held(&self.home.card.lane(self.work).queue);
            device.queue_wait_idle(*queue).unwrap();
            device.destroy_semaphore(self.semaphore, None);
        }
    }
}
