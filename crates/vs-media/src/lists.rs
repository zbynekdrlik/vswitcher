//! The lists beside the recordings of the program, which say what was on air: `… cuts.json` for an AI and for scripts,
//! `… cuts.xml` for a program that edits. All of it is on a thread of its own, so nothing in here can hold a recording
//! up or end one: not a slow disk, and not a fault.

use std::num::NonZeroU32;
use std::sync::Arc;
#[cfg(test)]
use std::sync::mpsc::TryRecvError;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use std::{io, mem, thread};

use tracing::{info, warn};
use vs_api::{SourceId, State};
use vs_grid::Grid;

use crate::Said;
use crate::cuts::{Cuts, Footage, List, Past};
use crate::disk::Store;
use crate::recording::Content;
use crate::timeline::xmeml;

/// How often it is looked whether there is something to write.
const EVERY: Duration = Duration::from_secs(1);
/// That a recording is longer is written only so often. A crash takes no more of its last piece.
const LONGER: Duration = Duration::from_secs(10);

/// The way to the thread that writes them.
pub(crate) struct Lists {
    to: Sender<Job>,
    /// Says nothing, only ends with the thread.
    ended: Receiver<()>,
}

enum Job {
    State(Arc<State>),
    /// There is no connection to vswitcher.
    Away,
    /// A recording began.
    Add(Arc<Content>),
}

impl Lists {
    pub fn start(folder: Arc<dyn Store>, rate: NonZeroU32) -> io::Result<Self> {
        let (to, jobs) = channel();
        let (ends, ended) = channel::<()>();
        let mut writer = Writer::new(folder, Grid::new(rate));
        thread::Builder::new().name("lists".into()).spawn(move || {
            writer.run(&jobs);
            drop(ends);
        })?;
        Ok(Self { to, ended })
    }

    /// Takes every state, in their order.
    pub fn hear(&self, state: &Arc<State>) {
        // The thread is gone only after a panic, which is in the log.
        let _ = self.to.send(Job::State(Arc::clone(state)));
    }

    /// To be called when the connection to vswitcher is away.
    pub fn lose(&self) {
        let _ = self.to.send(Job::Away);
    }

    /// Takes every recording as it begins.
    pub fn add(&self, content: Arc<Content>) {
        let _ = self.to.send(Job::Add(content));
    }

    /// Whether nobody writes them any more.
    #[cfg(test)]
    pub fn is_over(&self) -> bool {
        self.ended.try_recv() == Err(TryRecvError::Disconnected)
    }

    /// Waits until the lists are complete, at most `until` then.
    pub fn end(self, until: Instant) {
        drop(self.to);
        let _ = (self.ended).recv_timeout(until.saturating_duration_since(Instant::now()));
    }
}

/// What the thread knows and writes.
struct Writer {
    folder: Arc<dyn Store>,
    /// The recordings that have no file yet.
    waiting: Vec<Arc<Content>>,
    now: Stretch,
    /// Those that are over, until their lists are complete.
    before: Vec<Stretch>,
    /// Why a list is not written.
    trouble: Said,
}

/// A time in which the clock of the box was not set back, so that no slot comes twice in it.
struct Stretch {
    grid: Grid,
    cuts: Cuts,
    /// It hears nothing any more.
    is_over: bool,
    programs: Vec<Program>,
    cameras: Vec<Roll>,
}

/// A recording that has a file.
struct Roll {
    content: Arc<Content>,
    /// As it was at the last look.
    footage: Footage,
    /// Nothing more comes.
    is_over: bool,
}

/// A recording of the program with its list.
struct Program {
    roll: Roll,
    written: Option<Written>,
    is_complete: bool,
}

struct Written {
    news: News,
    list: List,
    at: Instant,
}

/// What does not wait until the recording is a while longer.
#[derive(PartialEq)]
struct News {
    past: Past,
    cameras: usize,
    is_last: bool,
}

impl Writer {
    fn new(folder: Arc<dyn Store>, grid: Grid) -> Self {
        Self {
            folder,
            waiting: Vec::new(),
            now: Stretch::new(grid, Cuts::new(grid)),
            before: Vec::new(),
            trouble: Said::default(),
        }
    }

    fn run(&mut self, jobs: &Receiver<Job>) {
        let mut due = Instant::now();
        loop {
            match jobs.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(Job::State(state)) => self.hear(&state),
                Ok(Job::Away) => self.now.cuts.lose(),
                Ok(Job::Add(content)) => self.waiting.push(content),
                Err(RecvTimeoutError::Timeout) => {
                    self.look(false);
                    due = Instant::now() + EVERY;
                }
                Err(RecvTimeoutError::Disconnected) => return self.look(true),
            }
        }
    }

    fn hear(&mut self, state: &State) {
        if self.now.cuts.goes_back(state) {
            self.clock_was_set();
        }
        self.now.cuts.hear(state);
    }

    fn clock_was_set(&mut self) {
        let next = Stretch::new(self.now.grid, self.now.cuts.after_the_clock_was_set());
        self.now.is_over = true;
        self.before.push(mem::replace(&mut self.now, next));
    }

    /// Writes what is new, `at_the_end` of the program also what would wait.
    fn look(&mut self, at_the_end: bool) {
        for stretch in self.before.iter_mut().chain([&mut self.now]) {
            stretch.look();
        }
        self.take_in();
        let mut trouble = String::new();
        for stretch in self.before.iter_mut().chain([&mut self.now]) {
            if let Err(why) = stretch.write(&*self.folder, at_the_end) {
                trouble = why.to_string();
            }
        }
        if self.trouble.is_new(&trouble) {
            match trouble.as_str() {
                "" => info!("the lists of the cuts are written again"),
                why => warn!("the lists of the cuts cannot be written: {why}"),
            }
        }
        self.before.retain(|stretch| !stretch.is_complete());
        // One that waits for its file can be of the program.
        if self.now.is_complete() && self.waiting.is_empty() {
            self.now.forget();
        }
    }

    /// Those that have their file now.
    fn take_in(&mut self) {
        for mut content in mem::take(&mut self.waiting) {
            let is_over = is_given_away(&mut content);
            let Some(footage) = content.footage() else {
                // One that is over never gets a file.
                if !is_over {
                    self.waiting.push(content);
                }
                continue;
            };
            if self.now.has_later(&footage) {
                // Nobody knows on which side of it these were heard.
                let unsure = self.now.cuts.heard_since(footage.first);
                self.clock_was_set();
                if let Some(slots) = unsure {
                    for side in self.before.last_mut().into_iter().chain([&mut self.now]) {
                        side.cuts.doubt(slots);
                    }
                }
            }
            let is_program = footage.source.as_str() == SourceId::PROGRAM;
            let roll = Roll {
                content,
                footage,
                is_over,
            };
            match is_program {
                true => self.now.programs.push(Program {
                    roll,
                    written: None,
                    is_complete: false,
                }),
                false => self.now.cameras.push(roll),
            }
        }
    }
}

/// Whether the recording is over and left its content to the list alone. To be asked before the footage, so that
/// nothing comes into that afterwards.
fn is_given_away(content: &mut Arc<Content>) -> bool {
    Arc::get_mut(content).is_some()
}

impl Stretch {
    fn new(grid: Grid, cuts: Cuts) -> Self {
        Self {
            grid,
            cuts,
            is_over: false,
            programs: Vec::new(),
            cameras: Vec::new(),
        }
    }

    fn look(&mut self) {
        let programs = self.programs.iter_mut().map(|program| &mut program.roll);
        for roll in programs.chain(&mut self.cameras) {
            roll.is_over = is_given_away(&mut roll.content);
            if let Some(footage) = roll.content.footage() {
                roll.footage = footage;
            }
        }
    }

    /// Whether an older recording of the same source has pictures after the beginning of this one. That is so only when
    /// the clock was set back between them.
    fn has_later(&self, new: &Footage) -> bool {
        let programs = self.programs.iter().map(|program| &program.roll);
        let mut older = programs.chain(&self.cameras).map(|roll| &roll.footage);
        // An old one may still take a picture or two when the new one begins.
        let first = new.first.later(self.grid.rate());
        older.any(|older| older.source == new.source && first < older.end())
    }

    fn is_complete(&self) -> bool {
        self.programs.iter().all(|program| program.is_complete)
    }

    fn forget(&mut self) {
        self.cuts.forget();
        self.programs.clear();
        self.cameras.retain(|camera| !camera.is_over);
    }

    fn write(&mut self, folder: &dyn Store, at_the_end: bool) -> io::Result<()> {
        let mut written = Ok(());
        for program in self.programs.iter_mut().filter(|it| !it.is_complete) {
            let footage = &program.roll.footage;
            let cameras = self.cameras.iter();
            let cameras: Vec<_> = cameras.filter(|it| it.footage.overlaps(footage)).collect();
            // One that is recorded for longer has nothing more to say here.
            let is_there = |it: &&Roll| it.is_over || it.footage.end() >= footage.end();
            // The end of a recording changes the state, too. Before that is heard a cut may be on its way.
            let is_heard = self.is_over || self.cuts.has_heard_to(footage.end());
            let news = News {
                past: self.cuts.past().clone(),
                cameras: cameras.len(),
                is_last: program.roll.is_over && is_heard && cameras.iter().all(is_there),
            };
            let cameras = cameras.iter().map(|camera| &camera.footage);
            let list = self.cuts.list(footage, cameras);
            if let Err(why) = program.write(folder, list, news, at_the_end) {
                written = Err(why);
            }
        }
        written
    }
}

impl Program {
    /// Writes the list when it is time for it.
    fn write(
        &mut self,
        folder: &dyn Store,
        list: List,
        news: News,
        at_the_end: bool,
    ) -> io::Result<()> {
        let is_last = news.is_last;
        let is_due = match &self.written {
            // It has no picture yet, or vswitcher is an older one and says no times.
            _ if list.on_air.is_empty() => false,
            None => true,
            Some(before) if before.list == list => false,
            Some(before) => at_the_end || before.news != news || before.at.elapsed() >= LONGER,
        };
        if is_due {
            let file = &list.program.file;
            let name = file.strip_suffix(".mkv").unwrap_or(file);
            let json = serde_json::to_vec_pretty(&list)?;
            folder.replace(&format!("{name} cuts.json"), &json)?;
            folder.replace(&format!("{name} cuts.xml"), xmeml(&list).as_bytes())?;
            self.written = Some(Written {
                news,
                list,
                at: Instant::now(),
            });
        }
        self.is_complete = is_last;
        if is_last {
            let file = &self.roll.footage.file;
            match self.written {
                Some(_) => info!("the list of the cuts in {file} is complete"),
                None => warn!("it is not known what was on air in {file}, so it has no list"),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicU32, Ordering};

    use jiff::ZonedDateTime;
    use serde_json::Value;
    use tempfile::{TempDir, tempdir};
    use vs_api::{Command, Recorded};

    use super::*;
    use crate::disk::standing::Standing;
    use crate::disk::{Begun, Folder, Room};
    use crate::rehearsal::{Rehearsal, cg, cut, fade};

    const PROGRAM: &str = "2026-12-27 10-00-00";

    /// A writer without its thread, and a vswitcher and recordings that go as far as the test says.
    struct Desk {
        rehearsal: Rehearsal,
        folder: TempDir,
        /// The disk is broken while it says so.
        gate: Arc<Mutex<bool>>,
        writer: Writer,
    }

    impl Desk {
        fn new() -> Self {
            let rehearsal = Rehearsal::new();
            let folder = tempdir().unwrap();
            let gate = Arc::new(Mutex::new(false));
            let store = Standing {
                on: Folder::new(folder.path()),
                gate: Arc::clone(&gate),
            };
            let mut writer = Writer::new(Arc::new(store), rehearsal.grid);
            writer.hear(&rehearsal.state_at(0));
            Self {
                rehearsal,
                folder,
                gate,
                writer,
            }
        }

        fn does(&mut self, picture: u64, command: Command) {
            let told = self.rehearsal.at(picture, command);
            told.iter().for_each(|state| self.writer.hear(state));
        }

        /// A recording with its file.
        fn records(&mut self, source: &str, first: u64) -> Arc<Content> {
            let content = Arc::<Content>::default();
            content.begin(self.rehearsal.file(source, first, 0));
            self.writer.waiting.push(Arc::clone(&content));
            content
        }

        /// What the list beside the file says.
        fn list(&self, name: &str) -> Option<Value> {
            read(self.folder.path(), name)
        }

        fn files(&self) -> Vec<String> {
            let files = fs::read_dir(self.folder.path()).unwrap();
            let files = files.map(|file| file.unwrap().file_name().into_string().unwrap());
            let mut files: Vec<_> = files.collect();
            files.sort();
            files
        }
    }

    fn read(folder: &Path, name: &str) -> Option<Value> {
        let text = fs::read(folder.join(format!("{name} cuts.json"))).ok()?;
        Some(serde_json::from_slice(&text).unwrap())
    }

    fn grow(content: &Content, pictures: u64) {
        (0..pictures).for_each(|_| content.grow());
    }

    /// The pictures at which something else came.
    fn cuts(list: Option<Value>) -> Vec<u64> {
        let list = list.unwrap();
        let on_air = list["onAir"].as_array().unwrap().iter();
        on_air
            .map(|it| it["fromPicture"].as_u64().unwrap())
            .collect()
    }

    fn pictures(list: Option<Value>) -> u64 {
        list.unwrap()["program"]["pictures"].as_u64().unwrap()
    }

    #[test]
    fn a_recording_has_its_list_from_the_start_and_with_every_cut_a_new_one() {
        let mut desk = Desk::new();
        let program = desk.records("program", 0);
        desk.writer.look(false);
        assert_eq!(desk.files().len(), 0, "it has no picture yet");
        grow(&program, 30);
        desk.writer.look(false);
        let names = ["cuts.json", "cuts.xml"].map(|it| format!("{PROGRAM} {it}"));
        assert_eq!(desk.files(), names);
        let xml = || fs::read_to_string(desk.folder.path().join(&names[1])).unwrap();
        assert!(xml().ends_with("</xmeml>\n") && !xml().contains("<marker>"));
        assert_eq!(cuts(desk.list(PROGRAM)), [0]);

        grow(&program, 30);
        desk.does(40, cut("cam2"));
        desk.writer.look(false);
        assert_eq!(cuts(desk.list(PROGRAM)), [0, 40]);
        assert_eq!(pictures(desk.list(PROGRAM)), 60);
        let xml = fs::read_to_string(desk.folder.path().join(&names[1])).unwrap();
        assert_eq!(xml.matches("<marker>").count(), 1);
    }

    #[test]
    fn that_a_recording_is_longer_is_written_now_and_then() {
        let mut desk = Desk::new();
        let program = desk.records("program", 0);
        let mut after = |waited: Duration, at_the_end: bool| {
            grow(&program, 10);
            if let Some(program) = desk.writer.now.programs.first_mut() {
                let written = program.written.as_mut().unwrap();
                written.at = Instant::now().checked_sub(waited).unwrap();
            }
            desk.writer.look(at_the_end);
            pictures(desk.list(PROGRAM))
        };
        let soon = Duration::ZERO;
        assert_eq!(after(soon, false), 10);
        assert_eq!(after(soon, false), 10);
        assert_eq!(after(LONGER, false), 30);
        assert_eq!(after(soon, false), 30);
        // It is the last time.
        assert_eq!(after(soon, true), 50);
    }

    #[test]
    fn a_list_in_which_nothing_is_new_is_not_written_again() {
        let mut desk = Desk::new();
        let program = desk.records("program", 0);
        grow(&program, 10);
        desk.writer.look(false);
        for file in desk.files() {
            fs::remove_file(desk.folder.path().join(file)).unwrap();
        }
        let written = desk.writer.now.programs[0].written.as_mut().unwrap();
        written.at = Instant::now().checked_sub(LONGER).unwrap();
        desk.writer.look(false);
        desk.writer.look(true);
        assert_eq!(desk.files().len(), 0);
    }

    #[test]
    fn a_list_is_complete_when_the_recording_is_over_and_its_end_was_heard() {
        let mut desk = Desk::new();
        let program = desk.records("program", 0);
        grow(&program, 100);
        desk.writer.look(false);
        grow(&program, 20);
        drop(program);
        desk.writer.look(false);
        assert_eq!(pictures(desk.list(PROGRAM)), 100, "a cut may come yet");
        assert_eq!(desk.writer.now.programs.len(), 1);
        desk.does(110, cut("cam2"));
        desk.writer.look(false);
        assert_eq!(cuts(desk.list(PROGRAM)), [0, 110]);
        assert_eq!(desk.writer.now.programs.len(), 1);
        desk.does(119, cut("cam3"));
        desk.writer.look(false);
        assert_eq!(cuts(desk.list(PROGRAM)), [0, 110, 119]);
        assert_eq!(pictures(desk.list(PROGRAM)), 120);
        // Nobody needs any of it any more.
        assert_eq!(desk.writer.now.programs.len(), 0);
        let before = desk.writer.now.cuts.clone();
        desk.writer.now.cuts.forget();
        assert_eq!(desk.writer.now.cuts.past(), before.past());
        assert!(desk.writer.waiting.is_empty() && desk.writer.before.is_empty());
    }

    #[test]
    fn what_was_on_air_is_kept_for_a_recording_that_has_no_file_yet() {
        let mut desk = Desk::new();
        let content = Arc::<Content>::default();
        desk.writer.waiting.push(Arc::clone(&content));
        desk.does(10, cut("cam2"));
        desk.does(50, cut("cam3"));
        desk.writer.look(false);
        content.begin(desk.rehearsal.file("program", 20, 0));
        grow(&content, 100);
        desk.writer.look(false);
        assert_eq!(cuts(desk.list(PROGRAM)), [0, 30]);

        // One that is over without a file is not waited for.
        let never = Arc::<Content>::default();
        desk.writer.waiting.push(Arc::clone(&never));
        desk.writer.look(false);
        assert_eq!(desk.writer.waiting.len(), 1);
        drop(never);
        desk.writer.look(false);
        assert_eq!(desk.writer.waiting.len(), 0);
    }

    #[test]
    fn the_cameras_that_are_recorded_meanwhile_are_in_the_list() {
        let mut desk = Desk::new();
        let before = desk.records("cam1", 0);
        grow(&before, 50);
        drop(before);
        let camera = desk.records("cam2", 0);
        grow(&camera, 70);
        desk.writer.look(false);
        let program = desk.records("program", 60);
        grow(&program, 50);
        let files = |desk: &Desk| {
            let list = desk.list("2026-12-27 10-00-02").unwrap();
            let cameras = list["cameras"].as_array().unwrap().iter();
            let cameras = cameras.map(|camera| {
                let at = camera["startsAtPicture"].as_i64().unwrap();
                let pictures = camera["pictures"].as_u64().unwrap();
                (camera["source"].as_str().unwrap().to_owned(), at, pictures)
            });
            cameras.collect::<Vec<_>>()
        };
        desk.writer.look(false);
        assert_eq!(files(&desk), [("cam2".to_owned(), -60, 70)]);
        // It begins in the middle, and that does not wait.
        let later = desk.records("cam3", 100);
        grow(&later, 5);
        desk.writer.look(false);
        let expected = [("cam2".to_owned(), -60, 70), ("cam3".to_owned(), 40, 5)];
        assert_eq!(files(&desk), expected);

        // The program is over. The files of the cameras are behind it.
        drop(program);
        desk.does(120, cut("cam2"));
        desk.writer.look(false);
        assert_eq!(files(&desk), expected);
        grow(&camera, 40);
        drop(later);
        desk.writer.look(false);
        let expected = [("cam2".to_owned(), -60, 110), ("cam3".to_owned(), 40, 5)];
        assert_eq!(files(&desk), expected);
        // The one that goes on can be beside the next program, too.
        assert!(desk.writer.now.programs.is_empty());
        let left = desk.writer.now.cameras.iter();
        assert!(left.map(|it| it.footage.source.as_str()).eq(["cam2"]));
    }

    #[test]
    fn every_file_of_the_program_has_its_own_list() {
        let mut desk = Desk::new();
        let first = desk.records("program", 0);
        grow(&first, 60);
        desk.does(30, cut("cam2"));
        drop(first);
        let second = desk.records("program", 90);
        grow(&second, 60);
        desk.does(75, cut("cam3"));
        desk.does(100, cut("cam4"));
        desk.writer.look(false);
        assert_eq!(cuts(desk.list(PROGRAM)), [0, 30]);
        assert_eq!(cuts(desk.list("2026-12-27 10-00-03")), [0, 10]);
        assert_eq!(desk.files().len(), 4);
        assert_eq!(desk.writer.before.len(), 0, "the clock was not set");
        assert_eq!(desk.writer.now.programs.len(), 2);
    }

    #[test]
    fn what_the_disk_does_not_take_is_written_when_it_does() {
        let mut desk = Desk::new();
        let program = desk.records("program", 0);
        grow(&program, 60);
        *desk.gate.lock().unwrap() = true;
        desk.does(30, cut("cam2"));
        desk.writer.look(false);
        assert_eq!(desk.files().len(), 0);
        assert_eq!(desk.writer.trouble.0, "the disk is broken");
        // Also when the recording is over meanwhile.
        drop(program);
        desk.does(100, cut("cam3"));
        desk.writer.look(false);
        *desk.gate.lock().unwrap() = false;
        desk.writer.look(false);
        assert_eq!(cuts(desk.list(PROGRAM)), [0, 30]);
        assert_eq!(desk.writer.trouble.0, "");
        assert!(desk.writer.now.programs.is_empty());
    }

    /// A state from after the clock was set back by this many pictures.
    fn earlier(rehearsal: &Rehearsal, picture: u64, by: u64) -> State {
        State {
            at_ms: rehearsal.state_at(picture - by).at_ms,
            ..rehearsal.switcher.state()
        }
    }

    /// The file is a little behind the states, so a step back that is long for them can be short for it.
    #[test]
    fn a_file_that_goes_on_after_a_step_of_the_clock_keeps_its_list() {
        let mut desk = Desk::new();
        let program = desk.records("program", 0);
        desk.does(50, cut("cam2"));
        desk.does(100, cg("presenter", true));
        grow(&program, 98);
        desk.rehearsal.at(101, cut("cam3"));
        let state = earlier(&desk.rehearsal, 101, 33);
        desk.writer.hear(&state);
        grow(&program, 50);
        desk.writer.look(false);
        assert_eq!(cuts(desk.list(PROGRAM)), [0, 50, 100]);
    }

    #[test]
    fn after_the_clock_was_set_back_both_files_have_the_right_list() {
        // The state can come before the new file and after it.
        for is_state_first in [true, false] {
            let mut desk = Desk::new();
            let first = desk.records("program", 9000);
            grow(&first, 100);
            desk.does(9030, cut("cam2"));
            desk.writer.look(false);
            drop(first);

            desk.rehearsal.at(9130, cut("cam3"));
            let state = earlier(&desk.rehearsal, 9130, 3000);
            let second = desk.records("program", 6120);
            if is_state_first {
                desk.writer.hear(&state);
            }
            grow(&second, 50);
            desk.writer.look(false);
            if !is_state_first {
                desk.writer.hear(&state);
                desk.writer.look(false);
            }
            assert_eq!(cuts(desk.list("2026-12-27 10-05-00")), [0, 30]);
            assert_eq!(cuts(desk.list("2026-12-27 10-03-24")), [0, 10]);
            assert_eq!(desk.writer.before.len(), 0, "the first list is complete");
            assert_eq!(desk.writer.now.programs.len(), 1);
        }
    }

    /// States are rare, so only the new file shows that. What came meanwhile can be of both times.
    #[test]
    fn a_cut_from_around_the_time_when_the_clock_was_set_back_is_not_exact() {
        for (meanwhile, exact) in [(true, [false, false]), (false, [true, true])] {
            let mut desk = Desk::new();
            desk.does(9000, cut("cam2"));
            let first = desk.records("program", 9000);
            grow(&first, 200);
            desk.writer.look(false);
            drop(first);
            desk.rehearsal.at(9230, cut("cam3"));
            let state = earlier(&desk.rehearsal, 9230, 150);
            if meanwhile {
                desk.writer.hear(&state);
            }
            let second = desk.records("program", 9070);
            grow(&second, 50);
            desk.writer.look(false);
            if !meanwhile {
                desk.writer.hear(&state);
                desk.writer.look(false);
            }
            let is = ["2026-12-27 10-05-00", "2026-12-27 10-05-02"].map(|name| {
                let list = desk.list(name).unwrap();
                let on_air = list["onAir"].as_array().unwrap().clone();
                on_air.iter().all(|it| it.get("exact").is_none())
            });
            assert_eq!(is, exact);
        }
    }

    /// It takes a picture or two before it hears that it is over.
    #[test]
    fn an_old_recording_that_is_just_ending_does_not_mean_that_the_clock_was_set() {
        let desk = Desk::new();
        let mut stretch = Stretch::new(desk.rehearsal.grid, desk.writer.now.cuts.clone());
        stretch.cameras.push(Roll {
            content: Arc::default(),
            footage: desk.rehearsal.file("cam2", 100, 100),
            is_over: false,
        });
        let has_later = |source, first| stretch.has_later(&desk.rehearsal.file(source, first, 0));
        assert!(!has_later("cam2", 200) && !has_later("cam2", 170));
        assert!(has_later("cam2", 169) && !has_later("cam3", 169));
    }

    #[test]
    fn an_older_vswitcher_that_says_no_times_gives_no_list() {
        let mut desk = Desk::new();
        desk.writer.now.cuts = Cuts::new(desk.rehearsal.grid);
        let program = desk.records("program", 0);
        grow(&program, 100);
        desk.writer.look(false);
        desk.writer.hear(&State {
            at_ms: None,
            ..desk.rehearsal.state_at(0)
        });
        desk.writer.look(true);
        drop(program);
        desk.writer.look(false);
        assert_eq!(desk.files().len(), 0);
        assert!(desk.writer.now.programs.is_empty(), "it is not kept");
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(20)
    }

    #[test]
    fn the_thread_writes_while_it_runs_and_at_its_end() {
        let mut rehearsal = Rehearsal::new();
        let folder = tempdir().unwrap();
        let store = Arc::new(Folder::new(folder.path()));
        let lists = Lists::start(store, 30.try_into().unwrap()).unwrap();
        lists.hear(&Arc::new(rehearsal.state_at(0)));
        let program = Arc::<Content>::default();
        program.begin(rehearsal.file("program", 0, 0));
        grow(&program, 100);
        lists.add(Arc::clone(&program));
        let end = soon();
        while read(folder.path(), PROGRAM).is_none() {
            assert!(Instant::now() < end, "it is not written");
            thread::sleep(Duration::from_millis(20));
        }
        for state in rehearsal.at(50, fade("cam2", 500)) {
            lists.hear(&Arc::new(state));
        }
        grow(&program, 1);
        lists.end(soon());
        let list = read(folder.path(), PROGRAM);
        assert_eq!(pictures(list.clone()), 101);
        assert_eq!(cuts(list), [0, 50]);
    }

    /// Counts how often something is written.
    struct Counting(Folder, Arc<AtomicU32>);

    impl Store for Counting {
        fn room(&self, before: Room) -> io::Result<Room> {
            self.0.room(before)
        }

        fn begin(&self, source: &SourceId, start: &ZonedDateTime) -> io::Result<(Begun, Recorded)> {
            self.0.begin(source, start)
        }

        fn replace(&self, name: &str, text: &[u8]) -> io::Result<()> {
            self.1.fetch_add(1, Ordering::Relaxed);
            self.0.replace(name, text)
        }
    }

    #[test]
    fn it_is_written_at_most_once_a_second() {
        let mut rehearsal = Rehearsal::new();
        let folder = tempdir().unwrap();
        let times = Arc::<AtomicU32>::default();
        let store = Counting(Folder::new(folder.path()), Arc::clone(&times));
        let start = Instant::now();
        let lists = Lists::start(Arc::new(store), 30.try_into().unwrap()).unwrap();
        lists.hear(&Arc::new(rehearsal.state_at(0)));
        let program = Arc::<Content>::default();
        program.begin(rehearsal.file("program", 0, 0));
        lists.add(Arc::clone(&program));
        for n in 1..=50 {
            grow(&program, 1);
            let other = ["cam2", "cam3"][n % 2];
            for state in rehearsal.at(n as u64, cut(other)) {
                lists.hear(&Arc::new(state));
            }
            thread::sleep(Duration::from_millis(40));
        }
        // Both files each time, and one look is at the start.
        let times = times.load(Ordering::Relaxed);
        let most = 2 * (start.elapsed().as_secs() as u32 + 1);
        assert!((2..=most).contains(&times), "{times} times, not {most}");
        lists.end(soon());
    }

    #[test]
    fn a_connection_that_is_away_is_in_the_list_at_once() {
        let rehearsal = Rehearsal::new();
        let folder = tempdir().unwrap();
        let store = Arc::new(Folder::new(folder.path()));
        let lists = Lists::start(store, 30.try_into().unwrap()).unwrap();
        lists.hear(&Arc::new(rehearsal.state_at(0)));
        let program = Arc::<Content>::default();
        program.begin(rehearsal.file("program", 0, 0));
        grow(&program, 100);
        lists.add(program);
        lists.lose();
        lists.end(soon());
        let list = read(folder.path(), PROGRAM).unwrap();
        assert_eq!(list["onAir"][0]["exact"], false);
    }

    #[test]
    fn a_disk_that_stands_still_holds_nobody() {
        let rehearsal = Rehearsal::new();
        let folder = tempdir().unwrap();
        let gate = Arc::new(Mutex::new(false));
        let store = Standing {
            on: Folder::new(folder.path()),
            gate: Arc::clone(&gate),
        };
        let stands = gate.lock().unwrap();
        let lists = Lists::start(Arc::new(store), 30.try_into().unwrap()).unwrap();
        lists.hear(&Arc::new(rehearsal.state_at(0)));
        let program = Arc::<Content>::default();
        program.begin(rehearsal.file("program", 0, 0));
        grow(&program, 100);
        lists.add(program);
        let start = Instant::now();
        lists.end(start + Duration::from_millis(200));
        let took = start.elapsed();
        assert!((200..5000).contains(&took.as_millis()), "{took:?}");
        assert_eq!(read(folder.path(), PROGRAM), None);
        drop(stands);
        let end = soon();
        while read(folder.path(), PROGRAM).is_none() {
            assert!(Instant::now() < end, "it is not written");
            thread::sleep(Duration::from_millis(20));
        }
    }
}
