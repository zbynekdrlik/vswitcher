use std::fs;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use rig_core::slots::{Grid, Slot, Ticks};
use serde_json::Value;
use vs_api::{CgArgs, Command, ProgramArgs, SourceId, Switch, TransitionKind};

use crate::files::decode;
use crate::recordings::Studio;
use crate::vswitcher::LIMIT;

fn grid() -> Grid {
    Grid::new(30.try_into().unwrap())
}

/// The slot of a picture.
fn slot(ns: i64) -> Slot {
    grid().slot_of_stamp(ns as u64 / 100)
}

impl Studio {
    /// Does something. Gives the slots in one of which that was.
    fn does(&self, command: Command) -> RangeInclusive<Slot> {
        let now = || grid().slot_at(Ticks::now());
        let from = now();
        self.vswitcher.command(command);
        from..=now()
    }

    fn shows(&self, source: &str, kind: TransitionKind) -> RangeInclusive<Slot> {
        self.does(Command::Program(ProgramArgs {
            source: source.into(),
            kind,
            duration_ms: Some(300),
        }))
    }

    fn path(&self, file: &str) -> PathBuf {
        self.folder.path().join("rec").join(file)
    }

    /// Lets the recording of the program take some more pictures, so that not everything is in the same one.
    fn waits(&self) {
        let count = self.encoded(&SourceId::from("program")).len();
        self.pictures("program", count + 10);
    }

    /// Waits until the list beside the file is so.
    fn list(&self, file: &str, is_so: impl Fn(&Value) -> bool) -> Value {
        let path = self.path(&file.replace(".mkv", " cuts.json"));
        let end = Instant::now() + LIMIT;
        loop {
            let list = fs::read(&path).ok();
            let list = list.map(|text| serde_json::from_slice(&text).unwrap());
            match list {
                Some(list) if is_so(&list) => return list,
                list => assert!(Instant::now() < end, "it does not come: {list:#?}"),
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// The pictures in a part of a file, as `ffmpeg` finds them: a sum of each.
    fn seen(&self, file: &str, part: &str) -> Vec<String> {
        let how = format!("{part} -map 0:v -fps_mode passthrough -f framemd5");
        let sums = String::from_utf8(decode(&self.path(file), how.trim())).unwrap();
        let sums = sums.lines().filter(|line| !line.starts_with('#'));
        let sum = |line: &str| line.rsplit(' ').next().unwrap().to_owned();
        sums.map(sum).collect()
    }
}

fn scenes(list: &Value) -> Vec<&str> {
    let on_air = list["onAir"].as_array().unwrap().iter();
    on_air.map(|it| it["scene"].as_str().unwrap()).collect()
}

fn number(value: &Value) -> usize {
    value.as_u64().unwrap() as usize
}

/// Waits until nothing is recorded any more, and ends the recorder.
fn finish(studio: &mut Studio) {
    studio.vswitcher.record("program", false);
    studio.vswitcher.wait("the end", |state| {
        state.recording.file.is_none().then_some(())
    });
    studio.stop();
}

#[test]
fn what_the_list_says_was_done_in_that_picture() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    let program = studio.vswitcher.file();
    let first = studio.list(&program, |_| true);
    assert_eq!(scenes(&first), ["cam1"]);
    let cg = |on| {
        studio.does(Command::Cg(CgArgs {
            layer: "presenter".into(),
            on: Switch::Set(on),
            fade_ms: Some(0),
        }))
    };
    let cut = studio.shows("cam3", TransitionKind::Cut);
    let on = cg(true);
    studio.waits();
    let off = cg(false);
    let fade = studio.shows("cam5", TransitionKind::Fade);
    // It says so while the recording goes on.
    studio.list(&program, |list| scenes(list) == ["cam1", "cam3", "cam5"]);
    studio.waits();
    finish(&mut studio);

    let pictures = studio.encoded(&SourceId::from("program"));
    let list = studio.list(&program, |_| true);
    assert_eq!(number(&list["program"]["pictures"]), pictures.len());
    let on_air = list["onAir"].as_array().unwrap();
    assert_eq!(scenes(&list), ["cam1", "cam3", "cam5"]);
    assert_eq!(
        (&on_air[2]["by"], &on_air[2]["fadeSeconds"]),
        (&"fade".into(), &0.3.into())
    );
    assert_eq!(number(&on_air[2]["toPicture"]), pictures.len());
    let layer = &list["cg"][0];
    for (from, done) in [
        (&on_air[1]["fromPicture"], cut),
        (&on_air[2]["fromPicture"], fade),
        (&layer["fromPicture"], on),
        (&layer["toPicture"], off),
    ] {
        let from = slot(pictures[number(from)].0);
        assert!(done.contains(&from), "{from:?} is not in {done:?}");
    }
    let xml = fs::read_to_string(studio.path(&program.replace(".mkv", " cuts.xml"))).unwrap();
    assert_eq!(xml.matches("<clipitem ").count(), 3 + 2);
}

/// As whoever cuts the file with `ffmpeg` by the list.
#[test]
fn a_time_in_the_list_finds_the_picture_in_the_file_of_the_program_and_of_a_camera() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    let program = studio.vswitcher.file();
    studio.waits();
    studio.vswitcher.record("cam5", true);
    let camera = studio.vswitcher.wait("the file of the camera", |state| {
        state.camera_recordings.get(&"cam5".into())?.file.clone()
    });
    studio.waits();
    studio.shows("cam3", TransitionKind::Cut);
    studio.waits();
    studio.shows("cam4", TransitionKind::Cut);
    studio.waits();
    finish(&mut studio);

    let list = studio.list(&program, |_| true);
    let recorded = &list["cameras"][0];
    assert_eq!(recorded["file"], camera);
    let starts_at = number(&recorded["startsAtPicture"]);
    let begins = |source| slot(studio.encoded(&SourceId::from(source))[0].0).0;
    assert_eq!(begins("cam5"), begins("program") + starts_at as u64);
    let piece = &list["onAir"][1];
    assert_eq!(piece["scene"], "cam3");
    let [first, last] = ["fromPicture", "toPicture"].map(|it| number(&piece[it]));
    // The list says the times for the file of the program, and how they are made for that of a camera.
    let time = |picture: usize| (picture * 1000 / 30) as f64 / 1000.0;
    let times = ["from", "to"].map(|it| piece[it].as_f64().unwrap());
    assert_eq!(times, [first, last].map(time));
    for (file, off) in [(&program, 0), (&camera, starts_at)] {
        let (first, last) = (first - off, last - off);
        let part = format!("-ss {:.3} -to {:.3}", time(first), time(last));
        let whole = studio.seen(file, "");
        assert_eq!(studio.seen(file, &part), whole[first..last], "{part}");
    }
}

#[test]
fn what_was_on_air_while_vswitcher_was_away_is_not_exact() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    let file = studio.vswitcher.file();
    studio.list(&file, |list| list["onAir"][0].get("exact").is_none());
    studio.vswitcher.end();
    studio.list(&file, |list| list["onAir"][0]["exact"] == false);
    studio.vswitcher.restart();
    assert_eq!(studio.vswitcher.file(), file);
    // What is done in the slot in which it comes back can have been done before that.
    studio.waits();
    studio.shows("cam3", TransitionKind::Cut);
    let list = studio.list(&file, |list| scenes(list) == ["cam1", "cam3"]);
    assert_eq!(list["onAir"][0]["exact"], false);
    assert_eq!(list["onAir"][1].get("exact"), None);
    studio.stop();
}

#[test]
fn a_recording_that_goes_on_in_a_new_file_goes_on_in_a_new_list() {
    let mut studio = Studio::open();
    studio.vswitcher.record("program", true);
    let first = studio.vswitcher.file();
    studio.waits();
    studio.shows("cam3", TransitionKind::Cut);
    studio.waits();
    studio
        .card
        .set(|play| play.fails = Some("the card is full"));
    studio
        .vswitcher
        .alert("Program sa nenahráva, grafická karta ho nekóduje");
    studio.shows("cam4", TransitionKind::Cut);
    studio.card.set(|play| play.fails = None);
    let second = studio.vswitcher.wait("another file", |state| {
        state.recording.file.clone().filter(|file| *file != first)
    });
    studio.waits();
    studio.shows("cam5", TransitionKind::Cut);
    studio.list(&second, |list| scenes(list) == ["cam4", "cam5"]);
    studio.stop();
    let list = studio.list(&first, |_| true);
    assert_eq!(scenes(&list), ["cam1", "cam3"]);
}
