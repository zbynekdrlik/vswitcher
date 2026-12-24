//! The end of the inputs. A library may hold the thread of one for ever, and it must not hold up the rest.

use std::sync::OnceLock;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The shortest search of NDI takes one second, and nothing ends it before.
pub(crate) const RECEIVES: Duration = Duration::from_millis(1500);

/// All inputs of an engine share one: the first that is dropped tells it to all of them, so that they end at once.
#[derive(Debug, Default)]
pub struct Ending {
    told: OnceLock<Instant>,
}

impl Ending {
    pub(crate) fn is_told(&self) -> bool {
        self.told.get().is_some()
    }

    /// Tells it, and waits until `thread` ends. It is left alone `long` after the end was told first.
    pub(crate) fn wait(&self, thread: JoinHandle<()>, long: Duration) {
        let told = self.told.get_or_init(Instant::now);
        while !thread.is_finished() {
            if told.elapsed() >= long {
                let name = thread.thread().name().unwrap_or_default();
                tracing::warn!("{name} does not end, so it is left alone");
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        // A panic of the thread is already in the log, and here nothing is left to save.
        let _ = thread.join();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn a_thread_that_ends_is_awaited() {
        let ending = Arc::new(Ending::default());
        let over = Arc::new(AtomicBool::new(false));
        let (told, ends) = (ending.clone(), over.clone());
        let thread = thread::spawn(move || {
            while !told.is_told() {
                thread::sleep(Duration::from_millis(1));
            }
            thread::sleep(Duration::from_millis(50));
            ends.store(true, Ordering::SeqCst);
        });
        assert!(!ending.is_told());
        ending.wait(thread, Duration::from_secs(20));
        assert!(over.load(Ordering::SeqCst));
    }

    #[test]
    fn threads_that_do_not_end_are_left_alone_together() {
        let long = Duration::from_millis(500);
        let ending = Ending::default();
        let (ends, never) = channel::<()>();
        let first = thread::spawn(move || {
            let _ = never.recv();
        });
        let (ends_too, never) = channel::<()>();
        let second = thread::spawn(move || {
            let _ = never.recv();
        });
        let start = Instant::now();
        ending.wait(first, long);
        assert!(start.elapsed() >= long);
        ending.wait(second, long);
        assert!(start.elapsed() < long * 2);
        drop((ends, ends_too));
    }
}
