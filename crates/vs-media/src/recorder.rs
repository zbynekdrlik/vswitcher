//! What is recorded and what should be.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{info, warn};
use vs_api::{Disk, Report, Signal, SourceId, State, Trouble, TroubleReason};

use crate::Said;
use crate::disk::{MORE, Room};
use crate::h265::Colour;
use crate::lists::Lists;
use crate::memory::{Entry, Memory, Recorded, now};
use crate::old::{Cleaner, Told};
use crate::recording::{Failure, Order, Place, Quality, Recording};

/// The time after a failure before it is tried again.
const REST: Duration = Duration::from_secs(2);
/// How long the operator is told that a file lost its end.
const TOLD: Duration = Duration::from_secs(60);
/// A file that was stopped so long ago should have its end.
const ENOUGH: Duration = Duration::from_secs(3);

pub(crate) struct Recorder {
    place: Place,
    rate: NonZeroU32,
    news: Arc<dyn Fn() + Send + Sync>,
    /// What vswitcher asked for last.
    wanted: BTreeMap<SourceId, Order>,
    /// The cameras among them that end with the program. A vswitcher that starts anew learns it from here.
    with_program: BTreeSet<SourceId>,
    running: BTreeMap<SourceId, Recording>,
    /// Those that were stopped and still write their last pictures.
    ending: Vec<Ending>,
    /// Those that lost the end of their file a moment ago.
    cut: BTreeMap<SourceId, Cut>,
    /// Those that failed and did not write anything since.
    failed: BTreeMap<SourceId, Failed>,
    rooms: Rooms,
    /// Deletes old recordings when there is too little room. Without it nothing is ever deleted.
    cleaner: Option<Cleaner>,
    /// What it said the last time.
    old: Told,
    /// So many hours the program may take. The cameras leave room for what is still to come of it.
    program_hours: u32,
    /// Since when the program is asked for, in seconds since 1970. A clock that is set forwards by hours makes it look
    /// longer; three hours of room stay then too.
    program_since: Option<u64>,
    /// While there is no room for cameras.
    no_room: Option<NoRoom>,
    /// What is wrong with the disk.
    trouble: Said,
    /// What the next recording of the program begins with.
    next: Next,
    memory: Option<Memory>,
    /// What was recorded before the start of the whole strih, until vswitcher knows it.
    before: Option<Entry>,
    /// Writes beside the recordings of the program what was on air.
    lists: Option<Lists>,
}

/// What is on the disk for each. There is nothing any more for a camera while there is still some for the program.
#[derive(Clone, Copy, Default)]
struct Rooms {
    program: Room,
    camera: Room,
}

/// Since the cameras had to end.
#[derive(Clone, Copy)]
struct NoRoom {
    /// For so many minutes of the program they had to leave room.
    minutes: u32,
    /// The least that was left on the disk since.
    least: u64,
}

impl Rooms {
    fn of(self, source: &SourceId) -> Room {
        match is_camera(source) {
            true => self.camera,
            false => self.program,
        }
    }

    /// For the log.
    fn trouble(self) -> String {
        match (self.program, self.camera) {
            (Room::Full(left), _) => format!("only {} GB are left", left / 1_000_000_000),
            (_, Room::Full(_)) => "what is left is for the program, not for cameras".into(),
            _ => String::new(),
        }
    }
}

/// The rates in Mb/s, without the sound.
#[derive(Default)]
struct Next {
    program: u32,
    /// Of each camera that begins with it.
    cameras: Vec<u32>,
}

struct Failed {
    /// Only then it is tried again.
    until: Instant,
    reason: TroubleReason,
    why: Said,
}

struct Ending {
    source: SourceId,
    since: Instant,
    /// Whether it had one when it was stopped.
    has_file: bool,
    recording: Recording,
}

impl Ending {
    /// Asks the recording to end.
    fn of(source: SourceId, recording: Recording) -> Self {
        recording.stop();
        Self {
            source,
            since: Instant::now(),
            has_file: recording.has_file(),
            recording,
        }
    }
}

struct Cut {
    /// So long it is told.
    until: Instant,
    reason: TroubleReason,
}

impl Recorder {
    /// `news` is called from other threads when a recording has something new to say.
    pub fn new(place: Place, rate: NonZeroU32, news: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            place,
            rate,
            news: Arc::new(news),
            wanted: BTreeMap::new(),
            with_program: BTreeSet::new(),
            running: BTreeMap::new(),
            ending: Vec::new(),
            cut: BTreeMap::new(),
            failed: BTreeMap::new(),
            rooms: Rooms::default(),
            cleaner: None,
            old: Told::default(),
            program_hours: 0,
            program_since: None,
            no_room: None,
            trouble: Said::default(),
            next: Next::default(),
            memory: None,
            before: None,
            lists: None,
        }
    }

    /// Has a list written beside each recording of the program.
    pub fn list_cuts(&mut self, lists: Lists) {
        self.lists = Some(lists);
    }

    /// The cameras end while there is still room for what is to come of so many hours of the program.
    pub fn leave_for_the_program(&mut self, hours: u32) {
        self.program_hours = hours;
    }

    /// Has old recordings deleted when there is too little room.
    pub fn make_room(&mut self, cleaner: Cleaner) {
        self.cleaner = Some(cleaner);
    }

    /// Hears every state, also from a vswitcher that does not know yet what is recorded.
    pub fn hear(&self, state: &Arc<State>) {
        if let Some(lists) = &self.lists {
            lists.hear(state);
        }
    }

    /// Keeps in the `memory` what is recorded. What was there `before` is told to vswitcher.
    pub fn remember(&mut self, memory: Memory, before: Option<Entry>) {
        self.memory = Some(memory);
        self.before = before;
    }

    /// The connection to vswitcher is away. What is recorded goes on, only the lists have to know.
    pub fn lose(&self) {
        if let Some(lists) = &self.lists {
            lists.lose();
        }
    }

    /// Takes over what vswitcher wants. It must have heard a report before: one that has just started knows
    /// nothing of the recordings that run, and they would be stopped.
    pub fn follow(&mut self, state: &State) {
        let orders = self.orders(state);
        self.wanted.retain(|source, _| orders.contains_key(source));
        let since = self.since();
        let is_on = orders.contains_key(&SourceId::from(SourceId::PROGRAM));
        self.program_since = is_on.then(|| since.unwrap_or_else(now));
        // One that has just started took it over, and it is asked for now. One that was here all the time knows
        // better.
        self.before = None;
        let cameras = state.camera_recordings.iter();
        let ends = cameras.filter(|(_, recording)| recording.with_program);
        self.with_program = ends.map(|(id, _)| id.clone()).collect();
        for (source, order) in orders {
            let running = self.running.get(&source);
            if running.is_some_and(Recording::has_file) {
                // It keeps what it began with.
                self.wanted.entry(source).or_insert(order);
            } else if self.wanted.insert(source.clone(), order.clone()) != Some(order)
                && let Some(running) = self.running.remove(&source)
            {
                // It waits for its first picture with what was asked for before.
                self.ending.push(Ending::of(source, running));
            }
        }
        let rates = &state.recorder;
        self.next = Next {
            program: rates.program_mbps,
            cameras: vec![rates.camera_mbps; rates.with_program.len()],
        };
        self.tend();
    }

    fn orders(&self, state: &State) -> BTreeMap<SourceId, Order> {
        let order = |source: SourceId, colour, mbps| {
            let order = Order {
                source: source.clone(),
                quality: Quality {
                    colour,
                    mbps,
                    rate: self.rate,
                },
                sound_delay_ms: state.sound.delay_ms,
            };
            (source, order)
        };
        let rates = &state.recorder;
        let program = SourceId::from(SourceId::PROGRAM);
        let program = order(program, Colour::Quarter, rates.program_mbps);
        let program = state.recording.active.then_some(program);
        let cameras = state.camera_recordings.iter();
        let cameras = cameras.filter(|(_, recording)| recording.active);
        let cameras = cameras.map(|(id, _)| order(id.clone(), Colour::Full, rates.camera_mbps));
        cameras.chain(program).collect()
    }

    /// Begins and ends recordings as it is needed now. To be called every second.
    pub fn tend(&mut self) {
        self.look_at_the_disk();
        self.arrange();
        self.before.take_if(|before| !before.is_valid());
        // Until then it is what the next start should know, too.
        if self.before.is_none()
            && let Some(memory) = &mut self.memory
        {
            memory.keep(Recorded {
                wanted: self.wanted.keys().cloned().collect(),
                with_program: self.with_program.clone(),
                program_since: self.program_since,
            });
        }
    }

    /// Lets run what is wanted and what the disk has room for, and nothing else.
    fn arrange(&mut self) {
        self.look_at_the_ends();
        let ended = self
            .running
            .extract_if(.., |_, recording| recording.has_ended());
        for (source, recording) in ended {
            let Some(Failure { reason, why }) = recording.failure() else {
                continue;
            };
            let why = format!("{why:#}");
            let before = self.failed.remove(&source);
            let mut said = before.map(|before| before.why).unwrap_or_default();
            if said.is_new(&why) {
                warn!("the recording of {source} failed: {why}");
            }
            let until = Instant::now() + REST;
            let why = said;
            self.failed.insert(source, Failed { until, reason, why });
        }
        let (wanted, rooms) = (&self.wanted, self.rooms);
        let is_wanted = |source: &SourceId| {
            wanted.contains_key(source) && !matches!(rooms.of(source), Room::Full(_))
        };
        for (source, recording) in self.running.extract_if(.., |source, _| !is_wanted(source)) {
            self.ending.push(Ending::of(source, recording));
        }
        let running = &self.running;
        let writes =
            |source: &SourceId| (running.get(source)).is_some_and(|r| r.told().file.is_some());
        self.failed
            .retain(|source, _| is_wanted(source) && !writes(source));
        for (source, order) in &self.wanted {
            let has_room = matches!(rooms.of(source), Room::Free(_));
            let rests = (self.failed.get(source)).is_some_and(|failed| is_ahead(failed.until));
            if !has_room || rests || self.running.contains_key(source) {
                continue;
            }
            let news = Arc::clone(&self.news);
            match Recording::start(order.clone(), self.place.clone(), move || news()) {
                Ok(recording) => {
                    if let Some(lists) = &self.lists {
                        lists.add(recording.content());
                    }
                    self.running.insert(source.clone(), recording);
                }
                Err(why) => warn!("the recording of {source} does not start: {why}"),
            }
        }
    }

    /// Those that were asked to end and did. One that failed at it lost the last pictures of its file.
    fn look_at_the_ends(&mut self) {
        self.cut.retain(|_, cut| is_ahead(cut.until));
        for ended in (self.ending).extract_if(.., |ending| ending.recording.has_ended()) {
            let Ending {
                source,
                has_file,
                recording,
                ..
            } = ended;
            let Some(Failure { reason, why }) = recording.failure() else {
                continue;
            };
            warn!("the recording of {source} failed as it ended: {why:#}");
            if has_file {
                let until = Instant::now() + TOLD;
                self.cut.insert(source, Cut { until, reason });
            }
        }
    }

    fn look_at_the_disk(&mut self) {
        // Before the disk, see `Told::room`.
        let old = self.cleaner.as_ref().map(Cleaner::told);
        let left = self.place.folder.left();
        // Of a disk that is away nothing can go.
        self.old = old.filter(|_| left.is_ok()).unwrap_or_default();
        // The program goes on for as long as there is really room, and a camera for as long as some can be made.
        let room = left.as_ref().ok().map(|left| self.old.room(*left));
        let then = |before: Room, left: Option<u64>, kept| {
            left.map_or(Room::Away, |left| before.then(left, kept))
        };
        let program = then(self.rooms.program, left.as_ref().ok().copied(), Disk::KEPT);
        if let (Some(no_room), Some(room)) = (&mut self.no_room, room) {
            no_room.least = no_room.least.min(room);
            // Recordings only take room, so something was deleted, or it may be now.
            if room >= no_room.least + MORE {
                self.no_room = None;
            }
        }
        let camera = match program {
            // Whatever may go, the cameras are never the last ones.
            Room::Full(_) => program,
            _ => then(self.rooms.camera, room, self.kept_by_cameras()),
        };
        self.no_room = match camera {
            Room::Free(_) => None,
            Room::Full(left) => {
                let minutes = self.minutes_to_come();
                let least = self.no_room.map_or(left, |no_room| no_room.least);
                Some(NoRoom { minutes, least })
            }
            Room::Away => self.no_room,
        };
        self.rooms = Rooms { program, camera };
        let trouble = left.map_or_else(|why| why.to_string(), |_| self.rooms.trouble());
        if self.trouble.is_new(&trouble) {
            match trouble.as_str() {
                "" => info!("the disk of the recordings has room again"),
                why => warn!("the disk of the recordings: {why}"),
            }
        }
    }

    fn kept_by_cameras(&self) -> u64 {
        // The file that is written keeps its rate until its end.
        let now = self.wanted.get(&SourceId::from(SourceId::PROGRAM));
        let mbps = now.map_or(self.next.program, |order| order.quality.mbps);
        Disk::kept_by_cameras(self.minutes_to_come(), mbps)
    }

    /// For so many minutes of the program the cameras leave room now. When they had to end, it gets no less: the program
    /// takes a little less than it may, and they would begin again and again for a moment.
    fn minutes_to_come(&self) -> u32 {
        let recorded = (self.since()).map_or(0, |since| now().saturating_sub(since));
        let minutes = Disk::minutes_to_come(self.program_hours, Duration::from_secs(recorded));
        minutes.max(self.no_room.map_or(0, |no_room| no_room.minutes))
    }

    /// A start of the whole strih in the middle of a service does not begin the hours anew.
    fn since(&self) -> Option<u64> {
        let before = self.before.as_ref();
        self.program_since
            .or_else(|| before.and_then(|before| before.recorded.program_since))
    }

    pub fn report(&self, sound: Signal) -> Report {
        let told: BTreeMap<_, _> = self.running.iter().map(|(s, r)| (s, r.told())).collect();
        let trouble = |source| {
            let now = told.get(source).and_then(|told| told.trouble);
            // A new attempt has proved nothing yet.
            let before = self.failed.get(source).map(|failed| failed.reason);
            match self.rooms.of(source) {
                Room::Away => Some(TroubleReason::CannotWrite),
                Room::Full(_) => Some(TroubleReason::DiskFull),
                Room::Free(_) => now.or(before),
            }
        };
        let troubles = self.wanted.keys().filter_map(|source| {
            Some(Trouble {
                source: source.clone(),
                reason: trouble(source)?,
            })
        });
        let files = told.values().filter_map(|told| told.file.clone());
        // Those that still wait for their end may get it yet, or not.
        let late = self.ending.iter().filter(|ending| {
            let is_late = ending.since.elapsed() >= ENOUGH;
            ending.has_file && is_late && !ending.recording.has_ended()
        });
        let late = late.map(|ending| {
            let trouble = ending.recording.told().trouble;
            let reason = trouble.unwrap_or(TroubleReason::CannotWrite);
            (&ending.source, reason)
        });
        let cut = self.cut.iter().map(|(source, cut)| (source, cut.reason));
        let cut: BTreeMap<_, _> = cut.chain(late).collect();
        let cut = cut.into_iter().map(|(source, reason)| Trouble {
            source: source.clone(),
            reason,
        });
        let before = self.before.as_ref().map(|before| &before.recorded);
        let wanted = before.into_iter().flat_map(|before| &before.wanted);
        let wanted: BTreeSet<_> = wanted.chain(self.wanted.keys()).cloned().collect();
        let with_program = before.into_iter().flat_map(|before| &before.with_program);
        let with_program: BTreeSet<_> = with_program.chain(&self.with_program).cloned().collect();
        Report {
            wanted: wanted.into_iter().collect(),
            with_program: with_program.into_iter().collect(),
            troubles: troubles.collect(),
            cut: cut.collect(),
            ndi: BTreeMap::new(),
            recordings: files.collect(),
            disk: self.disk(),
            old_stay: self.old.stays,
            sound,
            sound_counts: None,
        }
    }

    /// For what is to be recorded and has room, or when nothing is, for what the next recording of the program begins
    /// with.
    fn disk(&self) -> Disk {
        let runs = self.wanted.iter();
        let runs = runs.filter(|(source, _)| matches!(self.rooms.of(source), Room::Free(_)));
        let mut files: Vec<_> = runs
            .map(|(source, order)| (is_camera(source), order.quality.mbps))
            .collect();
        if files.is_empty() {
            files.push((false, self.next.program));
            files.extend(self.next.cameras.iter().map(|mbps| (true, *mbps)));
        }
        let left = self.rooms.program.left();
        let room = self.old.room(left);
        let cameras = files.iter().filter(|(is_camera, _)| *is_camera);
        let cameras = cameras.map(|(_, mbps)| mbps + Disk::SOUND_MBPS).sum();
        let program = files.iter().find(|(is_camera, _)| !is_camera);
        let disk = match program {
            Some((_, mbps)) if cameras > 0 => {
                Disk::beside_the_program(room, *mbps, cameras, self.minutes_to_come())
            }
            Some((_, mbps)) => Disk::of(room, mbps + Disk::SOUND_MBPS, Disk::KEPT),
            None => Disk::of(room, cameras, self.kept_by_cameras()),
        };
        disk.with_old(left, self.old.may_go)
    }

    /// Ends everything and waits for the files, at most `until` then.
    pub fn end(mut self, until: Instant) {
        // That the program ends does not mean that nothing is to be recorded.
        let memory = self.memory.take();
        self.wanted.clear();
        self.tend();
        let late = |ending: &&Ending| !ending.recording.has_ended();
        while let Some(late) = self.ending.iter().find(late) {
            if Instant::now() >= until {
                warn!("the recording of {} does not come to its end", late.source);
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        self.look_at_the_ends();
        if let Some(lists) = self.lists.take() {
            lists.end(until);
        }
        if let Some(memory) = memory {
            memory.end(until);
        }
    }
}

fn is_camera(source: &SourceId) -> bool {
    source.as_str() != SourceId::PROGRAM
}

pub(crate) fn is_ahead(moment: Instant) -> bool {
    Instant::now().checked_duration_since(moment).is_none()
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
    use std::thread::sleep;

    use jiff::ZonedDateTime;
    use rig_core::slots::Ticks;
    use tempfile::tempdir;
    use vs_core::Switcher;

    use super::*;
    use crate::disk::standing::Standing;
    use crate::disk::{Begun, Folder, Store};
    use crate::files::{HEIGHT, WIDTH, probe, unit};
    use crate::old::Word;
    use crate::recording::{Card, Encoding, Next, Packet, Packets, Reel, Refused};
    use crate::tape::Tape;

    /// Its packets end long after everything was asked to end.
    #[derive(Default)]
    struct Slow {
        reels: AtomicU32,
        is_dark: Arc<AtomicBool>,
        /// While it is held, whoever looks for a picture waits.
        gate: Arc<Mutex<()>>,
        /// How often somebody looked for one.
        looks: Arc<AtomicU32>,
        /// The rates that were asked for.
        begun: Arc<Mutex<Vec<u32>>>,
        news: Arc<AtomicU32>,
    }

    struct SlowReel {
        is_dark: Arc<AtomicBool>,
        gate: Arc<Mutex<()>>,
        looks: Arc<AtomicU32>,
        begun: Arc<Mutex<Vec<u32>>>,
        to: Option<Sender<Packet>>,
    }

    struct SlowPackets(Receiver<Packet>);

    impl Card for Slow {
        fn reel(&self, _: &SourceId) -> anyhow::Result<Box<dyn Reel>> {
            self.reels.fetch_add(1, Relaxed);
            Ok(Box::new(SlowReel {
                is_dark: Arc::clone(&self.is_dark),
                gate: Arc::clone(&self.gate),
                looks: Arc::clone(&self.looks),
                begun: Arc::clone(&self.begun),
                to: None,
            }))
        }
    }

    impl Reel for SlowReel {
        fn next(&mut self, within: Duration) -> anyhow::Result<Option<i64>> {
            sleep(within / 10);
            self.looks.fetch_add(1, Relaxed);
            drop(self.gate.lock().unwrap());
            Ok((!self.is_dark.load(Relaxed)).then(|| (Ticks::now() * 100) as i64))
        }

        fn begin(&mut self, quality: &Quality) -> anyhow::Result<Encoding> {
            self.begun.lock().unwrap().push(quality.mbps);
            let (to, from) = channel();
            self.to = Some(to);
            Ok(Encoding {
                width: WIDTH,
                height: HEIGHT,
                packets: Box::new(SlowPackets(from)),
            })
        }

        fn fresh(&mut self, grid_ns: i64) -> anyhow::Result<()> {
            let (data, key) = unit(0);
            let packet = Packet { grid_ns, key, data };
            let sent = self.to.as_ref().unwrap().send(packet);
            Ok(sent.map_err(|_| Refused::NobodyTakes)?)
        }

        fn again(&mut self, grid_ns: i64) -> anyhow::Result<()> {
            self.fresh(grid_ns)
        }
    }

    impl Packets for SlowPackets {
        fn next(&mut self, within: Duration) -> anyhow::Result<Next> {
            Ok(match self.0.recv_timeout(within) {
                Ok(packet) => Next::Packet(packet),
                Err(RecvTimeoutError::Timeout) => Next::Nothing,
                Err(RecvTimeoutError::Disconnected) => {
                    sleep(Duration::from_millis(300));
                    Next::End
                }
            })
        }
    }

    fn recorder(folder: &Path, card: &Arc<Slow>) -> Recorder {
        recorder_to(Folder::new(folder), card)
    }

    fn recorder_to(folder: impl Store + 'static, card: &Arc<Slow>) -> Recorder {
        let place = Place {
            card: Arc::<Slow>::clone(card),
            folder: Arc::new(folder),
            tape: Arc::new(Tape::default()),
        };
        let news = Arc::clone(&card.news);
        Recorder::new(place, 30.try_into().unwrap(), move || {
            news.fetch_add(1, Relaxed);
        })
    }

    fn standing(folder: &Path, gate: &Arc<Mutex<bool>>) -> Standing<Folder> {
        Standing {
            on: Folder::new(folder),
            gate: Arc::clone(gate),
        }
    }

    fn wait(what: &str, is_so: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !is_so() {
            assert!(Instant::now() < end, "{what} does not come");
            sleep(Duration::from_millis(5));
        }
    }

    fn state(is_recording: bool) -> State {
        let mut state = Switcher::new(vs_desk::strih("test", "0")).unwrap().state();
        state.recording.active = is_recording;
        // It knows the recorder already.
        state.recorder.disk = Some(Disk::default());
        state
    }

    fn reasons(recorder: &Recorder) -> Vec<TroubleReason> {
        let troubles = recorder.report(Signal::Off).troubles;
        troubles.into_iter().map(|trouble| trouble.reason).collect()
    }

    #[test]
    fn a_file_is_complete_when_the_program_ends_right_after_the_recording() {
        let dir = tempdir().unwrap();
        let card = Arc::default();
        let mut recorder = recorder(dir.path(), &card);
        recorder.follow(&state(true));
        wait("the file", || {
            !recorder.report(Signal::Off).recordings.is_empty()
        });
        // Some pictures later there is still nothing else to say.
        sleep(Duration::from_millis(100));
        assert_eq!(card.news.load(Relaxed), 1);
        let file = recorder.report(Signal::Off).recordings.remove(0).file;
        recorder.follow(&state(false));
        assert_eq!(recorder.report(Signal::Off).recordings, []);
        recorder.end(Instant::now() + Duration::from_secs(20));
        // Only a complete file knows its length.
        let duration = probe(&dir.path().join(file))["format"]["duration"].clone();
        assert!(duration.is_string(), "{duration}");
    }

    /// Whoever writes the list sees by that when a file is complete.
    #[test]
    fn a_recording_that_is_over_gives_its_content_away() {
        let dir = tempdir().unwrap();
        let mut recorder = recorder(dir.path(), &Arc::default());
        recorder.follow(&state(true));
        wait("the file", || {
            !recorder.report(Signal::Off).recordings.is_empty()
        });
        let mut content = recorder.running[&SourceId::from("program")].content();
        assert!(Arc::get_mut(&mut content).is_none());
        let file = recorder.report(Signal::Off).recordings.remove(0).file;
        recorder.follow(&state(false));
        let end = Instant::now() + Duration::from_secs(20);
        while Arc::get_mut(&mut content).is_none() {
            assert!(Instant::now() < end, "somebody keeps it");
            sleep(Duration::from_millis(5));
            recorder.tend();
        }
        let footage = content.footage().unwrap();
        let is = probe(&dir.path().join(&file));
        let packets = is["packets"].as_array().unwrap().iter();
        let pictures = packets.filter(|packet| packet["stream_index"] == 0).count();
        assert_eq!((footage.file, footage.pictures), (file, pictures as u64));
        assert_eq!(footage.size, (WIDTH, HEIGHT));
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    /// Takes recordings and breaks whoever writes a list.
    struct NoLists(Folder);

    impl Store for NoLists {
        fn left(&self) -> io::Result<u64> {
            self.0.left()
        }

        fn begin(
            &self,
            source: &SourceId,
            start: &ZonedDateTime,
        ) -> io::Result<(Begun, vs_api::Recorded)> {
            self.0.begin(source, start)
        }

        fn replace(&self, name: &str, _: &[u8]) -> io::Result<()> {
            panic!("{name} is not taken")
        }
    }

    #[test]
    fn a_fault_in_the_lists_costs_no_recording() {
        let dir = tempdir().unwrap();
        let mut recorder = recorder(dir.path(), &Arc::default());
        let broken = Arc::new(NoLists(Folder::new(dir.path())));
        recorder.list_cuts(Lists::start(broken, 30.try_into().unwrap()).unwrap());
        let mut recorded = state(true);
        recorded.at_ms = Some(1_000);
        let is_over = |recorder: &Recorder| recorder.lists.as_ref().unwrap().is_over();
        for _ in 0..2 {
            recorder.hear(&Arc::new(recorded.clone()));
            recorder.follow(&recorded);
            wait("the file", || {
                !recorder.report(Signal::Off).recordings.is_empty()
            });
            wait("the fault", || is_over(&recorder));
            let report = recorder.report(Signal::Off);
            assert_eq!((report.troubles, report.cut), (vec![], vec![]));
            recorder.follow(&state(false));
        }
        recorder.end(Instant::now() + Duration::from_secs(20));
        let files = std::fs::read_dir(dir.path()).unwrap();
        let files = files.map(|file| probe(&file.unwrap().path())["format"]["duration"].clone());
        let files: Vec<_> = files.collect();
        assert!(files.len() == 2 && files.iter().all(serde_json::Value::is_string));
    }

    #[test]
    fn nothing_begins_on_a_full_disk_and_what_runs_ends() {
        let dir = tempdir().unwrap();
        let card = Arc::default();
        let mut recorder = recorder(dir.path(), &card);
        recorder.follow(&state(true));
        wait("the reel", || card.reels.load(Relaxed) == 1);
        assert_eq!((recorder.running.len(), reasons(&recorder).len()), (1, 0));
        recorder.rooms.program = Room::Full(7);
        recorder.arrange();
        assert_eq!((recorder.running.len(), recorder.ending.len()), (0, 1));
        assert_eq!(reasons(&recorder), [TroubleReason::DiskFull]);
        let disk = recorder.report(Signal::Off).disk;
        assert_eq!((disk.free_gb, disk.minutes_left), (0, 0));
        recorder.rooms.program = Room::Away;
        recorder.arrange();
        assert_eq!(reasons(&recorder), [TroubleReason::CannotWrite]);
        assert_eq!(card.reels.load(Relaxed), 1, "nothing began");
        // There is room on this disk.
        recorder.tend();
        assert_eq!((recorder.running.len(), reasons(&recorder).len()), (1, 0));
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    #[test]
    fn a_picture_may_take_a_moment_to_come() {
        let dir = tempdir().unwrap();
        let card = Arc::<Slow>::default();
        card.is_dark.store(true, Relaxed);
        let mut recorder = recorder(dir.path(), &card);
        let start = Instant::now();
        recorder.follow(&state(true));
        wait("the trouble", || !reasons(&recorder).is_empty());
        assert_eq!(reasons(&recorder), [TroubleReason::NoPicture]);
        assert!(start.elapsed() >= Duration::from_secs(2));
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    #[test]
    fn a_disk_that_stands_is_told_until_it_goes_on() {
        let dir = tempdir().unwrap();
        let gate = Arc::default();
        let mut recorder = recorder_to(standing(dir.path(), &gate), &Arc::default());
        recorder.follow(&state(true));
        let files = |recorder: &Recorder| recorder.report(Signal::Off).recordings;
        wait("the file", || !files(&recorder).is_empty());
        let stands = gate.lock().unwrap();
        wait("the trouble", || !reasons(&recorder).is_empty());
        assert_eq!(reasons(&recorder), [TroubleReason::CannotWrite]);
        assert_eq!(files(&recorder), [], "nothing is written");
        drop(stands);
        wait("the file", || !files(&recorder).is_empty());
        assert_eq!(reasons(&recorder), []);
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    #[test]
    fn a_disk_that_stands_before_there_is_a_file_is_told() {
        let dir = tempdir().unwrap();
        let gate = Arc::default();
        let mut recorder = recorder_to(standing(dir.path(), &gate), &Arc::default());
        let stands = gate.lock().unwrap();
        recorder.follow(&state(true));
        wait("the trouble", || !reasons(&recorder).is_empty());
        assert_eq!(reasons(&recorder), [TroubleReason::CannotWrite]);
        drop(stands);
        wait("the file", || {
            !recorder.report(Signal::Off).recordings.is_empty()
        });
        assert_eq!(reasons(&recorder), []);
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    #[test]
    fn new_settings_leave_a_file_alone_also_while_the_disk_stands() {
        let dir = tempdir().unwrap();
        let (gate, card) = (Arc::default(), Arc::<Slow>::default());
        let mut recorder = recorder_to(standing(dir.path(), &gate), &card);
        recorder.follow(&state(true));
        let files = |recorder: &Recorder| recorder.report(Signal::Off).recordings;
        wait("the file", || !files(&recorder).is_empty());
        let file = files(&recorder).remove(0).file;
        let stands = gate.lock().unwrap();
        wait("the trouble", || !reasons(&recorder).is_empty());
        let mut changed = state(true);
        changed.recorder.program_mbps += 1;
        recorder.follow(&changed);
        drop(stands);
        wait("the file", || !files(&recorder).is_empty());
        assert_eq!(files(&recorder)[0].file, file);
        assert_eq!(card.reels.load(Relaxed), 1);
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    #[test]
    fn a_file_that_loses_its_end_is_told_for_a_while() {
        let dir = tempdir().unwrap();
        let gate = Arc::default();
        let mut recorder = recorder_to(standing(dir.path(), &gate), &Arc::default());
        recorder.follow(&state(true));
        wait("the file", || {
            !recorder.report(Signal::Off).recordings.is_empty()
        });
        recorder.follow(&state(false));
        assert_eq!(recorder.report(Signal::Off).cut, []);
        // It still has to write what came last.
        *gate.lock().unwrap() = true;
        let end = Instant::now() + Duration::from_secs(20);
        while recorder.report(Signal::Off).cut.is_empty() {
            assert!(Instant::now() < end, "nothing is told");
            sleep(Duration::from_millis(5));
            recorder.tend();
        }
        let cut = recorder.report(Signal::Off).cut.remove(0);
        assert_eq!(cut.source.as_str(), SourceId::PROGRAM);
        assert_eq!(cut.reason, TroubleReason::CannotWrite);
        recorder.tend();
        assert_eq!(recorder.report(Signal::Off).cut, [cut], "it stays");
        let cut = recorder.cut.values_mut().next().unwrap();
        cut.until = Instant::now();
        recorder.tend();
        assert_eq!(recorder.report(Signal::Off).cut, []);
    }

    #[test]
    fn a_file_that_waits_for_its_end_is_told_until_it_has_it() {
        let dir = tempdir().unwrap();
        let gate = Arc::default();
        let mut recorder = recorder_to(standing(dir.path(), &gate), &Arc::default());
        recorder.follow(&state(true));
        wait("the file", || {
            !recorder.report(Signal::Off).recordings.is_empty()
        });
        let stands = gate.lock().unwrap();
        recorder.follow(&state(false));
        recorder.tend();
        assert_eq!(recorder.report(Signal::Off).cut, [], "it needs a moment");
        wait("the trouble", || {
            !recorder.report(Signal::Off).cut.is_empty()
        });
        let cut = recorder.report(Signal::Off).cut.remove(0);
        assert_eq!(cut.source.as_str(), SourceId::PROGRAM);
        assert_eq!(cut.reason, TroubleReason::CannotWrite);
        drop(stands);
        let end = Instant::now() + Duration::from_secs(20);
        while !recorder.report(Signal::Off).cut.is_empty() {
            assert!(Instant::now() < end, "it is told for ever");
            sleep(Duration::from_millis(5));
            recorder.tend();
        }
        // The file may have ended after the last look.
        recorder.tend();
        assert!(recorder.ending.is_empty() && recorder.cut.is_empty());
    }

    #[test]
    fn a_file_that_fails_is_never_told_as_a_trouble_of_the_card() {
        let dir = tempdir().unwrap();
        let gate = Arc::default();
        let recorder = recorder_to(standing(dir.path(), &gate), &Arc::default());
        let state = state(true);
        let order = recorder.orders(&state).into_values().next().unwrap();
        // Every news waits until it was looked at.
        let (news, comes) = sync_channel(0);
        let (look, looked) = channel();
        let looked = Mutex::new(looked);
        let recording = Recording::start(order, recorder.place.clone(), move || {
            news.send(()).unwrap();
            looked.lock().unwrap().recv().unwrap();
        });
        let recording = recording.unwrap();
        let next = || {
            comes.recv_timeout(Duration::from_secs(20)).unwrap();
            let told = recording.told();
            look.send(()).unwrap();
            (told.file.is_some(), told.trouble)
        };
        assert_eq!(next(), (true, None));
        *gate.lock().unwrap() = true;
        assert_eq!(next(), (false, Some(TroubleReason::CannotWrite)));
        wait("the end", || recording.has_ended());
    }

    #[test]
    fn new_settings_are_for_what_has_no_file_yet() {
        let dir = tempdir().unwrap();
        let card = Arc::<Slow>::default();
        card.is_dark.store(true, Relaxed);
        let mut recorder = recorder(dir.path(), &card);
        let with = |mbps| {
            let mut state = state(true);
            state.recorder.program_mbps = mbps;
            state
        };
        let gate = card.gate.lock().unwrap();
        recorder.follow(&with(20));
        wait("the look for a picture", || card.looks.load(Relaxed) == 1);
        recorder.follow(&with(30));
        card.is_dark.store(false, Relaxed);
        // The first picture comes to the one that was asked to end just before.
        drop(gate);
        let files = |recorder: &Recorder| recorder.report(Signal::Off).recordings;
        wait("the file", || !files(&recorder).is_empty());
        assert_eq!(*card.begun.lock().unwrap(), [30]);

        let file = files(&recorder).remove(0).file;
        recorder.follow(&with(40));
        assert_eq!(files(&recorder)[0].file, file, "it goes on");
        assert_eq!(card.reels.load(Relaxed), 2);
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    #[test]
    fn without_a_recording_the_time_left_is_for_the_program() {
        let dir = tempdir().unwrap();
        let mut recorder = recorder(dir.path(), &Arc::default());
        recorder.follow(&state(false));
        recorder.rooms.program = Room::Free(400_000_000_000);
        let disk = recorder.report(Signal::Off).disk;
        assert_eq!(disk, Disk::of(400_000_000_000, 20 + 3, Disk::KEPT));
    }

    /// A disk that has as much room as the test says.
    struct Small(Folder, Arc<AtomicU64>);

    impl Store for Small {
        fn left(&self) -> io::Result<u64> {
            Ok(self.1.load(Relaxed))
        }

        fn begin(
            &self,
            source: &SourceId,
            start: &ZonedDateTime,
        ) -> io::Result<(Begun, vs_api::Recorded)> {
            self.0.begin(source, start)
        }

        fn replace(&self, name: &str, text: &[u8]) -> io::Result<()> {
            self.0.replace(name, text)
        }
    }

    /// The program is worth more than a camera beside it.
    #[test]
    fn a_camera_ends_while_there_is_room_for_the_program() {
        // Three hours of the program with its sound, and what always stays free.
        const FOR_PROGRAM: u64 = 33_050_000_000;
        let dir = tempdir().unwrap();
        let left = Arc::new(AtomicU64::new(40_000_000_000));
        let small = Small(Folder::new(dir.path()), Arc::clone(&left));
        let mut recorder = recorder_to(small, &Arc::default());
        recorder.leave_for_the_program(3);
        let mut both = state(true);
        let camera = vs_api::Recording {
            active: true,
            ..Default::default()
        };
        both.camera_recordings.insert("cam2".into(), camera);
        recorder.follow(&both);
        wait("the files", || {
            recorder.report(Signal::Off).recordings.len() == 2
        });
        let then = |recorder: &mut Recorder, bytes| {
            left.store(bytes, Relaxed);
            recorder.tend();
            let report = recorder.report(Signal::Off);
            let troubles = report.troubles.into_iter();
            let troubles: Vec<_> = troubles.map(|t| (t.source.0, t.reason)).collect();
            let running: Vec<_> = recorder.running.keys().map(|s| s.0.clone()).collect();
            (running, troubles, report.disk.minutes_left)
        };
        let full = |source: &str| (source.to_owned(), TroubleReason::DiskFull);
        let [cam2, on_air] = ["cam2", "program"].map(str::to_owned);
        let all = vec![cam2, on_air.clone()];
        // 126 Mb/s for both are 945 MB in a minute, 23 for the program 172.5.
        let [much, just] = [40_000_000_000, FOR_PROGRAM].map(|bytes| then(&mut recorder, bytes));
        assert_eq!(much, (all.clone(), vec![], 7));
        assert_eq!(just, (all.clone(), vec![], 0));
        let alone = |minutes| (vec![on_air.clone()], vec![full("cam2")], minutes);
        assert_eq!(then(&mut recorder, FOR_PROGRAM - 1), alone(179));
        assert_eq!(then(&mut recorder, FOR_PROGRAM + 999_999_999), alone(185));
        let again = then(&mut recorder, FOR_PROGRAM + 1_000_000_000);
        assert_eq!(again, (all, vec![], 1));
        wait("another file", || {
            recorder.report(Signal::Off).recordings.len() == 2
        });
        let nothing = (vec![], vec![full("cam2"), full("program")], 0);
        assert_eq!(then(&mut recorder, 1_999_999_999), nothing);
        recorder.end(Instant::now() + Duration::from_secs(20));
        // The program went on in its file whatever the camera did.
        let names = std::fs::read_dir(dir.path()).unwrap();
        let names = names.map(|file| file.unwrap().file_name().into_string().unwrap());
        let (cameras, programs): (Vec<_>, Vec<_>) = names.partition(|name| name.contains("cam2"));
        assert_eq!((cameras.len(), programs.len()), (2, 1));
    }

    /// The disk is kept nearly full, so what is free says little.
    #[test]
    fn a_camera_goes_on_as_long_as_something_old_may_go() {
        const GB: u64 = 1_000_000_000;
        let dir = tempdir().unwrap();
        let left = Arc::new(AtomicU64::new(60 * GB));
        let told = |left: u64, may_go: u64| Told {
            left: left * GB,
            may_go: may_go * GB,
            stays: false,
        };
        let word = |told| Word::new(told, Duration::from_secs(60));
        let old = Arc::new(Mutex::new(word(told(60, 155))));
        let mut recorder = recorder_to(
            Small(Folder::new(dir.path()), Arc::clone(&left)),
            &Arc::default(),
        );
        recorder.make_room(Cleaner::saying(&old));
        recorder.leave_for_the_program(7);
        recorder.follow(&state(true));
        let look = |recorder: &mut Recorder, free: u64, old_ones| {
            left.store(free * GB, Relaxed);
            *old.lock().unwrap() = word(old_ones);
            recorder.look_at_the_disk();
            let has_room = |room| matches!(room, Room::Free(_));
            [recorder.rooms.camera, recorder.rooms.program].map(has_room)
        };
        // 74.45 GB are for the program.
        assert_eq!(look(&mut recorder, 60, told(60, 155)), [true, true]);
        let Report { disk, old_stay, .. } = recorder.report(Signal::Off);
        assert_eq!((disk.free_gb, disk.may_go_gb, old_stay), (60, 155, false));
        // 213 GB with 172.5 MB in a minute.
        assert_eq!(disk.minutes_left, 1234);
        assert_eq!(look(&mut recorder, 59, told(60, 16)), [true, true]);
        assert_eq!(look(&mut recorder, 59, told(60, 15)), [false, true]);
        // A file goes, and it does not look as if there were more room.
        assert_eq!(look(&mut recorder, 70, told(59, 15)), [false, true]);
        assert_eq!(look(&mut recorder, 70, told(70, 4)), [false, true]);
        // The program does not live of what may go.
        assert_eq!(look(&mut recorder, 1, told(1, 155)), [false, false]);
        let stays = Told {
            stays: true,
            ..told(60, 0)
        };
        assert_eq!(look(&mut recorder, 60, stays), [false, true]);
        assert!(recorder.report(Signal::Off).old_stay);
        // Somebody takes the disk away.
        *old.lock().unwrap() = word(told(60, 155));
        recorder.place.folder = Arc::new(Folder::new(&dir.path().join("disk")));
        recorder.look_at_the_disk();
        assert_eq!(recorder.report(Signal::Off).disk, Disk::default());
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    /// A disk on which a file goes at the moment when somebody asks how much is free.
    struct Going(Small, Arc<Mutex<Word>>);

    impl Store for Going {
        fn left(&self) -> io::Result<u64> {
            let told = &mut self.1.lock().unwrap().told;
            let left = told.left;
            told.left += told.may_go;
            told.may_go = 0;
            Ok(left)
        }

        fn begin(
            &self,
            source: &SourceId,
            start: &ZonedDateTime,
        ) -> io::Result<(Begun, vs_api::Recorded)> {
            self.0.begin(source, start)
        }

        fn replace(&self, name: &str, text: &[u8]) -> io::Result<()> {
            self.0.replace(name, text)
        }
    }

    #[test]
    fn a_file_that_goes_just_now_ends_no_camera() {
        const GB: u64 = 1_000_000_000;
        let dir = tempdir().unwrap();
        let told = Told {
            left: 50 * GB,
            may_go: 30 * GB,
            stays: false,
        };
        let told = Arc::new(Mutex::new(Word::new(told, Duration::from_secs(60))));
        let small = Small(Folder::new(dir.path()), Arc::default());
        let mut recorder = recorder_to(Going(small, Arc::clone(&told)), &Arc::default());
        recorder.make_room(Cleaner::saying(&told));
        recorder.leave_for_the_program(7);
        recorder.follow(&state(false));
        for _ in 0..2 {
            assert_eq!(recorder.rooms.camera, Room::Free(80 * GB));
            recorder.look_at_the_disk();
        }
    }

    /// Seven hours were left free to the very end, and the cameras ended hours too early (#95).
    #[test]
    fn the_room_for_the_program_gets_smaller_while_it_is_recorded() {
        const HOUR: u64 = 3600;
        let dir = tempdir().unwrap();
        let mut recorder = recorder(dir.path(), &Arc::default());
        recorder.leave_for_the_program(7);
        recorder.follow(&state(false));
        // 23 Mb/s with its sound are 10.35 GB in an hour, and 2 GB stay free.
        let kept = |recorder: &Recorder| recorder.kept_by_cameras() / 1_000_000;
        assert_eq!(kept(&recorder), 74_450);
        let recorded = |hours| Recorded {
            wanted: ["program".into()].into(),
            program_since: Some(now() - hours * HOUR - 5),
            ..Recorded::default()
        };
        // It is known before vswitcher says a word, and it holds when it says it.
        let (path, before) = (dir.path().join("recorded.json"), recorded(3));
        let (memory, _) = Memory::open(path.clone()).unwrap();
        recorder.remember(memory, Some(Entry::of(before.clone())));
        assert_eq!(kept(&recorder), 43_400);
        recorder.follow(&state(true));
        assert_eq!(recorder.program_since, before.program_since);
        assert_eq!(kept(&recorder), 43_400);
        // The next start will know it too.
        let memory = recorder.memory.take().unwrap();
        memory.end(Instant::now() + Duration::from_secs(20));
        let kept_on_disk = Memory::open(path).unwrap().1.unwrap().recorded;
        assert_eq!(kept_on_disk, before);
        recorder.program_since = recorded(9).program_since;
        recorder.follow(&state(true));
        assert_eq!(kept(&recorder), 33_050, "three hours stay");
        // The next one has all of its hours again.
        recorder.follow(&state(false));
        assert_eq!((recorder.program_since, kept(&recorder)), (None, 74_450));
        let start = now();
        recorder.follow(&state(true));
        assert!((start..=now()).contains(&recorder.program_since.unwrap()));
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    /// The program writes a little less than it may, so there is more and more room beside what it needs.
    #[test]
    fn a_camera_that_ended_for_want_of_room_does_not_begin_again_by_itself() {
        let dir = tempdir().unwrap();
        let left = Arc::new(AtomicU64::new(100_000_000_000));
        let small = Small(Folder::new(dir.path()), Arc::clone(&left));
        let mut recorder = recorder_to(small, &Arc::default());
        recorder.leave_for_the_program(7);
        recorder.follow(&state(true));
        let has_room = |recorder: &mut Recorder, hours: u64, bytes: u64| {
            recorder.program_since = Some(now() - hours * 3600 - 5);
            left.store(bytes, Relaxed);
            recorder.look_at_the_disk();
            matches!(recorder.rooms.camera, Room::Free(_))
        };
        // After an hour 64.1 GB are for the program.
        assert!(has_room(&mut recorder, 1, 64_100_000_000));
        assert!(!has_room(&mut recorder, 1, 64_099_999_999));
        // Four hours later it would be 33.05.
        assert!(!has_room(&mut recorder, 5, 40_000_000_000));
        assert!(!has_room(&mut recorder, 5, 39_000_000_001));
        assert!(!has_room(&mut recorder, 5, 40_000_000_000));
        // A disk that was away for a moment is no new room.
        recorder.rooms.camera = Room::Away;
        assert!(!has_room(&mut recorder, 5, 40_000_000_000));
        // Somebody deletes one file and then another. From then on it is reckoned as before.
        assert!(!has_room(&mut recorder, 5, 40_000_000_000));
        assert!(has_room(&mut recorder, 5, 40_000_000_001));
        assert!(has_room(&mut recorder, 5, 33_050_000_000));
        // There has to be enough of it all the same.
        assert!(!has_room(&mut recorder, 5, 32_000_000_000));
        assert!(!has_room(&mut recorder, 5, 34_049_999_999));
        assert!(has_room(&mut recorder, 5, 34_050_000_000));
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    /// Its file keeps the rate that it began with. Another one is for the next file.
    #[test]
    fn another_rate_for_the_program_ends_no_camera() {
        let dir = tempdir().unwrap();
        let left = Arc::new(AtomicU64::new(40_000_000_000));
        let small = Small(Folder::new(dir.path()), left);
        let mut recorder = recorder_to(small, &Arc::default());
        recorder.leave_for_the_program(3);
        let mut both = state(true);
        let camera = vs_api::Recording {
            active: true,
            ..Default::default()
        };
        both.camera_recordings.insert("cam2".into(), camera);
        recorder.follow(&both);
        wait("the files", || {
            recorder.report(Signal::Off).recordings.len() == 2
        });
        // Three hours with 63 Mb/s are 85 GB.
        both.recorder.program_mbps = 60;
        recorder.follow(&both);
        assert_eq!((recorder.running.len(), reasons(&recorder)), (2, vec![]));
        recorder.end(Instant::now() + Duration::from_secs(20));
    }

    #[test]
    fn the_log_says_what_is_wrong_with_the_disk() {
        let (free, full) = (Room::Free(9_000_000_000), Room::Full(1_900_000_000));
        let trouble = |program, camera| Rooms { program, camera }.trouble();
        assert_eq!(trouble(free, free), "");
        assert_eq!(trouble(full, full), "only 1 GB are left");
        let alone = "what is left is for the program, not for cameras";
        assert_eq!(trouble(free, full), alone);
    }

    /// Whoever looks before the production sees what it will need.
    #[test]
    fn without_a_recording_the_time_left_counts_the_cameras_that_begin_with_the_program() {
        let dir = tempdir().unwrap();
        let mut recorder = recorder(dir.path(), &Arc::default());
        let mut state = state(false);
        state.recorder.with_program = vec!["cam2".into(), "cam3".into()];
        recorder.follow(&state);
        recorder.rooms.program = Room::Free(400_000_000_000);
        // 23 Mb/s and two times 103 are 28.625 MB in a second.
        let minutes = |recorder: &Recorder| recorder.report(Signal::Off).disk.minutes_left;
        assert_eq!(minutes(&recorder), 231);
        // Two hours are for the program to the very end: 20.7 GB. When there is less, the cameras will not begin.
        recorder.leave_for_the_program(2);
        assert_eq!(minutes(&recorder), 219);
        recorder.rooms.program = Room::Free(22_000_000_000);
        assert_eq!(minutes(&recorder), 0);
    }

    #[test]
    fn a_failure_rests_for_a_while() {
        let now = Instant::now();
        assert!(is_ahead(now + Duration::from_secs(60)));
        assert!(!is_ahead(now));
    }
}
