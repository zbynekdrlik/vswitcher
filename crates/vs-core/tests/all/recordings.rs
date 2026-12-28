//! What is to be recorded, and what the recorder says about it. 30 frames are a second.

use serde_json::{Value, json};
use vs_api::*;
use vs_core::*;

use crate::switcher::{send, switcher, try_send};

const SINCE: &str = "2026-12-22T10:00:05+01:00";

fn file(source: &str) -> Value {
    json!({"source": source, "since": SINCE, "file": format!("{source}.mkv")})
}

fn report(sources: &[&str]) -> Value {
    let files: Vec<Value> = sources.iter().map(|source| file(source)).collect();
    json!({
        "wanted": sources, "recordings": files, "disk": {"freeGb": 500, "minutesLeft": 600}, "sound": "ok",
    })
}

fn record(m: &mut Switcher, frame: u64, source: &str, active: bool) {
    match source {
        "program" => send(m, frame, "recording", json!({"active": active})),
        _ => {
            let args = json!({"source": source, "active": active});
            send(m, frame, "camera-recording", args)
        }
    };
}

fn alerts(m: &Switcher) -> Vec<(AlertCode, Option<String>, String)> {
    let alerts = m.state().alerts.into_iter();
    alerts
        .map(|a| (a.code, a.source.map(|s| s.0), a.text))
        .collect()
}

fn not_recording(source: Option<&str>, text: &str) -> (AlertCode, Option<String>, String) {
    let source = source.map(Into::into);
    (AlertCode::NotRecording, source, text.into())
}

#[test]
fn a_recording_has_a_file_as_long_as_it_is_written() {
    let mut m = switcher();
    send(&mut m, 1, "recorder", report(&[]));
    assert_eq!(m.state().recording, Recording::default());

    record(&mut m, 2, "program", true);
    let asked = Recording {
        active: true,
        ..Recording::default()
    };
    assert_eq!(m.state().recording, asked);
    record(&mut m, 2, "cam2", true);
    let cameras = m.state().camera_recordings;
    assert_eq!(cameras, [("cam2".into(), asked.clone())].into());

    send(&mut m, 3, "recorder", report(&["program", "cam2"]));
    let written = |file: &str| Recording {
        active: true,
        since: Some(SINCE.into()),
        file: Some(file.into()),
        ..Recording::default()
    };
    let state = m.state();
    assert_eq!(state.recording, written("program.mkv"));
    assert_eq!(state.camera_recordings[&"cam2".into()], written("cam2.mkv"));

    record(&mut m, 4, "cam2", false);
    record(&mut m, 4, "program", false);
    let state = m.state();
    assert_eq!(state.camera_recordings, Default::default());
    // It is still being closed.
    let closing = Recording {
        active: false,
        ..written("program.mkv")
    };
    assert_eq!(state.recording, closing);
    send(&mut m, 5, "recorder", report(&[]));
    assert_eq!(m.state().recording, Recording::default());
    assert_eq!(alerts(&m), []);
}

#[test]
fn the_state_says_how_many_pictures_of_a_file_did_not_come() {
    let mut m = switcher();
    record(&mut m, 1, "program", true);
    let mut told = |repeated: u64| {
        let mut report = report(&["program"]);
        report["recordings"][0]["repeated"] = json!(repeated);
        send(&mut m, 2, "recorder", report);
        assert_eq!(m.state().recording.repeated, repeated);
        serde_json::to_value(m.state()).unwrap()["recording"]["repeated"].clone()
    };
    assert_eq!([told(0), told(3)], [Value::Null, json!(3)]);
}

#[test]
fn only_a_camera_is_recorded_alone() {
    let mut m = switcher();
    for (source, wanted) in [
        ("bible", "'bible' is not a camera"),
        ("cam9", "no source 'cam9'"),
        ("program", "no source 'program'"),
    ] {
        let args = json!({"source": source, "active": true});
        let refused = try_send(&mut m, 1, "camera-recording", args).unwrap_err();
        assert_eq!(refused.to_string(), wanted);
    }
    assert_eq!(m.state().camera_recordings, Default::default());
}

/// Those that are recorded, `+` when they end with the program.
fn recorded(m: &Switcher) -> String {
    let state = m.state();
    let cameras = state.camera_recordings.iter();
    let camera = cameras.map(|(id, r)| format!("{id}{}", if r.with_program { "+" } else { "" }));
    let program = state.recording.active.then(|| "program".to_string());
    program
        .into_iter()
        .chain(camera)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The recorder has reported already, as it does within a second.
fn with_program(cameras: &[&str]) -> (Switcher, Result<(), String>) {
    let (mut m, set) = chosen(cameras);
    send(&mut m, 0, "recorder", report(&[]));
    (m, set)
}

fn chosen(cameras: &[&str]) -> (Switcher, Result<(), String>) {
    let mut m = switcher();
    let mut settings = m.settings();
    settings.record_with_program = Some(cameras.iter().map(|id| (*id).into()).collect());
    let set = m.set_settings(settings);
    (m, set.map(drop).map_err(|e| e.to_string()))
}

#[test]
fn chosen_cameras_are_recorded_together_with_the_program() {
    let (mut m, set) = with_program(&["cam2", "cam3", "cam1"]);
    set.unwrap();
    assert_eq!(recorded(&m), "", "only with the program");
    // One of them is recorded by hand already.
    record(&mut m, 1, "cam3", true);
    record(&mut m, 2, "program", true);
    assert_eq!(recorded(&m), "program cam1+ cam2+ cam3");
    // Asked for again, it changes nothing: neither what was stopped by hand nor how it ends.
    record(&mut m, 3, "cam1", false);
    record(&mut m, 3, "cam2", true);
    record(&mut m, 3, "program", true);
    assert_eq!(recorded(&m), "program cam2+ cam3");
    // Begun by hand, it does not end with the program any more.
    record(&mut m, 4, "cam1", true);
    assert_eq!(recorded(&m), "program cam1 cam2+ cam3");
    record(&mut m, 5, "program", false);
    assert_eq!(recorded(&m), "cam1 cam3");
    record(&mut m, 6, "cam1", false);
    record(&mut m, 6, "cam3", false);
    record(&mut m, 7, "program", true);
    assert_eq!(recorded(&m), "program cam1+ cam2+ cam3+");
}

#[test]
fn another_choice_of_cameras_holds_from_the_next_recording() {
    let (mut m, _) = with_program(&["cam2"]);
    record(&mut m, 1, "program", true);
    let mut settings = m.settings();
    settings.record_with_program = Some(vec!["cam1".into()]);
    m.set_settings(settings.clone()).unwrap();
    assert_eq!(recorded(&m), "program cam2+");
    record(&mut m, 2, "program", false);
    record(&mut m, 3, "program", true);
    assert_eq!(recorded(&m), "program cam1+");
    settings.record_with_program = None;
    m.set_settings(settings).unwrap();
    assert_eq!(m.settings().record_with_program, Some(vec!["cam1".into()]));
}

#[test]
fn only_cameras_are_recorded_with_the_program_and_each_once() {
    for (cameras, wrong) in [
        (&["cam2", "bible"][..], "'bible' is not a camera"),
        (&["cam9"], "no source 'cam9'"),
        (
            &["cam2", "cam1", "cam2"],
            "'cam2' is recorded twice with the program",
        ),
    ] {
        let (m, set) = with_program(cameras);
        assert_eq!(set, Err(wrong.into()));
        assert_eq!(m.settings().record_with_program, Some(Vec::new()));
    }
}

/// The engine may start again while everything is recorded.
#[test]
fn what_ends_with_the_program_ends_with_it_after_a_restart_too() {
    let mut first = report(&["program", "cam2", "cam3"]);
    first["withProgram"] = json!(["cam2", "cam9"]);
    let mut m = switcher();
    send(&mut m, 5, "recorder", first.clone());
    assert_eq!(recorded(&m), "program cam2+ cam3");
    record(&mut m, 6, "program", false);
    assert_eq!(recorded(&m), "cam3");

    // It was stopped before the recorder had said what it does.
    let mut m = switcher();
    record(&mut m, 1, "program", false);
    send(&mut m, 5, "recorder", first.clone());
    assert_eq!(recorded(&m), "cam3");
    // Later reports only repeat what they were told.
    send(&mut m, 6, "recorder", first);
    assert_eq!(recorded(&m), "cam3");
}

/// Until the first report nobody knows whether the program is recorded already.
#[test]
fn the_cameras_wait_for_the_first_report() {
    let begin = |first: Value| {
        let (mut m, set) = chosen(&["cam2", "cam3"]);
        set.unwrap();
        record(&mut m, 1, "program", true);
        assert_eq!(recorded(&m), "program");
        send(&mut m, 5, "recorder", first);
        recorded(&m)
    };
    assert_eq!(begin(report(&[])), "program cam2+ cam3+");
    // It was recorded, cam2 with it, and somebody had stopped cam3 by hand.
    let mut first = report(&["program", "cam2"]);
    first["withProgram"] = json!(["cam2"]);
    assert_eq!(begin(first), "program cam2+");
    // Or somebody had begun it by hand.
    let mut first = report(&["program", "cam2", "cam3"]);
    first["withProgram"] = json!(["cam2"]);
    assert_eq!(begin(first), "program cam2+ cam3");

    let (mut m, _) = chosen(&["cam2", "cam3", "cam1"]);
    record(&mut m, 1, "program", true);
    record(&mut m, 2, "cam3", true);
    record(&mut m, 2, "cam1", false);
    send(&mut m, 5, "recorder", report(&[]));
    assert_eq!(recorded(&m), "program cam2+ cam3", "as it was asked for");

    let (mut m, _) = chosen(&["cam2"]);
    record(&mut m, 1, "program", true);
    record(&mut m, 2, "program", false);
    send(&mut m, 5, "recorder", report(&[]));
    assert_eq!(recorded(&m), "");
}

/// The recorder needs a moment for a file. After three seconds it is not a moment any more.
#[test]
fn a_recording_that_nobody_makes_is_told() {
    let mut m = switcher();
    record(&mut m, 100, "program", true);
    record(&mut m, 110, "cam2", true);
    assert_eq!(m.step(189), None);
    assert_eq!(alerts(&m), []);
    assert!(m.step(190).is_some());
    let program = not_recording(None, "Program sa nenahráva, nahrávač nebeží");
    assert_eq!(alerts(&m), std::slice::from_ref(&program));
    // It is asked for again, which is no news.
    record(&mut m, 195, "program", true);
    assert!(m.step(200).is_some());
    let camera = not_recording(Some("cam2"), "Cam 2 sa nenahráva, nahrávač nebeží");
    assert_eq!(alerts(&m), [camera, program]);

    send(&mut m, 201, "recorder", report(&["program", "cam2"]));
    assert_eq!(alerts(&m), []);
    send(&mut m, 231, "recorder", report(&["cam2"]));
    assert_eq!(alerts(&m), [], "it may be about to begin a new file");
    for frame in [261, 290] {
        send(&mut m, frame, "recorder", report(&["cam2"]));
        assert_eq!(alerts(&m), [], "{frame}");
    }
    assert!(m.step(291).is_some());
    assert_eq!(alerts(&m), [not_recording(None, "Program sa nenahráva")]);
}

#[test]
fn the_reason_of_the_recorder_is_told_at_once() {
    let mut m = switcher();
    record(&mut m, 1, "cam2", true);
    for (reason, text) in [
        ("disk_full", "Cam 2 sa nenahráva, na disku je málo miesta"),
        (
            "cannot_write",
            "Cam 2 sa nenahráva, na disk sa nedá zapisovať",
        ),
        (
            "cannot_encode",
            "Cam 2 sa nenahráva, grafická karta ho nekóduje",
        ),
        ("no_picture", "Cam 2 sa nenahráva, neprichádza obraz"),
        ("tea_break", "Cam 2 sa nenahráva"),
    ] {
        let mut report = report(&[]);
        report["troubles"] = json!([
            {"source": "cam3", "reason": "no_picture"}, {"source": "cam2", "reason": reason}
        ]);
        send(&mut m, 2, "recorder", report);
        assert_eq!(alerts(&m), [not_recording(Some("cam2"), text)]);
        // For programs. One that vswitcher does not know is left out.
        let told = serde_json::to_value(&m.state().alerts[0]).unwrap();
        let is_known = reason != "tea_break";
        assert_eq!(told.get("reason"), is_known.then(|| json!(reason)).as_ref());
    }
    // The program takes all there is, a camera leaves the rest to it.
    record(&mut m, 3, "cam2", false);
    record(&mut m, 3, "program", true);
    let mut report = report(&[]);
    report["troubles"] = json!([{"source": "program", "reason": "disk_full"}]);
    send(&mut m, 4, "recorder", report);
    let text = "Program sa nenahráva, disk je plný";
    assert_eq!(alerts(&m), [not_recording(None, text)]);
}

/// The operator would believe that it is whole.
#[test]
fn a_file_without_its_end_is_told() {
    let mut m = switcher();
    let mut told = report(&[]);
    told["cut"] = json!([
        {"source": "program", "reason": "cannot_write"}, {"source": "cam2", "reason": "cannot_encode"}
    ]);
    send(&mut m, 2, "recorder", told);
    let cut = |source: Option<&str>, text: &str| {
        let source = source.map(str::to_owned);
        (AlertCode::RecordingCut, source, text.to_owned())
    };
    let program = cut(
        None,
        "Program: koniec nahrávky chýba, na disk sa nedá zapisovať",
    );
    let camera = cut(
        Some("cam2"),
        "Cam 2: koniec nahrávky chýba, grafická karta ho nekóduje",
    );
    assert_eq!(alerts(&m), [program, camera]);
    let reasons = m.state().alerts.into_iter().map(|alert| alert.reason);
    let reasons: Vec<_> = reasons.collect();
    use TroubleReason::{CannotEncode, CannotWrite};
    assert_eq!(reasons, [Some(CannotWrite), Some(CannotEncode)]);
    send(&mut m, 3, "recorder", report(&[]));
    assert_eq!(alerts(&m), []);
}

#[test]
fn a_silent_recorder_is_gone_after_three_seconds() {
    let mut m = switcher();
    assert_eq!(
        (m.state().recorder.disk, m.state().sound.signal),
        (None, Signal::Off)
    );
    send(&mut m, 10, "recorder", report(&[]));
    let disk = Disk {
        free_gb: 500,
        may_go_gb: 0,
        minutes_left: 600,
    };
    let told = |m: &Switcher| (m.state().recorder.disk, m.state().sound.signal);
    assert_eq!(told(&m), (Some(disk), Signal::Ok));
    assert_eq!(m.step(99), None);
    assert_eq!(told(&m), (Some(disk), Signal::Ok));
    assert!(m.step(100).is_some());
    assert_eq!(told(&m), (None, Signal::Off));
    assert_eq!(m.step(101), None);
}

#[test]
fn the_counts_of_the_sound_are_there_while_somebody_counts() {
    let mut m = switcher();
    assert_eq!(m.heard().counts, None);
    let mut heard = report(&[]);
    heard["soundCounts"] = json!({"packets": 900, "lost": 48, "gaps": 2, "underruns": 1});
    send(&mut m, 10, "recorder", heard);
    let counts = SoundCounts {
        packets: 900,
        lost: 48,
        gaps: 2,
        underruns: 1,
    };
    assert_eq!(m.heard().counts, Some(counts));
    assert_eq!(m.heard().sound, m.state().sound);
    // The recorder is gone, and its last numbers with it.
    m.step(100);
    assert_eq!(m.heard().counts, None);
    // This one takes no sound.
    send(&mut m, 101, "recorder", report(&[]));
    assert_eq!(m.heard().counts, None);
}

/// The recorder goes on while vswitcher starts again.
#[test]
fn what_is_being_recorded_at_the_start_goes_on() {
    let mut m = switcher();
    send(&mut m, 1, "recorder", report(&["program", "cam2", "cam9"]));
    let state = m.state();
    assert!(state.recording.active);
    let cameras: Vec<_> = state.camera_recordings.into_keys().collect();
    assert_eq!(cameras, ["cam2".into()], "cam9 is gone");
    // Only the first report is taken over. Later the recorder may be a moment behind.
    record(&mut m, 2, "program", false);
    send(&mut m, 3, "recorder", report(&["program", "cam2"]));
    assert!(!m.state().recording.active);
}

/// The encoder may be failing just then, or a picture may not have come yet.
#[test]
fn what_has_no_file_at_the_start_is_wanted_too() {
    let mut m = switcher();
    let mut first = report(&[]);
    first["wanted"] = json!(["program", "cam2", "cam9"]);
    send(&mut m, 5, "recorder", first);
    let state = m.state();
    assert!(state.recording.active);
    let cameras = state.camera_recordings.iter();
    let cameras: Vec<_> = cameras.map(|(id, r)| (id.as_str(), r.active)).collect();
    assert_eq!(cameras, [("cam2", true)]);
}

#[test]
fn what_was_stopped_before_the_first_report_stays_stopped() {
    let mut m = switcher();
    record(&mut m, 1, "program", false);
    record(&mut m, 1, "cam3", true);
    send(&mut m, 2, "recorder", report(&["program", "cam2"]));
    let state = m.state();
    assert!(!state.recording.active);
    let cameras: Vec<_> = state.camera_recordings.into_keys().collect();
    assert_eq!(cameras, ["cam2".into(), "cam3".into()]);
}

/// The recorder was down when somebody stopped the program, so after a start of the whole strih it still says that
/// the program is recorded.
#[test]
fn what_was_stopped_without_a_recorder_does_not_begin_after_a_start() {
    let mut m = switcher();
    send(&mut m, 1, "recorder", report(&[]));
    record(&mut m, 2, "program", true);
    record(&mut m, 2, "cam2", true);
    record(&mut m, 500, "program", false);
    let stored = m.stored();
    let start = |stored: &Stored| {
        let mut again = switcher();
        assert_eq!(again.restore(stored.clone()), []);
        again
    };
    let mut from_before = report(&[]);
    from_before["wanted"] = json!(["program", "cam2"]);

    let mut again = start(&stored);
    assert_eq!(
        again.stored(),
        stored,
        "it is not forgotten until the recorder says something"
    );
    send(&mut again, 1, "recorder", from_before.clone());
    assert_eq!(recorded(&again), "cam2");
    assert_eq!(again.stored(), stored);

    // The same when it is stopped after the start.
    let mut again = start(&stored);
    record(&mut again, 1, "cam2", false);
    let mut third = start(&again.stored());
    send(&mut third, 1, "recorder", from_before.clone());
    assert_eq!(recorded(&third), "");

    // A recording that runs is never stopped by what is stored, and it speaks only for itself.
    let mut again = start(&stored);
    send(&mut again, 1, "recorder", report(&["program"]));
    assert_eq!(recorded(&again), "program");
    let mut again = start(&stored);
    let mut only_the_camera = report(&["cam2"]);
    only_the_camera["wanted"] = json!(["program", "cam2"]);
    send(&mut again, 1, "recorder", only_the_camera);
    assert_eq!(recorded(&again), "cam2");

    // A file from before it says nothing of recordings.
    let mut old = serde_json::to_value(&stored).unwrap();
    let chosen = old["chosen"].as_object_mut().unwrap();
    chosen.remove("recorded");
    let old: Stored = serde_json::from_value(old).unwrap();
    let mut again = start(&old);
    assert_eq!(again.stored(), old);
    send(&mut again, 1, "recorder", from_before);
    assert_eq!(recorded(&again), "program cam2");
}

#[test]
fn little_room_is_told_only_while_something_is_recorded() {
    let mut m = switcher();
    let mut say = |sources: &[&str], minutes: u32| {
        let mut report = report(sources);
        report["disk"]["minutesLeft"] = minutes.into();
        send(&mut m, 1, "recorder", report);
        alerts(&m)
    };
    assert_eq!(say(&["program"], 60), []);
    let text = "Na disku je miesto už len na 59 min nahrávania";
    let low = (AlertCode::DiskLow, None, text.into());
    assert_eq!(say(&["program"], 59), [low]);
    assert_eq!(say(&[], 59), []);
}

#[test]
fn little_room_for_the_cameras_is_not_told_of_the_program() {
    let mut m = switcher();
    let mut say = |wanted: &[&str], files: &[&str], troubles: Value| {
        let mut report = report(files);
        report["wanted"] = json!(wanted);
        report["disk"]["minutesLeft"] = 7.into();
        report["troubles"] = troubles;
        send(&mut m, 1, "recorder", report);
        let mut texts = alerts(&m).into_iter();
        texts.find(|(code, ..)| *code == AlertCode::DiskLow)
    };
    let low = |whom: &str| {
        let text = format!("Na disku je miesto už len na 7 min nahrávania{whom}");
        Some((AlertCode::DiskLow, None, text))
    };
    // How long the program still goes on is not known here, so nothing is promised of it.
    let both = &["program", "cam2"];
    assert_eq!(say(both, both, json!([])), low(" kamier"));
    assert_eq!(say(&["cam2"], &["cam2"], json!([])), low(" kamier"));
    // The minutes count a camera without a file too, as long as there would be room for it.
    let trouble = |reason: &str| json!([{"source": "cam2", "reason": reason}]);
    let without = &["program"];
    assert_eq!(say(both, without, trouble("no_picture")), low(" kamier"));
    assert_eq!(say(both, without, trouble("disk_full")), low(""));
}

#[test]
fn old_recordings_that_stay_are_told() {
    let mut m = switcher();
    let mut say = |stay: bool| {
        let mut report = report(&[]);
        report["oldStay"] = stay.into();
        send(&mut m, 1, "recorder", report);
        alerts(&m)
    };
    let text = "Staré nahrávky sa nedajú zmazať, miesto na disku nepribúda";
    assert_eq!(
        say(true),
        [(AlertCode::OldRecordingsStay, None, text.into())]
    );
    assert_eq!(say(false), []);
}

#[test]
fn a_lost_sound_is_told() {
    let mut m = switcher();
    for (signal, lost) in [("lost", true), ("ok", false), ("off", false)] {
        let mut report = report(&[]);
        report["sound"] = signal.into();
        send(&mut m, 1, "recorder", report);
        let text = "Neprichádza zvuk programu".to_string();
        let wanted = lost.then_some((AlertCode::SoundLost, None, text));
        assert_eq!(alerts(&m), Vec::from_iter(wanted), "{signal}");
    }
}

#[test]
fn the_rates_and_the_delay_have_limits() {
    let mut m = switcher();
    let good = m.settings();
    let rates = (good.program_mbps, good.camera_mbps, good.sound_delay_ms);
    assert_eq!(rates, (Some(20), Some(100), Some(64)));
    let mut set = |field: &str, value: Value| {
        let mut settings = serde_json::to_value(&good).unwrap();
        settings[field] = value;
        let answer = m.set_settings(serde_json::from_value(settings).unwrap());
        (answer.map(|_| ()).map_err(|e| e.to_string()), m.settings())
    };
    for (field, wrong, right) in [
        ("programMbps", [0, 121], [1, 120]),
        ("cameraMbps", [0, 121], [1, 120]),
        ("soundDelayMs", [-501, 1001], [-500, 1000]),
    ] {
        for value in wrong {
            let (answer, _) = set(field, value.into());
            assert!(answer.unwrap_err().contains(&value.to_string()), "{field}");
        }
        for value in right {
            let (answer, settings) = set(field, value.into());
            answer.unwrap();
            let settings = serde_json::to_value(settings).unwrap();
            assert_eq!(settings[field], value, "{field}");
            // Who leaves it out keeps it.
            let (answer, settings) = set(field, Value::Null);
            answer.unwrap();
            assert_eq!(serde_json::to_value(settings).unwrap()[field], value);
        }
    }
}
