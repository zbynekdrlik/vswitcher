use std::fs;
use std::io::Read;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use tempfile::{TempDir, tempdir};
use vs_api::{Signal, SoundCounts, SourceId, State};
use vs_media::{Colour, Ears, Media, Setup, place};

use crate::air::Pretend as Air;
use crate::files::{probe, unit};
use crate::pretend::Pretend;
use crate::sound::{hum, sample};
use crate::vswitcher::{LIMIT, Vswitcher};

/// A program that records, and what is around it.
pub struct Studio {
    pub vswitcher: Vswitcher,
    pub card: Pretend,
    pub folder: TempDir,
    signal: Arc<Mutex<Signal>>,
    /// How often the sound comes.
    every: Duration,
    keep_free_gb: u32,
    media: Option<Media>,
    ends: Arc<AtomicBool>,
}

/// What `ffmpeg` makes of a file, without a complaint.
pub fn decode(file: &Path, how: &str) -> Vec<u8> {
    let mut ffmpeg = Command::new("ffmpeg");
    let ffmpeg = ffmpeg
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(how.split(' '))
        .arg("-");
    let made = ffmpeg.stdin(Stdio::null()).output().unwrap();
    let errors = String::from_utf8_lossy(&made.stderr);
    assert!(made.status.success() && errors.is_empty(), "{errors}");
    made.stdout
}

struct Hears(Arc<Mutex<Signal>>);

const HEARD: SoundCounts = SoundCounts {
    packets: 6000,
    lost: 32,
    gaps: 2,
    underruns: 1,
};

impl Ears for Hears {
    fn signal(&mut self) -> Signal {
        *self.0.lock().unwrap()
    }

    fn counts(&mut self) -> Option<SoundCounts> {
        Some(HEARD)
    }
}

impl Studio {
    pub fn open() -> Self {
        Self::with_sound(Duration::from_millis(2))
    }

    fn with_sound(every: Duration) -> Self {
        let mut studio = Self::closed(every);
        studio.start();
        studio
    }

    /// Nothing runs yet.
    fn closed(every: Duration) -> Self {
        // The first one takes a while, and the card is not to be late with it.
        unit(0);
        let folder = tempdir().unwrap();
        Self {
            vswitcher: Vswitcher::start(),
            card: Pretend::default(),
            folder,
            signal: Arc::new(Mutex::new(Signal::Ok)),
            every,
            keep_free_gb: 0,
            media: None,
            ends: Arc::default(),
        }
    }

    fn start(&mut self) {
        let setup = Setup {
            vswitcher: self.vswitcher.address.to_string(),
            folder: self.folder.path().join("rec"),
            memory: Some(self.folder.path().join("recorded.json")),
            // Whoever tries it may have a small disk.
            program_hours: 0,
            keep_free_gb: self.keep_free_gb,
            rate: 30.try_into().unwrap(),
            sound: Some(self.folder.path().join("sound.sock")),
        };
        let ears = Hears(Arc::clone(&self.signal));
        let _ = fs::create_dir(&setup.folder);
        let card = Arc::new(self.card.clone());
        let media = Media::start(
            setup,
            card,
            Air::default().air(),
            hum(&self.ends, self.every),
            ears,
        );
        self.media = Some(media.unwrap());
        self.vswitcher
            .wait("the recorder", |state| state.recorder.disk);
    }

    pub fn stop(&mut self) {
        self.media.take().unwrap().stop();
    }

    /// The recordings, without the lists that lie beside those of the program.
    fn files(&self) -> Vec<String> {
        let files = fs::read_dir(self.folder.path().join("rec")).unwrap();
        let mut files: Vec<_> = files
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".mkv"))
            .collect();
        files.sort();
        files
    }

    /// Waits until so many pictures of the source were encoded.
    pub fn pictures(&self, source: &str, count: usize) {
        let end = Instant::now() + LIMIT;
        let source = SourceId::from(source);
        while self.encoded(&source).len() < count {
            assert!(Instant::now() < end, "the pictures do not come");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The times of the source's pictures, and whether each was new.
    pub fn encoded(&self, source: &SourceId) -> Vec<(i64, bool)> {
        let encoded = self.card.play().encoded;
        let of = encoded.into_iter().filter(|(of, ..)| of == source);
        of.map(|(_, at, fresh)| (at, fresh)).collect()
    }

    /// Checks a complete file: its pictures are these, and each sample is the one of its time.
    pub fn check(&self, name: &str, pictures: &[(i64, bool)]) {
        let path = self.folder.path().join("rec").join(name);
        let is = probe(&path);
        let packets = is["packets"].as_array().unwrap();
        let times = |stream: u64| {
            let of = packets.iter().filter(move |p| p["stream_index"] == stream);
            of.map(|p| p["pts_time"].as_str().unwrap().parse::<f64>().unwrap())
        };
        let count = times(0).count();
        assert_eq!(count, pictures.len());
        for stream in [0, 1] {
            for (n, time) in times(stream).enumerate() {
                let meant = n as f64 / 30.0;
                // A file counts in whole ms.
                assert!((time - meant).abs() < 0.002, "{n} of {stream} at {time}");
            }
        }
        let length = 1_000_000_000.0 / 30.0;
        for (n, (at, _)) in pictures.iter().enumerate() {
            let meant = pictures[0].0 + (n as f64 * length) as i64;
            assert!(
                (at - meant).abs() < 1000,
                "the picture {n} is of another slot"
            );
        }

        let begun: Timestamp = is["format"]["tags"]["creation_time"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(begun.as_microsecond(), pictures[0].0 / 1000);
        let local = begun.to_zoned_datetime(TimeZone::system());
        let time = local.strftime("%Y-%m-%d %H-%M-%S").to_string();
        assert!(name.starts_with(&time), "{name}, not {time}");
        let picture = (f64::from(local.subsec_nanosecond()) / length).round();
        let time_code = format!("{}:{picture:02}", local.strftime("%H:%M:%S"));
        assert_eq!(is["format"]["tags"]["TIMECODE"], time_code);
        // The state says how much later than it comes the sound belongs to the picture.
        let delay = self.vswitcher.state().sound.delay_ms;
        let first = place(pictures[0].0).strict_add_signed(-i64::from(delay) * 48);
        let heard = heard(&path);
        assert_eq!(heard.len(), count * 1600);
        for (n, frame) in (0..).zip(heard) {
            let sample = sample(first + n);
            assert_eq!(frame, [sample, -sample], "the sample {n}");
        }
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.ends.store(true, Ordering::Relaxed);
    }
}

fn heard(path: &Path) -> Vec<[i32; 2]> {
    let bytes = decode(path, "-map 0:a -c:a pcm_s32le -f s32le");
    // The 24 bits are the upper ones of the 32.
    let value = |bytes: &[u8; 4]| i32::from_le_bytes(*bytes) >> 8;
    let values: Vec<_> = bytes.as_chunks().0.iter().map(value).collect();
    values.as_chunks().0.to_vec()
}

#[test]
fn the_program_and_a_camera_are_recorded_with_the_sound() {
    let mut studio = Studio::open();
    let state = studio.vswitcher.state();
    assert_eq!((state.sound.signal, studio.files().len()), (Signal::Ok, 0));

    studio.vswitcher.record("program", true);
    let program = studio.vswitcher.file();
    let since = studio.vswitcher.state().recording.since.unwrap();
    let local = since.parse::<Timestamp>().unwrap();
    let local = local.to_zoned_datetime(TimeZone::system());
    assert_eq!(program, local.strftime("%Y-%m-%d %H-%M-%S.mkv").to_string());
    assert!(
        since.ends_with(&local.strftime("%S%:z").to_string()),
        "{since}"
    );
    studio.vswitcher.record("cam2", true);
    let camera = studio.vswitcher.wait("the file of the camera", |state| {
        state.camera_recordings.get(&"cam2".into())?.file.clone()
    });
    assert!(camera.ends_with(" cam2.mkv"), "{camera}");
    assert_eq!(program.len(), "2026-12-20 10-00-00.mkv".len());
    assert_eq!(studio.files().len(), 2);
    let begun = studio.card.play().begun;
    let quality = |n: usize| (begun[n].0.as_str(), begun[n].1.colour, begun[n].1.mbps);
    assert_eq!(quality(0), ("program", Colour::Quarter, 20));
    assert_eq!(quality(1), ("cam2", Colour::Full, 100));

    studio.pictures("cam2", 45);
    studio.vswitcher.record("program", false);
    studio.vswitcher.wait("the end", |state| {
        (!state.recording.active && state.recording.file.is_none()).then_some(())
    });
    assert!(
        studio.vswitcher.state().camera_recordings[&"cam2".into()]
            .file
            .is_some()
    );
    studio.stop();
    for (source, name) in [("program", &program), ("cam2", &camera)] {
        let source = SourceId::from(source);
        let pictures = studio.encoded(&source);
        let came = studio.card.play().came;
        // Every picture that came is in its slot, and only the others have the one before.
        for (at, fresh) in &pictures {
            assert_eq!(*fresh, came.contains(&(source.clone(), *at)), "at {at}");
        }
        studio.check(name, &pictures);
    }
}

/// Puts a file there that was begun so many hours before `now` and took one. There is nothing in it, and it takes no
/// room.
fn put(folder: &Path, now: &ZonedDateTime, hours: i64, end: &str, bytes: u64) -> String {
    let start = now - SignedDuration::from_hours(hours);
    let name = format!("{}{end}", start.strftime("%Y-%m-%d %H-%M-%S"));
    let written = start.timestamp() + SignedDuration::from_hours(1);
    let file = fs::File::create(folder.join(&name)).unwrap();
    file.set_len(bytes).unwrap();
    file.set_modified(written.try_into().unwrap()).unwrap();
    name
}

/// No disk has so much room, so everything goes that may.
#[test]
fn old_recordings_go_while_new_ones_are_written() {
    let mut studio = Studio::closed(Duration::from_millis(2));
    studio.keep_free_gb = u32::MAX;
    let folder = studio.folder.path().join("rec");
    fs::create_dir(&folder).unwrap();
    let now = ZonedDateTime::now();
    // It was written less than an hour ago.
    let fresh = put(&folder, &now, 1, ".mkv", 1000);
    let gone = [" cam5.mkv", ".mkv", " cuts.json", " cuts.xml"];
    let gone = gone.map(|end| put(&folder, &now, 20, end, 1000));
    let own = put(&folder, &now, 20, " shorts.mkv", 1000);
    let there = || {
        let files = fs::read_dir(&folder).unwrap();
        let files = files.map(|file| file.unwrap().file_name().into_string().unwrap());
        files.collect::<Vec<_>>()
    };
    studio.start();
    studio.vswitcher.record("program", true);
    let program = studio.vswitcher.file();
    let end = Instant::now() + LIMIT;
    while gone.iter().any(|name| there().contains(name)) {
        assert!(Instant::now() < end, "they stay");
        thread::sleep(Duration::from_millis(5));
    }
    // One more gets old while the program is recorded.
    let late = put(&folder, &now, 21, ".mkv", 1000);
    while there().contains(&late) {
        assert!(Instant::now() < end, "it stays");
        thread::sleep(Duration::from_millis(5));
    }
    for name in [&fresh, &own, &program] {
        assert!(there().contains(name), "{name} is gone");
    }
    studio.stop();
    studio.check(&program, &studio.encoded(&"program".into()));
}

#[test]
fn nothing_may_go_where_the_box_does_not_ask_for_it() {
    for (keep_free_gb, may_go_gb) in [(0, 0), (1, 18)] {
        let mut studio = Studio::closed(Duration::from_millis(2));
        studio.keep_free_gb = keep_free_gb;
        let folder = studio.folder.path().join("rec");
        fs::create_dir(&folder).unwrap();
        for hours in [60, 30, 3] {
            put(&folder, &ZonedDateTime::now(), hours, ".mkv", 6_000_000_000);
        }
        studio.start();
        let disk = studio.vswitcher.state().recorder.disk.unwrap();
        assert_eq!(disk.may_go_gb, may_go_gb);
        assert_eq!(studio.files().len(), 3);
    }
}

/// The card holds up everybody while it opens an encoder, and the engine leaves out slots.
#[test]
fn a_recording_begins_with_what_comes_after_the_encoder_is_open() {
    let mut studio = Studio::open();
    (studio.card).set(|play| play.opens_in = Duration::from_millis(300));
    studio.vswitcher.record("program", true);
    let name = studio.vswitcher.file();
    studio.pictures("program", 5);
    studio.stop();
    let pictures = studio.encoded(&"program".into());
    let opened = studio.card.play().opened;
    let after = pictures[0].0 - opened;
    assert!((0..2_000_000_000).contains(&after), "{after} ns");
    assert!(pictures[0].1, "it is an old one");
    studio.check(&name, &pictures);
}

#[test]
fn a_recording_begins_also_when_the_clock_was_set_back() {
    let mut studio = Studio::open();
    (studio.card).set(|play| play.is_old_by = Duration::from_secs(3600));
    studio.vswitcher.record("program", true);
    studio.vswitcher.file();
    studio.stop();
}

#[test]
fn sound_that_comes_late_on_a_busy_computer_is_in_the_file() {
    let mut studio = Studio::with_sound(Duration::from_millis(250));
    studio.vswitcher.record("program", true);
    let file = studio.vswitcher.file();
    studio.pictures("program", 45);
    studio.stop();
    studio.check(&file, &studio.encoded(&"program".into()));
}

#[test]
fn a_recording_goes_on_when_vswitcher_starts_again() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    let file = studio.vswitcher.file();
    studio.vswitcher.restart();
    // Nobody asked the new one for anything.
    let (active, same) = studio.vswitcher.wait("the file", |state| {
        Some((state.recording.active, state.recording.file.clone()?))
    });
    assert!(active);
    assert_eq!(same, file);
    let before = studio.encoded(&"program".into()).len();
    studio.pictures("program", before + 10);
    assert_eq!(studio.files(), std::slice::from_ref(&file));
    studio.vswitcher.record("program", false);
    studio.stop();
    studio.check(&file, &studio.encoded(&"program".into()));
}

#[test]
fn a_camera_that_is_recorded_with_the_program_ends_with_it_also_after_vswitcher_started_again() {
    let mut studio = Studio::open();
    let mut settings = studio.vswitcher.settings();
    settings.record_with_program = Some(vec!["cam2".into()]);
    studio.vswitcher.set(settings);
    studio.vswitcher.record("cam3", true);
    studio.vswitcher.record("program", true);
    let files = |state: &State| {
        let cameras = state.camera_recordings.iter();
        let camera =
            cameras.filter_map(|(id, r)| Some((id.clone(), r.with_program, r.file.clone()?)));
        let cameras: Vec<_> = camera.collect();
        (cameras.len() == 2 && state.recording.file.is_some()).then_some(cameras)
    };
    let before = studio.vswitcher.wait("the files", files);
    let ends = |n: usize| (before[n].0.as_str(), before[n].1);
    assert_eq!([ends(0), ends(1)], [("cam2", true), ("cam3", false)]);

    studio.vswitcher.restart();
    // The new one does not even know which cameras are chosen.
    assert_eq!(studio.vswitcher.wait("the files", files), before);
    studio.vswitcher.record("program", false);
    let left = studio.vswitcher.wait("the end", |state| {
        let ids: Vec<_> = state.camera_recordings.keys().cloned().collect();
        state.recording.file.is_none().then_some(ids)
    });
    assert_eq!(left, ["cam3".into()]);
    studio.stop();
    assert_eq!(studio.files().len(), 3);
    studio.check(&before[0].2, &studio.encoded(&"cam2".into()));
}

/// Presses the button while vswitcher has not heard of the recorder yet, and waits for the chosen camera.
fn press_early(studio: &Studio) {
    assert_eq!(studio.vswitcher.state().recorder.disk, None);
    let mut settings = studio.vswitcher.settings();
    settings.record_with_program = Some(vec!["cam2".into()]);
    studio.vswitcher.set(settings);
    studio.vswitcher.record("program", true);
}

fn camera_with_program(studio: &Studio) -> String {
    studio.vswitcher.wait("the camera", |state| {
        let camera = state.camera_recordings.get(&"cam2".into())?;
        assert!(camera.with_program);
        camera.file.clone()
    })
}

/// As after the box was switched on.
#[test]
fn a_chosen_camera_is_recorded_also_when_the_recorder_comes_after_the_press() {
    let mut studio = Studio::open();
    studio.stop();
    studio.vswitcher.restart();
    press_early(&studio);
    studio.start();
    camera_with_program(&studio);
}

#[test]
fn a_chosen_camera_is_recorded_also_right_after_vswitcher_started_again() {
    let mut studio = Studio::open();
    studio.vswitcher.restart();
    press_early(&studio);
    camera_with_program(&studio);
}

#[test]
fn vswitcher_knows_how_loud_the_program_is_as_long_as_sound_comes() {
    let studio = Studio::open();
    let level = |wanted: bool| {
        studio.vswitcher.wait("the level", |_| {
            let level = studio.vswitcher.level();
            (level.is_some() == wanted).then_some(level)
        })
    };
    let [left, right] = level(true).unwrap().channels;
    // Both sides are the same but for the sign.
    assert_eq!(left, right);
    assert!((-60.0..0.0).contains(&left.peak_db), "{left:?}");
    studio.ends.store(true, Ordering::Relaxed);
    level(false);
}

#[test]
fn after_a_start_of_the_whole_strih_it_goes_on_in_new_files() {
    let mut studio = Studio::open();
    let mut settings = studio.vswitcher.settings();
    settings.record_with_program = Some(vec!["cam2".into()]);
    studio.vswitcher.set(settings);
    studio.vswitcher.record("program", true);
    let files = |state: &State| {
        let camera = state.camera_recordings.get(&"cam2".into())?;
        assert!(camera.with_program);
        Some([state.recording.file.clone()?, camera.file.clone()?])
    };
    let before = studio.vswitcher.wait("the files", files);
    studio.stop();
    studio.vswitcher.restart();
    assert!(!studio.vswitcher.state().recording.active);

    studio.start();
    let after = studio.vswitcher.wait("the files", files);
    assert!(before.iter().all(|file| !after.contains(file)));
    // It ends as it would have ended before.
    studio.vswitcher.record("program", false);
    studio.vswitcher.wait("the end", |state| {
        // The recorder says itself that it has no file any more, so it knows.
        let is_over = state.recording.file.is_none() && state.camera_recordings.is_empty();
        is_over.then_some(())
    });
    studio.stop();
    assert_eq!(studio.files().len(), 4);

    studio.vswitcher.restart();
    studio.start();
    let state = studio.vswitcher.state();
    assert!(!state.recording.active && state.camera_recordings.is_empty());
}

#[test]
fn what_somebody_stopped_meanwhile_does_not_go_on() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    studio.vswitcher.file();
    studio.stop();
    studio.vswitcher.record("program", false);
    studio.vswitcher.wait("the end of the recorder", |state| {
        match state.recorder.disk {
            None => Some(()),
            Some(_) => None,
        }
    });
    studio.start();
    std::thread::sleep(Duration::from_secs(2));
    assert!(!studio.vswitcher.state().recording.active);
    assert_eq!(studio.files().len(), 1);
}

#[test]
fn what_was_stopped_while_the_recorder_was_away_does_not_begin_at_the_next_start() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    studio.vswitcher.file();
    studio.stop();
    studio.vswitcher.record("program", false);
    studio.start();
    let end = Instant::now() + Duration::from_secs(20);
    let path = studio.folder.path().join("recorded.json");
    while !fs::read_to_string(&path)
        .unwrap()
        .contains(r#""wanted":[]"#)
    {
        assert!(
            Instant::now() < end,
            "it still says that the program is recorded"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_recorder_that_starts_again_begins_a_new_file() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    let first = studio.vswitcher.file();
    studio.stop();
    let count = studio.encoded(&"program".into()).len();
    studio
        .vswitcher
        .alert("Program sa nenahráva, nahrávač nebeží");
    studio.start();
    let second = studio.vswitcher.file();
    assert_ne!(first, second);
    studio.pictures("program", count + 5);
    studio.stop();
    let pictures = studio.encoded(&"program".into());
    let (before, after) = pictures.split_at(count);
    studio.check(&first, before);
    studio.check(&second, after);
}

#[test]
fn without_a_picture_the_last_one_stays_and_the_operator_knows() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    let file = studio.vswitcher.file();
    studio.card.set(|play| play.is_dark = true);
    studio
        .vswitcher
        .alert("Program sa nenahráva, neprichádza obraz");
    assert_eq!(studio.vswitcher.file(), file, "it goes on");
    studio.card.set(|play| play.is_dark = false);
    studio.vswitcher.wait("the end of the alert", |state| {
        state.alerts.is_empty().then_some(())
    });
    let stayed = || {
        let pictures = studio.encoded(&"program".into());
        pictures.iter().filter(|(_, fresh)| !fresh).count()
    };
    studio.vswitcher.wait("their count", |state| {
        (state.recording.repeated == stayed() as u64).then_some(())
    });
    let stayed = stayed();
    assert!(stayed >= 30, "only {stayed} pictures were there for longer");
    studio.stop();
    let pictures = studio.encoded(&"program".into());
    assert_eq!(studio.files().len(), 1);
    studio.check(&file, &pictures);
}

#[test]
fn a_source_that_shows_nothing_yet_has_no_file() {
    let mut studio = Studio::open();
    studio.card.set(|play| play.is_dark = true);
    studio.vswitcher.record("cam3", true);
    studio
        .vswitcher
        .alert("Cam 3 sa nenahráva, neprichádza obraz");
    assert_eq!(studio.files().len(), 0);
    studio.vswitcher.record("cam3", false);
    studio.vswitcher.wait("the end of the alert", |state| {
        state.alerts.is_empty().then_some(())
    });
    studio.stop();
    assert_eq!(studio.files().len(), 0);
}

#[test]
fn what_fails_is_tried_again_and_again() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    let first = studio.vswitcher.file();
    let count = studio.encoded(&"program".into()).len();
    studio
        .card
        .set(|play| play.fails = Some("the card is full"));
    studio
        .vswitcher
        .alert("Program sa nenahráva, grafická karta ho nekóduje");
    studio.card.set(|play| play.fails = None);
    let second = studio.vswitcher.wait("another file", |state| {
        state.recording.file.clone().filter(|file| *file != first)
    });
    studio.vswitcher.wait("the end of the alert", |state| {
        state.alerts.is_empty().then_some(())
    });
    studio.stop();
    assert_eq!(studio.files(), [first.clone(), second.clone()]);
    // What was encoded before is not lost.
    let pictures = studio.encoded(&"program".into());
    let next = pictures
        .windows(2)
        .position(|two| two[1].0 - two[0].0 > 1_000_000_000);
    let next = next.expect("a pause") + 1;
    assert!(next >= count);
    studio.check(&first, &pictures[..next]);
    studio.check(&second, &pictures[next..]);
}

#[test]
fn a_disk_that_is_too_slow_is_not_told_as_a_trouble_of_the_card() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    studio.vswitcher.file();
    studio.card.set(|play| play.is_behind = true);
    studio
        .vswitcher
        .alert("Program sa nenahráva, na disk sa nedá zapisovať");
    studio.stop();
}

#[test]
fn a_card_that_hangs_is_told_and_a_new_file_begins() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    let first = studio.vswitcher.file();
    studio.pictures("program", 20);
    studio.card.set(|play| play.hangs = Some("the card hung"));
    studio.vswitcher.wait("the trouble", |state| {
        let recording = &state.recording;
        (recording.active && recording.file.is_none()).then_some(())
    });
    let count = studio.encoded(&"program".into()).len();
    let second = studio.vswitcher.wait("another file", |state| {
        state.recording.file.clone().filter(|file| *file != first)
    });
    studio.pictures("program", count + 5);
    studio.stop();
    let pictures = studio.encoded(&"program".into());
    studio.check(&first, &pictures[..count]);
    studio.check(&second, &pictures[count..]);
}

#[test]
fn what_has_no_file_is_still_wanted_when_vswitcher_starts_again() {
    let mut studio = Studio::open();
    studio.card.set(|play| {
        play.is_dark = true;
        play.fails = Some("the card is full");
    });
    let minutes = |state: &State| Some(state.recorder.disk?.minutes_left);
    let before = studio.vswitcher.wait("the recorder", minutes);
    assert_eq!(studio.vswitcher.sound().counts, Some(HEARD));
    studio.vswitcher.record("program", true);
    studio.vswitcher.record("cam2", true);
    // For both of them there is much less time, and that says that the recorder knows what is wanted.
    studio.vswitcher.wait("the recorder's answer", |state| {
        minutes(state).filter(|minutes| *minutes < before / 2)
    });
    let is_wanted = |state: &State| {
        let cameras = state.camera_recordings.keys().map(SourceId::as_str);
        state.recording.active && cameras.eq(["cam2"])
    };
    // Now nothing is said of them yet, then no picture comes, and at last the encoder fails.
    for text in [
        None,
        Some("neprichádza obraz"),
        Some("grafická karta ho nekóduje"),
    ] {
        if let Some(why) = text {
            studio
                .vswitcher
                .alert(&format!("Program sa nenahráva, {why}"));
            studio
                .vswitcher
                .alert(&format!("Cam 2 sa nenahráva, {why}"));
        }
        studio.vswitcher.restart();
        studio
            .vswitcher
            .wait("the recorder", |state| state.recorder.disk);
        let state = studio.vswitcher.state();
        assert!(is_wanted(&state), "after {text:?}: {state:#?}");
        let is_dark = text.is_none();
        studio.card.set(|play| play.is_dark = is_dark);
    }
    studio.card.set(|play| play.fails = None);
    studio.vswitcher.file();
    studio.stop();
}

#[test]
fn the_time_that_is_left_counts_what_is_wanted() {
    let studio = Studio::open();
    studio
        .card
        .set(|play| play.fails = Some("the card is full"));
    studio.vswitcher.record("cam2", true);
    studio
        .vswitcher
        .alert("Cam 2 sa nenahráva, grafická karta ho nekóduje");
    // Meanwhile it is tried again and rests again.
    for _ in 0..30 {
        let disk = studio.vswitcher.state().recorder.disk.unwrap();
        // The last 2 GB are for the box.
        let meant = (disk.free_gb - 2) * 8000 / (100 + 3) / 60;
        let off = disk.minutes_left.abs_diff(meant);
        assert!(off <= 1 + meant / 50, "{disk:?}, not {meant} minutes");
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_folder_that_is_away_is_told() {
    let mut studio = Studio::open();
    let (here, away) = (
        studio.folder.path().join("rec"),
        studio.folder.path().join("away"),
    );
    fs::rename(&here, &away).unwrap();
    studio.vswitcher.record("program", true);
    studio
        .vswitcher
        .alert("Program sa nenahráva, na disk sa nedá zapisovať");
    let disk = studio.vswitcher.state().recorder.disk.unwrap();
    assert_eq!((disk.free_gb, disk.minutes_left), (0, 0));
    fs::rename(&away, &here).unwrap();
    studio.vswitcher.file();
    studio.stop();
    assert_eq!(studio.files().len(), 1);
}

#[test]
fn a_sound_that_is_lost_is_told() {
    let studio = Studio::open();
    *studio.signal.lock().unwrap() = Signal::Lost;
    studio.vswitcher.alert("Neprichádza zvuk programu");
}

/// What was silent goes on in silence on the tape, and a page is to be told why it hears nothing.
#[test]
fn the_pages_get_the_sound_only_while_it_comes() {
    let studio = Studio::open();
    let mut page = UnixStream::connect(studio.folder.path().join("sound.sock")).unwrap();
    // Whether anything comes within so many milliseconds.
    let mut comes = |within| {
        page.set_read_timeout(Some(Duration::from_millis(within)))
            .unwrap();
        page.read(&mut [0; 65_536]).is_ok_and(|bytes| bytes > 0)
    };
    for _ in 0..2 {
        assert!(comes(20_000), "there is no sound");
        *studio.signal.lock().unwrap() = Signal::Lost;
        let end = Instant::now() + LIMIT;
        while comes(300) {
            assert!(Instant::now() < end, "it goes on");
        }
        *studio.signal.lock().unwrap() = Signal::Ok;
    }
}
