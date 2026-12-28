//! Makes room on the disk: when too little is free, the oldest recordings go, also while others are being written.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jiff::civil::{Date, DateTime};
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use signal_hook::consts::SIGIO;
use tracing::{info, warn};

use crate::alone::is_alone;
use crate::disk::{Folder, MORE, NAMED, Store};
use crate::{Said, held};

/// A recording of the program that is as long is a service, when it has as many bytes in an hour. Our own long trials
/// show a picture that stands still, and their files are much smaller.
const SERVICE: (SignedDuration, u64) = (SignedDuration::from_hours(1), 5_000_000_000);
/// So many services always stay, and everything since the day of the first of them. One that is being recorded is not
/// among them yet.
const SERVICES: usize = 2;
/// Files that follow each other within so long are one recording.
const GAP: SignedDuration = SignedDuration::from_mins(5);
/// A file that was written so lately stays.
const QUIET: SignedDuration = SignedDuration::from_hours(1);
/// No file takes longer. One that seems to had a wrong clock, or somebody touched it.
const LONGEST: SignedDuration = SignedDuration::from_hours(24);

/// How often it is looked whether there is enough room.
const EVERY: Duration = Duration::from_secs(5);
/// How long the disk may take until a deleted file has given its room.
const WAIT: Duration = Duration::from_secs(10);

/// A file as it lies in the folder.
#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub name: String,
    pub bytes: u64,
    /// When it was written the last time.
    pub written: Timestamp,
    /// With a second name somewhere, deleting this one gives no room.
    pub names: u64,
}

/// A recording that may go.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Old {
    name: String,
    bytes: u64,
    /// What lies beside it and is worth nothing without it.
    lists: Vec<String>,
}

/// A recording, by its name.
struct Taken<'a> {
    file: &'a Found,
    start: ZonedDateTime,
    is_camera: bool,
    /// Nobody has written it for a while.
    is_quiet: bool,
}

impl<'a> Taken<'a> {
    /// Nothing when the file is no recording of vswitcher or when its times cannot be right.
    fn of(file: &'a Found, now: &ZonedDateTime) -> Option<Self> {
        let (at, camera) = file.name.strip_suffix(".mkv")?.split_at_checked(19)?;
        let is_camera = !camera.is_empty();
        // Somebody may keep a cut of their own beside the recording and name it after it.
        if is_camera && !is_a_camera(camera) {
            return None;
        }
        let start = DateTime::strptime(NAMED, at).ok()?;
        let start = start.to_zoned_datetime(now.time_zone().clone()).ok()?;
        let took = file.written.duration_since(start.timestamp());
        let since = now.timestamp().duration_since(file.written);
        let is_right = (SignedDuration::ZERO..=LONGEST).contains(&took) && !since.is_negative();
        is_right.then_some(Self {
            file,
            start,
            is_camera,
            is_quiet: since >= QUIET,
        })
    }

    fn day(&self) -> Date {
        self.start.date()
    }
}

/// Whether so ends the name of the recording of a camera.
fn is_a_camera(end: &str) -> bool {
    let number = end.strip_prefix(" cam");
    number.is_some_and(|it| (1..=2).contains(&it.len()) && it.bytes().all(|b| b.is_ascii_digit()))
}

/// Recordings of the program that follow each other.
struct Whole {
    day: Date,
    start: Timestamp,
    end: Timestamp,
    bytes: u64,
    is_quiet: bool,
}

impl Whole {
    fn is_service(&self) -> bool {
        let took = self.end.duration_since(self.start);
        let seconds = u64::try_from(took.as_secs()).unwrap_or(0);
        let least = SERVICE.1 / 3600 * seconds;
        self.is_quiet && took >= SERVICE.0 && self.bytes >= least
    }
}

/// The day of the first of the last services. Nothing when there are not so many.
fn kept_from(recordings: &[Taken]) -> Option<Date> {
    let mut program: Vec<_> = recordings.iter().filter(|it| !it.is_camera).collect();
    program.sort_by_key(|it| it.start.timestamp());
    let mut wholes: Vec<Whole> = Vec::new();
    for Taken {
        file,
        start,
        is_quiet,
        ..
    } in program
    {
        match wholes.last_mut() {
            Some(whole) if start.timestamp().duration_since(whole.end) <= GAP => {
                whole.end = file.written;
                whole.bytes += file.bytes;
                whole.is_quiet = *is_quiet;
            }
            _ => wholes.push(Whole {
                day: start.date(),
                start: start.timestamp(),
                end: file.written,
                bytes: file.bytes,
                is_quiet: *is_quiet,
            }),
        }
    }
    let services = wholes.iter().filter(|it| it.is_service());
    let days: BTreeSet<_> = services.map(|it| it.day).collect();
    days.into_iter().nth_back(SERVICES - 1)
}

/// What may go, in the order in which it goes: the oldest day first, and of a day the cameras before the program.
fn plan(files: &[Found], now: &ZonedDateTime) -> Vec<Old> {
    let recordings: Vec<_> = files.iter().filter_map(|it| Taken::of(it, now)).collect();
    let Some(kept_from) = kept_from(&recordings) else {
        return Vec::new();
    };
    let may_go = |it: &&Taken| it.day() < kept_from && it.is_quiet && it.file.names == 1;
    let mut old: Vec<_> = recordings.iter().filter(may_go).collect();
    old.sort_by_key(|it| (it.day(), !it.is_camera, &it.file.name));
    let lists = |it: &Taken| {
        let stem = it.file.name.trim_end_matches(".mkv");
        let lists = ["json", "xml"].map(|kind| format!("{stem} cuts.{kind}"));
        let is_there = |list: &String| files.iter().any(|it| it.name == *list);
        lists.into_iter().filter(is_there).collect()
    };
    let old = old.into_iter().map(|it| Old {
        name: it.file.name.clone(),
        bytes: it.file.bytes,
        lists: lists(it),
    });
    old.collect()
}

/// The place where the recordings lie.
pub(crate) trait Shelf: Send {
    /// The bytes that are left.
    fn left(&self) -> io::Result<u64>;
    fn files(&self) -> io::Result<Vec<Found>>;
    /// `false` when somebody has the file open. Then it stays.
    fn delete(&self, name: &str) -> io::Result<bool>;
}

impl Shelf for Folder {
    fn left(&self) -> io::Result<u64> {
        Store::left(self)
    }

    fn files(&self) -> io::Result<Vec<Found>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(self.path())? {
            let entry = entry?;
            // One that is no text is nothing of ours.
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let about = entry.metadata()?;
            if about.is_file() {
                found.push(Found {
                    name,
                    bytes: about.len(),
                    written: about.modified()?.try_into().map_err(io::Error::other)?,
                    names: about.nlink(),
                });
            }
        }
        Ok(found)
    }

    fn delete(&self, name: &str) -> io::Result<bool> {
        let path = self.path().join(name);
        let file = File::open(&path)?;
        let is_alone = is_alone(&file)?;
        if is_alone {
            fs::remove_file(path)?;
        }
        Ok(is_alone)
    }
}

/// How it is on the disk, for the recorder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Told {
    /// So many bytes were free,
    pub left: u64,
    /// and so many could still be deleted then.
    pub may_go: u64,
    /// There is too little room, and what should give it does not.
    pub stays: bool,
}

impl Default for Told {
    /// Nothing may go, and what is free counts.
    fn default() -> Self {
        Self {
            left: u64::MAX,
            may_go: 0,
            stays: false,
        }
    }
}

impl Told {
    fn new(left: u64, old: impl Iterator<Item = Old>) -> Self {
        Self {
            left,
            may_go: old.map(|it| it.bytes).sum(),
            stays: false,
        }
    }

    /// The room for recordings, with what may go, when so many bytes are free now. To be asked before those are read:
    /// a file that goes meanwhile must not count twice.
    pub fn room(self, left: u64) -> u64 {
        left.min(self.left).saturating_add(self.may_go)
    }
}

/// Deletes on a thread of its own, because a large file takes its time. It ends with this.
pub(crate) struct Cleaner {
    told: Arc<Mutex<Told>>,
    _ends: Sender<()>,
}

impl Cleaner {
    /// Sees to it that so many bytes are free on the `shelf`.
    pub fn start(shelf: impl Shelf + 'static, least: u64) -> io::Result<Self> {
        // See `is_alone`. It is enough that somebody takes the signal.
        signal_hook::flag::register(SIGIO, Arc::new(AtomicBool::new(false)))?;
        let mut work = Work::new(shelf, least, WAIT);
        // The cameras need to know it from the beginning.
        let told = work.read(&ZonedDateTime::now());
        let told = told.map_or_else(|_| Told::default(), |(left, old)| Told::new(left, old));
        let told = Arc::new(Mutex::new(told));
        let (ends, ended) = channel();
        thread::Builder::new().name("old".into()).spawn({
            let told = Arc::clone(&told);
            move || work.run(&told, &ended)
        })?;
        Ok(Self { told, _ends: ends })
    }

    pub fn told(&self) -> Told {
        *held(&self.told)
    }

    /// One that only says what a test wants.
    #[cfg(test)]
    pub fn saying(told: &Arc<Mutex<Told>>) -> Self {
        let told = Arc::clone(told);
        let _ends = channel().0;
        Self { told, _ends }
    }
}

/// Something was deleted and the room did not come.
struct Missing {
    /// The least that was free since.
    least: u64,
    /// So much more has to be there.
    bytes: u64,
}

struct Work<S> {
    shelf: S,
    /// So many bytes are to be free.
    least: u64,
    /// So long the disk may take to give the room of a file.
    wait: Duration,
    missing: Option<Missing>,
    trouble: Said,
}

impl<S: Shelf> Work<S> {
    fn new(shelf: S, least: u64, wait: Duration) -> Self {
        Self {
            shelf,
            least,
            wait,
            missing: None,
            trouble: Said::default(),
        }
    }

    fn run(&mut self, told: &Mutex<Told>, ended: &Receiver<()>) {
        loop {
            let now = self.look(&ZonedDateTime::now());
            *held(told) = now;
            if ended.recv_timeout(EVERY) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        }
    }

    /// What is free, and what may go.
    fn read(&self, now: &ZonedDateTime) -> io::Result<(u64, std::vec::IntoIter<Old>)> {
        let old = plan(&self.shelf.files()?, now);
        Ok((self.shelf.left()?, old.into_iter()))
    }

    /// Makes room when it is needed, and says how it is then.
    fn look(&mut self, now: &ZonedDateTime) -> Told {
        let mut troubles = Vec::new();
        let told = self.make_room(now, &mut troubles).unwrap_or_else(|why| {
            troubles.push(format!("the disk does not answer: {why}"));
            Told::default()
        });
        let trouble = troubles.join(", ");
        if self.trouble.is_new(&trouble) && !trouble.is_empty() {
            warn!("making room for recordings: {trouble}");
        }
        told
    }

    fn make_room(&mut self, now: &ZonedDateTime, troubles: &mut Vec<String>) -> io::Result<Told> {
        let (before, mut old) = self.read(now)?;
        if !self.is_there(before) {
            troubles.push("what was deleted gave no room".into());
            return Ok(Told {
                stays: true,
                ..Told::new(before, [].into_iter())
            });
        }
        let (mut left, mut gone, mut stays) = (before, 0, false);
        while left < self.least
            && self.missing.is_none()
            && let Some(Old { name, bytes, lists }) = old.next()
        {
            match self.shelf.delete(&name) {
                Ok(true) => {}
                Ok(false) => {
                    troubles.push(format!("somebody has {name} open"));
                    continue;
                }
                Err(why) => {
                    troubles.push(format!("{name} cannot be deleted: {why}"));
                    stays = true;
                    continue;
                }
            }
            for list in lists {
                if let Err(why) = self.shelf.delete(&list) {
                    warn!("{list} cannot be deleted: {why}");
                }
            }
            gone += bytes;
            left = self.left_after(before, gone)?;
            let [bytes, free] = [bytes, left].map(|it| it / 1_000_000);
            info!("deleted {name} with {bytes} MB, now {free} MB are free");
        }
        if self.missing.is_some() {
            return self.make_room(now, troubles);
        }
        Ok(Told {
            stays: stays && left < self.least,
            ..Told::new(left, old)
        })
    }

    /// Whether the room of what was deleted is there, with so many bytes free now.
    fn is_there(&mut self, left: u64) -> bool {
        let Some(missing) = &mut self.missing else {
            return true;
        };
        missing.least = missing.least.min(left);
        let is_there = left >= missing.least + missing.bytes;
        if is_there {
            info!("the room of what was deleted is there");
            self.missing = None;
        }
        is_there
    }

    /// The bytes that are free after so many were deleted. Waits a little for them.
    fn left_after(&mut self, before: u64, gone: u64) -> io::Result<u64> {
        // Others write meanwhile, so it is never all of it, and of a little nobody can tell.
        let bytes = if gone < MORE { 0 } else { gone / 2 };
        let until = Instant::now() + self.wait;
        loop {
            let left = self.shelf.left()?;
            if bytes == 0 || left >= before + bytes {
                return Ok(left);
            }
            if Instant::now() >= until {
                self.missing = Some(Missing { least: left, bytes });
                return Ok(left);
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use tempfile::tempdir;

    use super::*;

    const GB: u64 = 1_000_000_000;

    fn at(time: &str) -> ZonedDateTime {
        format!("{time}+01:00[Europe/Bratislava]").parse().unwrap()
    }

    /// A file by its name, which took so many minutes and has so many MB.
    fn found(name: &str, minutes: i64, mb: u64) -> Found {
        let (day, time) = (&name[..10], name[11..19].replace('-', ":"));
        let start = at(&format!("{day}T{time}")).timestamp();
        Found {
            name: name.into(),
            bytes: mb * 1_000_000,
            written: start
                .saturating_add(SignedDuration::from_mins(minutes))
                .unwrap(),
            names: 1,
        }
    }

    fn names(old: &[Old]) -> Vec<&str> {
        old.iter().map(|it| it.name.as_str()).collect()
    }

    /// The recordings in Spišská Nová Ves on 28.12.2026. Those of 23. and 24. are our own trials.
    fn snv() -> Vec<Found> {
        vec![
            found("2026-12-24 08-54-38.mkv", 250, 9_370),
            found("2026-12-24 13-48-10.mkv", 217, 8_160),
            found("2026-12-17 19-00-02.mkv", 96, 14_490),
            found("2026-12-20 10-00-00.mkv", 118, 17_770),
            found("2026-12-20 10-00-00 cam5.mkv", 118, 17_770),
            found("2026-12-23 22-59-17.mkv", 16, 610),
            found("2026-12-27 10-00-00.mkv", 159, 26_600),
            found("2026-12-27 10-00-00 cam5.mkv", 159, 26_790),
            found("2026-12-27 11-58-54 cam3.mkv", 41, 6_850),
        ]
    }

    #[test]
    fn the_last_two_services_stay_and_what_came_after_them() {
        let now = at("2026-12-28T20:10:00");
        assert_eq!(names(&plan(&snv(), &now)), ["2026-12-17 19-00-02.mkv"]);
        // Poprad, where two of them are over soon after they are an hour long.
        let pp = [
            found("2026-12-13 09-58-30.mkv", 130, 19_680),
            found("2026-12-16 18-08-31.mkv", 76, 11_520),
            found("2026-12-20 08-58-33.mkv", 204, 30_810),
            found("2026-12-27 09-58-29.mkv", 75, 11_340),
            found("2026-12-27 12-14-57.mkv", 26, 3_840),
        ];
        let old = ["2026-12-13 09-58-30.mkv", "2026-12-16 18-08-31.mkv"];
        assert_eq!(names(&plan(&pp, &now)), old);
        // Of one day there can be two.
        let day = [
            found("2026-12-20 10-00-00.mkv", 90, 14_000),
            found("2026-12-27 10-00-00.mkv", 90, 14_000),
            found("2026-12-27 17-00-00.mkv", 90, 14_000),
        ];
        assert_eq!(plan(&day, &now), []);
    }

    #[test]
    fn the_oldest_day_goes_first_and_of_a_day_the_cameras() {
        let mut files = snv();
        files.push(found("2026-12-31 17-00-00.mkv", 420, 70_000));
        for list in [
            "2026-12-20 10-00-00 cuts.json",
            "2026-12-20 10-00-00 cuts.xml",
        ] {
            files.push(found(list, 118, 1));
        }
        let old = plan(&files, &at("2027-01-01T08:00:00"));
        let is = [
            "2026-12-17 19-00-02.mkv",
            "2026-12-20 10-00-00 cam5.mkv",
            "2026-12-20 10-00-00.mkv",
            "2026-12-23 22-59-17.mkv",
            "2026-12-24 08-54-38.mkv",
            "2026-12-24 13-48-10.mkv",
        ];
        assert_eq!(names(&old), is);
        let lists: Vec<_> = old.iter().map(|it| it.lists.len()).collect();
        assert_eq!(lists, [0, 0, 2, 0, 0, 0], "they go with the program");
        assert_eq!(old[2].lists[0], "2026-12-20 10-00-00 cuts.json");
        assert_eq!(old[1].bytes, 17_770_000_000);
    }

    /// Otherwise the one of the last week could go in the middle of the next.
    #[test]
    fn one_that_is_being_recorded_is_not_among_the_last_two() {
        let mut files = snv();
        files.push(found("2026-12-31 17-00-00.mkv", 420, 70_000));
        let count = |now| plan(&files, &at(now)).len();
        assert_eq!(count("2027-01-01T00:59:59"), 1);
        assert_eq!(count("2027-01-01T01:00:00"), 6);
    }

    #[test]
    fn a_service_is_an_hour_of_real_pictures() {
        let now = at("2026-12-28T20:10:00");
        let is_service = |files: &[Found]| {
            let mut all = vec![
                found("2026-12-01 10-00-00.mkv", 90, 14_000),
                found("2026-12-20 10-00-00.mkv", 90, 14_000),
            ];
            all.extend_from_slice(files);
            // The oldest goes only when there are two others.
            !plan(&all, &now).is_empty()
        };
        let one = |minutes, mb| is_service(&[found("2026-12-27 10-00-00.mkv", minutes, mb)]);
        assert!(one(60, 5_000));
        assert!(!one(59, 9_000));
        assert!(!one(60, 4_999));
        assert!(!one(120, 9_999));
        assert!(one(120, 10_000));
        // One that was stopped for a moment is one.
        let two = |second| {
            let first = found("2026-12-27 10-00-00.mkv", 40, 6_000);
            is_service(&[first, found(second, 20, 3_000)])
        };
        assert!(two("2026-12-27 10-45-00.mkv"));
        assert!(!two("2026-12-27 10-45-01.mkv"));
        // A camera alone is none.
        assert!(!is_service(&[found(
            "2026-12-27 10-00-00 cam5.mkv",
            90,
            14_000
        )]));
    }

    #[test]
    fn only_what_is_surely_an_old_recording_goes() {
        let now = at("2026-12-28T20:10:00");
        let mut files = snv();
        let old = "2026-12-01 10-00-00";
        for name in [
            " shorts.mkv",
            " cam5 rez.mkv",
            " cam.mkv",
            " cam123.mkv",
            " camera.mkv",
            "cam5.mkv",
            ".mp4",
            ".mkv.part",
            " cuts.json",
        ] {
            files.push(found(&format!("{old}{name}"), 10, 100));
        }
        for name in [
            "2026-13-01 10-00-00.mkv",
            "svadba.mkv",
            "ľúbostné piesne 2026.mkv",
        ] {
            files.push(Found {
                name: name.into(),
                ..found("2026-12-01 10-00-00.mkv", 10, 100)
            });
        }
        // The end is before the beginning, too long after it or still to come, or there is a second name.
        files.push(found("2026-12-02 10-00-00.mkv", -1, 100));
        files.push(found("2026-12-02 11-00-00.mkv", 24 * 60 + 1, 100));
        files.push(Found {
            names: 2,
            ..found("2026-12-02 12-00-00.mkv", 10, 100)
        });
        assert_eq!(names(&plan(&files, &now)), ["2026-12-17 19-00-02.mkv"]);
        files.push(found("2026-12-02 13-00-00 cam12.mkv", 24 * 60, 100));
        assert_eq!(plan(&files, &now).len(), 2);
        // A clock that is years behind makes everything look as if it were still to come.
        assert_eq!(plan(&files, &at("2020-01-01T00:00:00")), []);
    }

    /// A disk that is full of recordings.
    struct Rack {
        files: RefCell<Vec<Found>>,
        left: Cell<u64>,
        /// Whether a deleted file gives its room.
        gives: Cell<bool>,
        /// Somebody has it open.
        open: &'static str,
        /// It cannot be deleted.
        stuck: &'static str,
    }

    impl Rack {
        fn new(files: Vec<Found>, left: u64) -> Self {
            Self {
                files: RefCell::new(files),
                left: Cell::new(left),
                gives: Cell::new(true),
                open: "",
                stuck: "",
            }
        }

        fn has(&self, name: &str) -> bool {
            self.files.borrow().iter().any(|it| it.name == name)
        }
    }

    impl Shelf for Rack {
        fn left(&self) -> io::Result<u64> {
            Ok(self.left.get())
        }

        fn files(&self) -> io::Result<Vec<Found>> {
            Ok(self.files.borrow().clone())
        }

        fn delete(&self, name: &str) -> io::Result<bool> {
            if name == self.stuck {
                return Err(io::Error::other("it is stuck"));
            }
            if name == self.open {
                return Ok(false);
            }
            let mut files = self.files.borrow_mut();
            let at = files.iter().position(|it| it.name == name).unwrap();
            let bytes = files.remove(at).bytes;
            if self.gives.get() {
                self.left.set(self.left.get() + bytes);
            }
            Ok(true)
        }
    }

    /// Three services and before them a week with a file of 10 GB for every day.
    fn week() -> Vec<Found> {
        let mut files: Vec<_> = (1..=7)
            .map(|day| found(&format!("2026-12-0{day} 10-00-00.mkv"), 30, 10_000))
            .collect();
        for day in [20, 24, 27] {
            files.push(found(&format!("2026-12-{day} 10-00-00.mkv"), 90, 14_000));
        }
        files
    }

    fn work(shelf: Rack) -> Work<Rack> {
        Work::new(shelf, 60 * GB, Duration::ZERO)
    }

    fn told(left: u64, may_go: u64, stays: bool) -> Told {
        Told {
            left: left * GB,
            may_go: may_go * GB,
            stays,
        }
    }

    #[test]
    fn no_more_goes_than_is_needed() {
        let now = at("2026-12-28T20:10:00");
        let mut work = work(Rack::new(week(), 60 * GB));
        // Seven of 10 GB and the oldest service.
        assert_eq!(work.look(&now), told(60, 84, false));
        work.shelf.left.set(60 * GB - 1);
        assert_eq!(work.look(&now).may_go, 74 * GB);
        assert!(!work.shelf.has("2026-12-01 10-00-00.mkv"));
        work.shelf.left.set(35 * GB);
        assert_eq!(work.look(&now), told(65, 44, false));
        // The last two services stay whatever happens, and that is no trouble with deleting.
        work.shelf.left.set(0);
        assert_eq!(work.look(&now), told(44, 0, false));
        let files = work.shelf.files.borrow();
        let files: Vec<_> = files.iter().map(|it| it.name.as_str()).collect();
        assert_eq!(
            files,
            ["2026-12-24 10-00-00.mkv", "2026-12-27 10-00-00.mkv"]
        );
    }

    /// The owner's word: it has to make sure that there is really more room.
    #[test]
    fn when_nothing_gets_free_nothing_more_is_deleted() {
        let now = at("2026-12-28T20:10:00");
        let mut work = work(Rack::new(week(), 30 * GB));
        work.shelf.gives.set(false);
        assert_eq!(work.look(&now), told(30, 0, true));
        let count = |work: &Work<Rack>| work.shelf.files.borrow().len();
        assert_eq!(count(&work), 9, "one is gone and no other");
        // The recordings take more meanwhile.
        work.shelf.left.set(20 * GB);
        assert_eq!(work.look(&now), told(20, 0, true));
        work.shelf.left.set(25 * GB - 1);
        assert!(work.look(&now).stays);
        assert_eq!(count(&work), 9);
        // Half of it is there, and it goes on.
        work.shelf.gives.set(true);
        work.shelf.left.set(25 * GB);
        assert_eq!(work.look(&now), told(65, 34, false));
        assert_eq!(count(&work), 5);
    }

    /// Of one small file nobody can tell whether it gave its room, but of many.
    #[test]
    fn many_small_files_have_to_give_their_room_too() {
        let now = at("2026-12-28T20:10:00");
        let small = |minute| found(&format!("2026-12-01 10-{minute}-00.mkv"), 1, 300);
        let mut files = week();
        files.extend((10..30).map(small));
        let mut work = work(Rack::new(files, 30 * GB));
        // They come before the file of 10 GB of that day.
        work.shelf
            .files
            .borrow_mut()
            .retain(|it| it.name != "2026-12-01 10-00-00.mkv");
        work.shelf.gives.set(false);
        assert!(work.look(&now).stays);
        assert_eq!(work.shelf.files.borrow().len(), 9 + 20 - 4);
    }

    #[test]
    fn a_file_that_somebody_uses_stays_and_the_next_one_goes() {
        let now = at("2026-12-28T20:10:00");
        let (first, second) = ("2026-12-01 10-00-00.mkv", "2026-12-02 10-00-00.mkv");
        let mut used = work(Rack {
            open: first,
            ..Rack::new(week(), 55 * GB)
        });
        assert_eq!(used.look(&now), told(65, 64, false));
        assert!(used.shelf.has(first) && !used.shelf.has(second));
        // Now it is the only one that could go.
        used.shelf.left.set(0);
        assert_eq!(used.look(&now), told(64, 0, false));
        used.shelf.left.set(0);
        assert_eq!(used.look(&now), told(0, 0, false));

        let stuck = |left: u64| {
            let mut work = work(Rack {
                stuck: first,
                ..Rack::new(week(), left * GB)
            });
            work.look(&now)
        };
        assert_eq!(stuck(55), told(65, 64, false), "the others are enough");
        // 74 GB of the others are not.
        assert_eq!(Rack::new(week(), 0).files.borrow().len(), 10);
        let mut only = Rack {
            stuck: first,
            ..Rack::new(week(), 0)
        };
        only.files
            .get_mut()
            .retain(|it| it.name.as_str() < "2026-12-03" || it.name.as_str() > "2026-12-24");
        assert_eq!(work(only).look(&now), told(10, 0, true));
    }

    #[test]
    fn a_disk_that_does_not_answer_has_nothing_that_may_go() {
        let dir = tempdir().unwrap();
        let away = Folder::new(&dir.path().join("disk"));
        let mut work = Work::new(away, 60 * GB, Duration::ZERO);
        assert_eq!(work.look(&ZonedDateTime::now()), Told::default());
        assert_eq!(Told::default().room(7), 7);
    }

    /// The recorder reads the two a moment after each other.
    #[test]
    fn a_file_that_goes_does_not_count_twice() {
        let told = told(50, 100, false);
        assert_eq!(told.room(50 * GB), 150 * GB);
        // It is gone, and nobody said so yet.
        assert_eq!(told.room(77 * GB), 150 * GB);
        assert_eq!(told.room(49 * GB), 149 * GB, "the recordings go on");
    }

    #[test]
    fn a_file_that_is_open_somewhere_cannot_be_deleted() {
        let dir = tempdir().unwrap();
        let folder = Folder::new(dir.path());
        let path = dir.path().join("2026-12-01 10-00-00.mkv");
        fs::write(&path, "12345").unwrap();
        fs::create_dir(dir.path().join("folder")).unwrap();
        let files = folder.files().unwrap();
        let [file] = &files[..] else {
            panic!("{files:?}");
        };
        assert_eq!(
            (file.name.as_str(), file.bytes),
            ("2026-12-01 10-00-00.mkv", 5)
        );
        assert_eq!(file.names, 1);
        let age = Timestamp::now().duration_since(file.written);
        assert!(age.abs() < SignedDuration::from_mins(1), "{age}");
        fs::hard_link(&path, dir.path().join("another")).unwrap();
        assert!(folder.files().unwrap().iter().all(|it| it.names == 2));

        for open in [
            File::open(&path),
            fs::OpenOptions::new().write(true).open(&path),
        ] {
            assert!(!folder.delete(&file.name).unwrap());
            assert!(path.exists());
            drop(open.unwrap());
        }
        assert!(folder.delete(&file.name).unwrap());
        assert!(!path.exists());
        let gone = folder.delete(&file.name).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn it_works_on_a_thread_of_its_own_until_it_is_dropped() {
        let rack = Rack::new(week(), 50 * GB);
        let cleaner = Cleaner::start(rack, 60 * GB).unwrap();
        // From the beginning somebody knows of the room that can be made, and of what goes nothing gets lost.
        assert_eq!(cleaner.told().room(50 * GB), 134 * GB);
        let end = Instant::now() + Duration::from_secs(20);
        while cleaner.told() != told(60, 74, false) {
            assert!(Instant::now() < end, "it deletes nothing");
            thread::sleep(Duration::from_millis(5));
        }
        let told = Arc::downgrade(&cleaner.told);
        drop(cleaner);
        while told.strong_count() > 0 {
            assert!(Instant::now() < end, "the thread goes on");
            thread::sleep(Duration::from_millis(5));
        }
    }
}
