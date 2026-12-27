use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use tracing::{error, info, warn};
use vs_core::{LutFiles, Stored};

/// How long a disk may take before it is told. One that is busy with recordings can need seconds.
const PATIENCE: Duration = Duration::from_secs(5);
/// How soon a write that failed is tried again.
const AGAIN: Duration = Duration::from_secs(2);
/// How long the end of vswitcher waits for what is not on the disk yet. There is no program for so long, and it is
/// started again only then.
const LAST: Duration = Duration::from_secs(2);

/// Stores settings on a thread of its own: a slow disk must not hold a cut. Only the newest ones count.
pub(crate) struct Saves {
    /// `None` only at the end.
    to: Option<Sender<Save>>,
    /// Says nothing, only ends with the thread.
    ended: Receiver<()>,
    disk: Arc<OnDisk>,
    /// The number of the newest settings.
    newest: u64,
    /// The number of those that were on the disk at the last look.
    seen: u64,
    /// Since when something waits for the disk and nothing gets there.
    waits: Option<Instant>,
    /// It was told that something does not get there. It holds until the newest settings are there.
    is_told: bool,
}

/// Settings on their way to the disk.
struct Save {
    number: u64,
    stored: Stored,
}

#[derive(Default)]
struct OnDisk {
    /// The number of the settings that are there.
    number: AtomicU64,
    /// The last write failed.
    failed: AtomicBool,
}

impl Saves {
    /// `luts` knows what is in the files of the LUTs. `is_unread`: there are settings which could not be read, or not
    /// all of them could be used. They are kept.
    pub(crate) fn start(
        path: PathBuf,
        mut luts: LutFiles,
        is_unread: bool,
    ) -> std::io::Result<Self> {
        let (to, jobs) = channel();
        let disk = Arc::<OnDisk>::default();
        let (ends, ended) = channel::<()>();
        thread::Builder::new().name("settings".into()).spawn({
            let disk = Arc::clone(&disk);
            move || {
                run(&path, &mut luts, is_unread, &jobs, &disk);
                drop(ends);
            }
        })?;
        Ok(Self {
            to: Some(to),
            ended,
            disk,
            newest: 0,
            seen: 0,
            waits: None,
            is_told: false,
        })
    }

    pub(crate) fn save(&mut self, stored: Stored) {
        self.newest += 1;
        self.waits.get_or_insert_with(Instant::now);
        let number = self.newest;
        if let Some(to) = &self.to {
            // The thread ends only with this value.
            let _ = to.send(Save { number, stored });
        }
    }

    /// Whether what was changed does not get to the disk. To be asked again and again.
    pub(crate) fn do_not_get_there(&mut self) -> bool {
        let there = self.disk.number.load(Ordering::Relaxed);
        if there != self.seen {
            self.seen = there;
            self.waits = (there != self.newest).then(Instant::now);
        }
        let is_late = self.waits.is_some_and(|since| since.elapsed() >= PATIENCE);
        let holds = self.is_told && self.waits.is_some();
        self.is_told = is_late || holds || self.disk.failed.load(Ordering::Relaxed);
        self.is_told
    }
}

/// What waits is still written, if the disk takes it.
impl Drop for Saves {
    fn drop(&mut self) {
        self.to = None;
        if let Err(RecvTimeoutError::Timeout) = self.ended.recv_timeout(LAST) {
            warn!("the disk does not answer, the last changes of the settings may be lost");
        }
    }
}

fn run(
    path: &Path,
    luts: &mut LutFiles,
    mut is_unread: bool,
    jobs: &Receiver<Save>,
    disk: &OnDisk,
) {
    let mut store = |stored: &Stored| {
        // First, so that the settings never speak of a LUT that is not there. One that cannot be written holds nothing
        // else: after a crash what is on air has to be right.
        let written = luts.write(&stored.lut_tables);
        let of_these = written.is_err().then(|| stored.clone().with_luts_of(luts));
        let stored = of_these.as_ref().unwrap_or(stored);
        if !is_unread {
            stored.save(path)?;
        } else if let Some(kept) = stored.save_beside(path)? {
            let kept = kept.display();
            warn!("the settings that could not be read are kept as {kept}");
        }
        is_unread = false;
        // Everything is stored also when a file too many stays.
        if let Err(e) = luts.clean(&stored.lut_tables) {
            warn!("the file of a deleted LUT stays: {e}");
        }
        written
    };
    while let Ok(mut save) = jobs.recv() {
        let mut is_end = false;
        loop {
            while let Ok(newer) = jobs.try_recv() {
                save = newer;
            }
            match store(&save.stored) {
                Ok(()) => {
                    disk.number.store(save.number, Ordering::Relaxed);
                    if disk.failed.swap(false, Ordering::Relaxed) {
                        info!("settings are stored again");
                    }
                    break;
                }
                Err(e) if is_end => {
                    return error!("the last changes of the settings are lost: {e}");
                }
                Err(e) => {
                    if !disk.failed.swap(true, Ordering::Relaxed) {
                        error!("settings are not stored, it is tried again and again: {e}");
                    }
                }
            }
            match jobs.recv_timeout(AGAIN) {
                Ok(newer) => save = newer,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => is_end = true,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_told_it_holds_until_the_newest_are_there() {
        let (_, ended) = channel();
        let mut saves = Saves {
            to: None,
            ended,
            disk: Arc::default(),
            newest: 7,
            seen: 0,
            waits: Some(Instant::now()),
            is_told: false,
        };
        assert!(!saves.do_not_get_there());
        saves.waits = Instant::now().checked_sub(PATIENCE);
        assert!(saves.do_not_get_there());
        saves.disk.number.store(6, Ordering::Relaxed);
        assert!(saves.do_not_get_there(), "the newest are not there");
        saves.disk.number.store(7, Ordering::Relaxed);
        assert!(!saves.do_not_get_there());
    }
}
