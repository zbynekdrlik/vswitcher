//! The end of a thread that receives. A library may hold such a thread for ever, and it must not hold up the rest.

use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The shortest search of NDI takes one second, and nothing ends it before.
pub(crate) const RECEIVES: Duration = Duration::from_secs(2);

/// Waits until `thread`, which was told to stop, ends. After `long` it is left alone.
pub(crate) fn wait(thread: JoinHandle<()>, long: Duration) {
    let start = Instant::now();
    while !thread.is_finished() {
        if start.elapsed() >= long {
            let name = thread.thread().name().unwrap_or_default();
            tracing::warn!("{name} does not end, so it is left alone");
            return;
        }
        thread::sleep(Duration::from_millis(5));
    }
    // A panic of the thread is already in the log, and here nothing is left to save.
    let _ = thread.join();
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn a_thread_that_ends_is_awaited() {
        let over = Arc::new(AtomicBool::new(false));
        let ends = over.clone();
        let thread = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            ends.store(true, Ordering::SeqCst);
        });
        wait(thread, Duration::from_secs(20));
        assert!(over.load(Ordering::SeqCst));
    }

    #[test]
    fn a_thread_that_does_not_end_is_left_alone() {
        let (ends, never) = channel::<()>();
        let thread = thread::spawn(move || {
            let _ = never.recv();
        });
        let start = Instant::now();
        wait(thread, Duration::from_millis(100));
        assert!(start.elapsed() >= Duration::from_millis(100));
        drop(ends);
    }
}
