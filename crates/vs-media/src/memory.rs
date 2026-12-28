//! What is recorded, kept on the disk, so that it goes on when the whole strih was started again.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};
use vs_api::SourceId;

use crate::Said;
use crate::disk::replace;

/// For how many seconds it is remembered (the owner, 23.12.2026): a strih that was switched off after the service
/// does not record at the next start.
const VALID: u64 = 15 * 60;
/// How often the time is written while something is recorded.
const EVERY: Duration = Duration::from_secs(60);
/// After this time it is written again when the disk did not take it.
const AGAIN: Duration = Duration::from_secs(2);

/// What is recorded.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Recorded {
    pub wanted: BTreeSet<SourceId>,
    /// The cameras among them that end with the program.
    pub with_program: BTreeSet<SourceId>,
    /// Since when the program is among them, in seconds since 1970. Not known from a version before 1.11.1.
    #[serde(default)]
    pub program_since: Option<u64>,
}

/// The same with the time when it was so, in seconds since 1970.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    at: u64,
    #[serde(flatten)]
    pub recorded: Recorded,
}

impl Entry {
    /// So it is now.
    pub fn of(recorded: Recorded) -> Self {
        let at = now();
        Self { at, recorded }
    }

    pub fn is_valid(&self) -> bool {
        self.is_valid_at(now())
    }

    fn is_valid_at(&self, now: u64) -> bool {
        now.abs_diff(self.at) <= VALID
    }
}

/// Writes it on a thread of its own: a slow disk must not hold the recorder.
pub(crate) struct Memory {
    to: Sender<Recorded>,
    /// Says nothing, only ends with the thread.
    ended: Receiver<()>,
    /// What was given last. After a start it is nothing, because the file can say something that is not so any more.
    last: Option<Recorded>,
    since: Instant,
}

impl Memory {
    /// Gives also what was recorded before, when it is still valid.
    pub fn open(path: PathBuf) -> io::Result<(Self, Option<Entry>)> {
        let before = load(&path).unwrap_or_else(|why| {
            warn!("what was recorded before cannot be read: {why}");
            None
        });
        let before = before.filter(|entry| entry.is_valid() && !entry.recorded.wanted.is_empty());
        if let Some(Entry { recorded, .. }) = &before {
            info!("recorded before the start: {:?}", recorded.wanted);
        }
        let (to, jobs) = channel();
        let (ends, ended) = channel::<()>();
        thread::Builder::new()
            .name("memory".into())
            .spawn(move || {
                write(&path, &jobs);
                drop(ends);
            })?;
        let memory = Self {
            to,
            ended,
            last: None,
            since: Instant::now(),
        };
        Ok((memory, before))
    }

    /// To be called again and again with what is recorded now.
    pub fn keep(&mut self, recorded: Recorded) {
        let is_old = !recorded.wanted.is_empty() && self.since.elapsed() >= EVERY;
        if self.last.as_ref() != Some(&recorded) || is_old {
            self.last = Some(recorded.clone());
            self.since = Instant::now();
            // The thread ends only with this value.
            let _ = self.to.send(recorded);
        }
    }

    /// Waits for the disk, at most `until` then.
    pub fn end(self, until: Instant) {
        drop(self.to);
        let _ = (self.ended).recv_timeout(until.saturating_duration_since(Instant::now()));
    }
}

fn write(path: &Path, jobs: &Receiver<Recorded>) {
    let mut said = Said::default();
    let mut not_written = None;
    loop {
        let next = match &not_written {
            None => jobs.recv().ok(),
            Some(_) => match jobs.recv_timeout(AGAIN) {
                Ok(newer) => Some(newer),
                Err(RecvTimeoutError::Timeout) => not_written.take(),
                Err(RecvTimeoutError::Disconnected) => None,
            },
        };
        let Some(mut recorded) = next else {
            return;
        };
        while let Ok(newer) = jobs.try_recv() {
            recorded = newer;
        }
        let entry = Entry::of(recorded);
        let trouble = store(path, &entry).err().map(|why| why.to_string());
        let trouble = trouble.unwrap_or_default();
        not_written = (!trouble.is_empty()).then_some(entry.recorded);
        if said.is_new(&trouble) {
            if trouble.is_empty() {
                info!("what is recorded is kept for the next start again");
            } else {
                warn!("what is recorded cannot be kept for the next start: {trouble}");
            }
        }
    }
}

fn load(path: &Path) -> io::Result<Option<Entry>> {
    match fs::read(path) {
        Ok(text) => Ok(Some(serde_json::from_slice(&text)?)),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(why) => Err(why),
    }
}

fn store(path: &Path, entry: &Entry) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    replace(path, &serde_json::to_vec(entry)?)
}

/// In seconds since 1970.
pub(crate) fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    fn program() -> Recorded {
        Recorded {
            wanted: ["cam2".into(), "program".into()].into(),
            with_program: ["cam2".into()].into(),
            program_since: Some(9_000),
        }
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(20)
    }

    #[test]
    fn it_is_valid_for_a_quarter_of_an_hour() {
        let entry = Entry {
            at: 10_000,
            recorded: program(),
        };
        // The clock of a computer that has just started can be a little behind.
        let valid = [9_099, 9_100, 10_000, 10_900, 10_901].map(|now| entry.is_valid_at(now));
        assert_eq!(valid, [false, true, true, true, false]);
    }

    #[test]
    fn what_was_recorded_is_there_after_a_start() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("state/recorded.json");
        let (mut memory, before) = Memory::open(path.clone()).unwrap();
        assert_eq!(before, None);
        memory.keep(program());
        memory.end(soon());

        let (mut memory, before) = Memory::open(path.clone()).unwrap();
        assert_eq!(before.unwrap().recorded, program());
        memory.keep(program());
        memory.keep(Recorded::default());
        memory.end(soon());
        assert_eq!(load(&path).unwrap().unwrap().recorded, Recorded::default());
        assert_eq!(Memory::open(path).unwrap().1, None, "nothing was recorded");
    }

    /// Otherwise the old one would be valid again at the next start.
    #[test]
    fn that_nothing_is_recorded_is_written_after_every_start() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("recorded.json");
        let at = now();
        let recorded = program();
        store(&path, &Entry { at, recorded }).unwrap();
        let (mut memory, _) = Memory::open(path.clone()).unwrap();
        memory.keep(Recorded::default());
        memory.end(soon());
        assert_eq!(load(&path).unwrap().unwrap().recorded, Recorded::default());
    }

    #[test]
    fn what_the_disk_did_not_take_is_written_when_it_does() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("state/recorded.json");
        // A file stands in the place of the folder.
        fs::write(folder.path().join("state"), "").unwrap();
        let (mut memory, _) = Memory::open(path.clone()).unwrap();
        memory.keep(program());
        thread::sleep(Duration::from_millis(300));
        fs::remove_file(folder.path().join("state")).unwrap();
        let end = soon();
        while load(&path).unwrap().is_none() {
            assert!(Instant::now() < end, "it is not written");
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(load(&path).unwrap().unwrap().recorded, program());
        memory.end(soon());
    }

    #[test]
    fn an_old_one_is_not_valid_and_a_damaged_one_is_left() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("recorded.json");
        let at = now() - VALID - 10;
        let recorded = program();
        store(&path, &Entry { at, recorded }).unwrap();
        assert_eq!(Memory::open(path.clone()).unwrap().1, None);
        fs::write(&path, "{").unwrap();
        assert_eq!(Memory::open(path.clone()).unwrap().1, None);
        // It can be from a version that did not write everything.
        let old = format!(
            r#"{{"at":{},"wanted":["program"],"withProgram":[]}}"#,
            now()
        );
        fs::write(&path, old).unwrap();
        let recorded = Memory::open(path).unwrap().1.unwrap().recorded;
        assert_eq!((recorded.wanted.len(), recorded.program_since), (1, None));
        // One that is not there is no trouble, one that cannot be read is.
        assert_eq!(load(&folder.path().join("no")).unwrap(), None);
        assert!(load(folder.path()).is_err());
    }

    #[test]
    fn the_time_is_written_again_only_while_something_is_recorded() {
        let (to, jobs) = channel();
        let (_ends, ended) = channel();
        let mut memory = Memory {
            to,
            ended,
            last: None,
            since: Instant::now(),
        };
        let mut writes = |recorded: Recorded, is_old: bool| {
            if is_old {
                memory.since = Instant::now().checked_sub(EVERY).unwrap();
            }
            memory.keep(recorded);
            jobs.try_iter().count()
        };
        // The first one after a start always.
        assert_eq!(writes(Recorded::default(), false), 1);
        assert_eq!(writes(Recorded::default(), true), 0);
        assert_eq!(writes(program(), false), 1);
        assert_eq!(writes(program(), false), 0);
        assert_eq!(writes(program(), true), 1);
        assert_eq!(writes(program(), false), 0);
        assert_eq!(writes(Recorded::default(), false), 1);
        assert_eq!(writes(Recorded::default(), true), 0);
    }
}
