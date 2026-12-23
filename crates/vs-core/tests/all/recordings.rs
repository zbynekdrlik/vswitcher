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
        ("disk_full", "Cam 2 sa nenahráva, disk je plný"),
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
    }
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
    assert_eq!(rates, (Some(20), Some(100), Some(31)));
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
