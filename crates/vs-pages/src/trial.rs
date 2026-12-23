use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use tracing::warn;

/// Whether Chromium can draw on the graphics card. Without it, it can take the whole program with it, so a file
/// says so: it is there from the first page until the first picture. A start that finds it draws on the
/// processor, and the one after that tries the card again.
pub(crate) struct Trial {
    file: PathBuf,
    begun: AtomicBool,
    passed: AtomicBool,
}

impl Trial {
    /// The file is in this directory.
    pub(crate) fn new(store: &Path) -> Self {
        Self {
            file: store.join("card-in-doubt"),
            begun: AtomicBool::new(false),
            passed: AtomicBool::new(false),
        }
    }

    /// Whether nothing came over the card the last time. Only the first who asks hears it.
    pub(crate) fn failed_last_time(&self) -> bool {
        std::fs::remove_file(&self.file).is_ok()
    }

    /// The first page is opened now.
    pub(crate) fn begin(&self) {
        if !self.begun.swap(true, Ordering::Relaxed) {
            self.fail();
        }
    }

    /// A picture came over the card.
    pub(crate) fn pass(&self) {
        if !self.passed.swap(true, Ordering::Relaxed) {
            self.failed_last_time();
        }
    }

    /// The pictures of the card are of no use.
    pub(crate) fn fail(&self) {
        if let Err(why) = std::fs::write(&self.file, "") {
            warn!("{} cannot be written: {why}", self.file.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_a_start_without_a_picture_the_processor_draws_once() {
        let store = tempfile::tempdir().unwrap();
        let start = || Trial::new(store.path());
        assert!(!start().failed_last_time(), "nothing is known yet");
        // Before the first page nobody can expect a picture.
        drop(start());
        assert!(!start().failed_last_time());
        start().begin();
        assert!(start().failed_last_time());
        assert!(!start().failed_last_time(), "the card is tried again");
    }

    #[test]
    fn one_picture_is_enough_until_they_are_of_no_use() {
        let store = tempfile::tempdir().unwrap();
        let trial = Trial::new(store.path());
        trial.begin();
        trial.pass();
        trial.begin();
        assert!(!Trial::new(store.path()).failed_last_time());
        trial.fail();
        trial.pass();
        assert!(Trial::new(store.path()).failed_last_time());
    }
}
