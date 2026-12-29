//! The folder of the recordings: names that nobody has yet, the room, and a thread that writes.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, ErrorKind, Seek, SeekFrom, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use jiff::{SignedDuration, ZonedDateTime};
use rustix::fs::statvfs;
use tracing::warn;
use vs_api::{Recorded, SourceId};

use crate::held;

/// How the files are named: the time at which they were begun, by the clock on the wall.
pub(crate) const NAMED: &str = "%Y-%m-%d %H-%M-%S";
/// How many names are tried, each a second later than the one before.
const NAMES: i64 = 60;
/// How much is written to the disk at once.
const PIECE: usize = 1_000_000;
/// How many pieces of a file can wait for the disk. It is some seconds at the highest rate.
const WAITING: usize = 64;
/// How often what was written is made sure of. A power failure takes no more than that and a piece.
const SURE: Duration = Duration::from_secs(1);
/// A disk that takes longer for that is worth a line in the log.
const SLOW: Duration = Duration::from_millis(500);

/// After it was full for a recording, there has to be so much more before one begins.
pub(crate) const MORE: u64 = 1_000_000_000;

/// The bytes that are left on the disk, and whether that is enough for a recording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Room {
    /// The folder is not there.
    #[default]
    Away,
    Full(u64),
    Free(u64),
}

impl Room {
    /// What it is now, with so many bytes left, for a recording that leaves `kept` of them free.
    pub fn then(self, left: u64, kept: u64) -> Self {
        let least = match self {
            Self::Full(_) => kept + MORE,
            _ => kept,
        };
        if left < least {
            Self::Full(left)
        } else {
            Self::Free(left)
        }
    }

    pub fn left(self) -> u64 {
        match self {
            Self::Away => 0,
            Self::Full(left) | Self::Free(left) => left,
        }
    }
}

/// Where the files go.
pub(crate) trait Store: Send + Sync {
    /// The bytes that are left.
    fn left(&self) -> io::Result<u64>;
    /// Begins a file for the source. When its name is taken, it gets the one of the next second. A file that is
    /// there is never touched.
    fn begin(&self, source: &SourceId, start: &ZonedDateTime) -> io::Result<(Begun, Recorded)>;
    /// Writes a small file, or another one in its place, see [`replace`].
    fn replace(&self, name: &str, text: &[u8]) -> io::Result<()>;
}

/// Puts a file there as a whole: a power cut leaves the old one or the new one.
pub(crate) fn replace(path: &Path, text: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut file = File::create(&new)?;
    file.write_all(text)?;
    file.sync_all()?;
    fs::rename(&new, path)
}

/// A new file.
pub(crate) type Begun = Box<dyn Target + Send>;

pub(crate) struct Folder(PathBuf);

impl Folder {
    pub fn new(path: &Path) -> Self {
        Self(path.to_owned())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Store for Folder {
    fn left(&self) -> io::Result<u64> {
        let disk = statvfs(&self.0)?;
        Ok(disk.f_bavail * disk.f_frsize)
    }

    fn begin(&self, source: &SourceId, start: &ZonedDateTime) -> io::Result<(Begun, Recorded)> {
        for later in 0..NAMES {
            let named = start.saturating_add(SignedDuration::from_secs(later));
            let name = name(source, &named);
            let mut options = OpenOptions::new();
            let file = match options
                .write(true)
                .create_new(true)
                .open(self.0.join(&name))
            {
                Ok(file) => file,
                Err(taken) if taken.kind() == ErrorKind::AlreadyExists => continue,
                Err(why) => return Err(why),
            };
            // The name is in the folder also after a power failure.
            File::open(&self.0)?.sync_all()?;
            let recorded = Recorded {
                source: source.clone(),
                since: start.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
                file: name,
                repeated: 0,
            };
            return Ok((Box::new(file), recorded));
        }
        Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "all names are taken",
        ))
    }

    fn replace(&self, name: &str, text: &[u8]) -> io::Result<()> {
        replace(&self.0.join(name), text)
    }
}

fn name(source: &SourceId, start: &ZonedDateTime) -> String {
    let start = start.strftime(NAMED);
    match source.as_str() {
        // It has a name without a source.
        SourceId::PROGRAM => format!("{start}.mkv"),
        camera => format!("{start} {}.mkv", camera.replace('/', "-")),
    }
}

/// The names of the lists beside a recording of the program: for scripts, and for a program that edits.
pub(crate) fn lists(recording: &str) -> [String; 2] {
    let name = recording.strip_suffix(".mkv").unwrap_or(recording);
    ["json", "xml"].map(|kind| format!("{name} cuts.{kind}"))
}

/// What the thread of a file does with it.
pub(crate) trait Target {
    fn put(&self, bytes: &[u8], at: u64) -> io::Result<()>;
    /// Waits until everything is really there.
    fn make_sure(&self) -> io::Result<()>;
}

impl Target for File {
    fn put(&self, bytes: &[u8], at: u64) -> io::Result<()> {
        self.write_all_at(bytes, at)
    }

    fn make_sure(&self) -> io::Result<()> {
        self.sync_data()
    }
}

struct Piece {
    at: u64,
    bytes: Vec<u8>,
}

/// A file whose bytes a thread of its own writes. So a disk that is busy for a moment stops nobody.
pub(crate) struct Later {
    pieces: SyncSender<Piece>,
    failed: Arc<OnceLock<String>>,
    at: u64,
    end: u64,
}

/// Since when the disk works on one and the same thing. `None` while it has nothing to do.
#[derive(Default)]
pub(crate) struct Busy(Mutex<Option<Instant>>);

impl Busy {
    /// Whether the disk has worked on it for so long.
    pub fn is_for(&self, long: Duration) -> bool {
        held(&self.0).is_some_and(|since| since.elapsed() >= long)
    }

    pub fn with<T>(&self, work: impl FnOnce() -> T) -> T {
        *held(&self.0) = Some(Instant::now());
        let done = work();
        *held(&self.0) = None;
        done
    }
}

/// The thread that writes. It ends when the [`Later`] is gone and everything is on the disk.
pub(crate) struct Writing(JoinHandle<io::Result<()>>);

impl Later {
    /// Tells `busy` what the disk does.
    pub fn new(file: Begun, busy: Arc<Busy>) -> io::Result<(BufWriter<Self>, Writing)> {
        let (pieces, waiting) = sync_channel(WAITING);
        let failed = Arc::new(OnceLock::new());
        let thread = thread::Builder::new().name("disk".into()).spawn({
            let failed = Arc::clone(&failed);
            move || {
                let written = write(&*file, &waiting, SURE, &busy);
                if let Err(why) = &written {
                    // Before the queue goes, so that whoever finds it gone finds the reason, too.
                    let _ = failed.set(why.to_string());
                }
                written
            }
        })?;
        let later = Self {
            pieces,
            failed,
            at: 0,
            end: 0,
        };
        Ok((BufWriter::with_capacity(PIECE, later), Writing(thread)))
    }
}

impl Writing {
    pub fn end(self) -> io::Result<()> {
        let ended = self.0.join();
        ended.unwrap_or_else(|_| Err(io::Error::other("the thread of the disk is gone")))
    }
}

/// Writes what comes, and makes sure of it at the end and `every` so often.
fn write(
    file: &dyn Target,
    pieces: &Receiver<Piece>,
    every: Duration,
    busy: &Busy,
) -> io::Result<()> {
    let mut sure = Instant::now();
    for Piece { at, bytes } in pieces {
        busy.with(|| file.put(&bytes, at))?;
        if sure.elapsed() >= every {
            let start = Instant::now();
            busy.with(|| file.make_sure())?;
            let took = start.elapsed();
            if (SLOW..).contains(&took) {
                warn!("the disk took {} ms", took.as_millis());
            }
            sure = Instant::now();
        }
    }
    busy.with(|| file.make_sure())
}

impl Write for Later {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let piece = Piece {
            at: self.at,
            bytes: bytes.to_vec(),
        };
        if self.pieces.send(piece).is_err() {
            let why = self.failed.get().map_or("the disk is gone", String::as_str);
            return Err(io::Error::other(why.to_owned()));
        }
        self.at += bytes.len() as u64;
        self.end = self.end.max(self.at);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Later {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.end.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or_else(|| io::Error::from(ErrorKind::InvalidInput))?;
        Ok(self.at)
    }
}

/// A disk that stands still for as long as a test holds its gate, and that is broken when the gate says so.
#[cfg(test)]
pub(crate) mod standing {
    use super::*;

    pub(crate) struct Standing<T> {
        pub on: T,
        pub gate: Arc<Mutex<bool>>,
    }

    impl<T> Standing<T> {
        fn pass(&self) -> io::Result<()> {
            let is_broken = *held(&self.gate);
            match is_broken {
                true => Err(io::Error::other("the disk is broken")),
                false => Ok(()),
            }
        }
    }

    impl Target for Standing<Begun> {
        fn put(&self, bytes: &[u8], at: u64) -> io::Result<()> {
            self.pass()?;
            self.on.put(bytes, at)
        }

        fn make_sure(&self) -> io::Result<()> {
            self.pass()?;
            self.on.make_sure()
        }
    }

    impl Store for Standing<Folder> {
        fn left(&self) -> io::Result<u64> {
            self.on.left()
        }

        fn begin(&self, source: &SourceId, start: &ZonedDateTime) -> io::Result<(Begun, Recorded)> {
            self.pass()?;
            let (on, recorded) = self.on.begin(source, start)?;
            let gate = Arc::clone(&self.gate);
            Ok((Box::new(Standing { on, gate }), recorded))
        }

        fn replace(&self, name: &str, text: &[u8]) -> io::Result<()> {
            self.pass()?;
            self.on.replace(name, text)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use tempfile::tempdir;

    use super::*;

    fn at(time: &str) -> ZonedDateTime {
        time.parse().unwrap()
    }

    #[test]
    fn a_name_that_is_taken_becomes_the_one_of_the_next_second() {
        let dir = tempdir().unwrap();
        let folder = Folder::new(dir.path());
        let start = at("2026-12-20T09:59:59+01:00[Europe/Bratislava]");
        let begin = |source: &str| {
            let (file, recorded) = folder.begin(&source.into(), &start).unwrap();
            file.put(recorded.file.as_bytes(), 0).unwrap();
            assert_eq!(recorded.source, source.into());
            assert_eq!(recorded.since, "2026-12-20T09:59:59+01:00");
            recorded.file
        };
        assert_eq!(begin("program"), "2026-12-20 09-59-59.mkv");
        assert_eq!(begin("program"), "2026-12-20 10-00-00.mkv");
        assert_eq!(begin("cam2"), "2026-12-20 09-59-59 cam2.mkv");
        assert_eq!(begin("a/b"), "2026-12-20 09-59-59 a-b.mkv");
        for name in ["2026-12-20 09-59-59.mkv", "2026-12-20 10-00-00.mkv"] {
            let content = fs::read_to_string(dir.path().join(name)).unwrap();
            assert_eq!(content, name, "nothing was written over");
        }
    }

    #[test]
    fn it_does_not_look_for_a_name_for_ever() {
        let dir = tempdir().unwrap();
        let folder = Folder::new(dir.path());
        let start = at("2026-12-20T10:00:00+01:00[Europe/Bratislava]");
        for _ in 0..NAMES {
            folder.begin(&"program".into(), &start).unwrap();
        }
        let why = folder.begin(&"program".into(), &start).err().unwrap();
        assert_eq!(why.kind(), ErrorKind::AlreadyExists);
    }

    #[test]
    fn a_folder_that_is_not_there_is_not_made() {
        let dir = tempdir().unwrap();
        let folder = Folder::new(&dir.path().join("disk"));
        let start = at("2026-12-20T10:00:00+01:00[Europe/Bratislava]");
        let why = folder.begin(&"program".into(), &start).err().unwrap();
        assert_eq!(why.kind(), ErrorKind::NotFound, "the disk may be away");
        let why = folder.left().unwrap_err();
        assert_eq!(why.kind(), ErrorKind::NotFound);
        assert!(Folder::new(dir.path()).left().unwrap() > 0);
    }

    #[test]
    fn a_small_file_is_put_there_as_a_whole() {
        let dir = tempdir().unwrap();
        let folder = Folder::new(dir.path());
        for text in ["what is long", "short"] {
            folder
                .replace("10-00-00 cuts.json", text.as_bytes())
                .unwrap();
            let files = fs::read_dir(dir.path()).unwrap();
            let files: Vec<_> = files.map(|file| file.unwrap().path()).collect();
            assert_eq!(files, [dir.path().join("10-00-00 cuts.json")]);
            assert_eq!(fs::read_to_string(&files[0]).unwrap(), text);
        }
        let away = Folder::new(&dir.path().join("disk"));
        let why = away.replace("10-00-00 cuts.json", b"").unwrap_err();
        assert_eq!(why.kind(), ErrorKind::NotFound, "the disk may be away");
    }

    #[test]
    fn a_full_disk_needs_more_room_to_begin_again() {
        const KEPT: u64 = 7_000_000_000;
        let mut room = Room::Away;
        assert_eq!(room.left(), 0);
        for (left, is_full) in [
            (KEPT, false),
            (KEPT - 1, true),
            (KEPT, true),
            (KEPT + 999_999_999, true),
            (KEPT + 1_000_000_000, false),
            (KEPT, false),
        ] {
            room = room.then(left, KEPT);
            assert_eq!(room.left(), left);
            assert_eq!(room == Room::Full(left), is_full, "{room:?}");
            assert_eq!(room == Room::Free(left), !is_full, "{room:?}");
        }
    }

    #[test]
    fn what_is_written_later_is_the_same_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("file");
        let (mut later, writing) =
            Later::new(Box::new(File::create(&path).unwrap()), Arc::default()).unwrap();
        later.write_all(b"0123456789").unwrap();
        assert_eq!(later.seek(SeekFrom::Start(2)).unwrap(), 2);
        later.write_all(b"ab").unwrap();
        assert_eq!(later.seek(SeekFrom::Current(1)).unwrap(), 5);
        later.write_all(b"c").unwrap();
        assert_eq!(later.seek(SeekFrom::End(-1)).unwrap(), 9);
        later.write_all(b"de").unwrap();
        assert_eq!(later.stream_position().unwrap(), 11);
        let before = later.seek(SeekFrom::End(-12)).unwrap_err();
        assert_eq!(before.kind(), ErrorKind::InvalidInput);
        later.flush().unwrap();
        drop(later);
        writing.end().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"01ab4c678de");
    }

    /// Counts how often somebody made sure of it.
    #[derive(Default)]
    struct Counting(Cell<u32>);

    impl Target for Counting {
        fn put(&self, _: &[u8], _: u64) -> io::Result<()> {
            Ok(())
        }

        fn make_sure(&self) -> io::Result<()> {
            self.0.set(self.0.get() + 1);
            Ok(())
        }
    }

    #[test]
    fn what_was_written_is_made_sure_of_now_and_then() {
        let times = |every| {
            let (to, pieces) = sync_channel(WAITING);
            for at in 0..5 {
                to.send(Piece { at, bytes: vec![1] }).unwrap();
            }
            drop(to);
            let target = Counting::default();
            write(&target, &pieces, every, &Busy::default()).unwrap();
            target.0.get()
        };
        assert_eq!(times(Duration::ZERO), 5 + 1);
        assert_eq!(times(Duration::from_secs(3600)), 1, "only at the end");
    }

    #[test]
    fn the_disk_is_busy_as_long_as_it_works_on_one_thing() {
        let busy = Busy::default();
        assert!(!busy.is_for(Duration::ZERO));
        busy.with(|| {
            assert!(busy.is_for(Duration::ZERO));
            assert!(!busy.is_for(Duration::from_secs(60)));
        });
        assert!(!busy.is_for(Duration::ZERO));
    }

    #[test]
    fn the_one_who_writes_learns_why_it_failed() {
        // Every write to it says that the disk is full.
        let full = OpenOptions::new().write(true).open("/dev/full").unwrap();
        let (mut later, writing) = Later::new(Box::new(full), Arc::default()).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let why = loop {
            if let Err(why) = later.write_all(b"x") {
                break why;
            }
            assert!(Instant::now() < end, "it is never told");
        };
        assert!(why.to_string().contains("No space left"), "{why}");
        let why = writing.end().unwrap_err();
        assert_eq!(why.kind(), ErrorKind::StorageFull);
    }
}
