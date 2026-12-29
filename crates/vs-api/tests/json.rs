//! The JSON the clients see. Changing one of these breaks them.

use std::time::Duration;

use schemars::schema_for;
use serde_json::{from_value, json, to_value};
use vs_api::*;

#[test]
fn a_switch_is_on_off_or_toggle() {
    let resolved = |v: serde_json::Value| {
        let s: Switch = from_value(v).unwrap();
        (s.resolve(false), s.resolve(true))
    };
    assert_eq!(resolved(json!(true)), (true, true));
    assert_eq!(resolved(json!(false)), (false, false));
    assert_eq!(resolved(json!("toggle")), (true, false));
    assert!(from_value::<Switch>(json!("maybe")).is_err());
    assert!(from_value::<Switch>(json!(1)).is_err());
}

#[test]
fn a_command_has_a_name_and_args() {
    let cases = [
        json!({"name": "preview", "args": {"source": "cam1"}}),
        json!({"name": "take", "args": {"kind": "fade", "durationMs": 500}}),
        json!({"name": "program", "args": {"source": "cam1", "kind": "cut"}}),
        json!({"name": "cg", "args": {"layer": "sp-program", "on": "toggle", "fadeMs": 0}}),
        json!({"name": "moderatori", "args": {"camera": "cam1"}}),
        json!({"name": "grading", "args": {"source": "program"}}),
        json!({"name": "crew", "args": {"cam4": true}}),
        json!({"name": "recording", "args": {"active": false}}),
        json!({"name": "camera-recording", "args": {"source": "cam2", "active": true}}),
        json!({"name": "recorder", "args": {
            "wanted": ["cam2"], "withProgram": ["cam2"],
            "recordings": [{"source": "cam2", "since": "2026-12-22T10:00:00+01:00", "file": "a.mkv",
                "repeated": 3}],
            "disk": {"freeGb": 347, "mayGoGb": 20, "minutesLeft": 380},
            "oldStay": true,
            "sound": "ok",
            "soundCounts": {"packets": 6000, "lost": 32, "gaps": 2, "underruns": 1},
            "troubles": [{"source": "program", "reason": "disk_full"}],
            "cut": [{"source": "cam3", "reason": "cannot_write"}],
            "ndi": {"program": {"signal": "ok", "receivers": 2}}
        }}),
        json!({"name": "stream", "args": {"status": "http://stream.example/status", "live": true}}),
        json!({"name": "output", "args": {"output": "HDMI-1", "show": "multiview"}}),
        json!({"name": "ndi", "args": {"output": "program", "on": true}}),
        json!({"name": "reload", "args": {"source": "bible"}}),
        json!({"name": "measurement-code", "args": {"active": true}}),
        json!({"name": "scene", "args": {"scene": "guests", "name": "Hostia", "new": true,
            "items": [{"source": "cam1", "on": true}, {"source": "cg", "on": false}]}}),
        json!({"name": "scene", "args": {"scene": "guests", "items": []}}),
        json!({"name": "add-scene-item", "args": {"scene": "guests", "source": "bible"}}),
        json!({"name": "delete-scene-item", "args": {"scene": "guests", "source": "bible"}}),
        json!({"name": "scene-item", "args": {"scene": "cg", "source": "presenter", "move": "up"}}),
        json!({"name": "false-color", "args":
            {"view": "crew", "area": 0, "field": 1, "falseColor": "lut:night-2"}}),
        json!({"name": "delete-lut", "args": {"lut": "night-2"}}),
    ];
    for case in cases {
        let command: Command = from_value(case.clone()).unwrap();
        assert_eq!(to_value(command).unwrap(), case);
    }
}

/// The engine, the recorder and the server can be of different versions for a while.
#[test]
fn what_an_older_vswitcher_does_not_count_is_not_there() {
    let older = json!({"camera": "cam1", "way": "jpeg-xs", "address": "0.0.0.0:7001", "signal": "ok",
        "received": 9, "damaged": 1, "lost": 2, "shown": 8, "repeated": 0, "dropped": 1, "offClock": 0});
    let read: Reception = from_value(older.clone()).unwrap();
    assert_eq!(
        (read.surplus, read.latency_ms, read.resends),
        (None, None, None)
    );
    assert_eq!(to_value(read).unwrap(), older);
    let one = json!({"source": "cam2", "since": "2026-12-22T10:00:00+01:00", "file": "a.mkv"});
    let older = json!({"wanted": [], "recordings": [one], "disk": {"freeGb": 1, "minutesLeft": 2}, "sound": "ok"});
    let read: Report = from_value(older).unwrap();
    assert_eq!(read.sound_counts, None);
    assert_eq!(read.recordings[0].repeated, 0);
    let older = json!({"slotMs": 33.3, "seconds": [], "missed": 0, "computer": {},
        "cameras": [{"camera": "cam1", "reserveMs": 19, "lostInHour": 0}]});
    let read: Performance = from_value(older.clone()).unwrap();
    assert_eq!((&read.stream, read.cameras[0].quality), (&None, None));
    assert_eq!(to_value(read).unwrap(), older);
}

#[test]
fn a_recording_says_only_when_pictures_were_repeated() {
    let recording = |repeated| {
        to_value(Recording {
            active: true,
            repeated,
            ..Recording::default()
        })
        .unwrap()
    };
    assert_eq!(recording(0), json!({"active": true}));
    assert_eq!(recording(1), json!({"active": true, "repeated": 1}));
}

#[test]
fn a_command_may_carry_what_v1_does_not_know_yet() {
    let newer = json!({"type": "command", "id": "1", "name": "take",
        "args": {"kind": "cut", "sound": "follow"}, "sentAt": 5});
    let read: ClientMessage = from_value(newer).unwrap();
    let ClientMessage::Command { id, command } = read else {
        panic!("{read:?}");
    };
    assert_eq!(id, "1");
    assert_eq!(
        command,
        Command::Take(TakeArgs {
            kind: TransitionKind::Cut,
            duration_ms: None
        })
    );
}

#[test]
fn a_failure_says_why() {
    let failed = Failed::new(ErrorCode::UnknownSource, "no source 'cam9'");
    assert_eq!(
        to_value(Outcome::Failed(failed)).unwrap(),
        json!({"ok": false, "error": {"code": "unknown_source", "message": "no source 'cam9'"}})
    );
}

#[test]
fn an_id_is_plain_text() {
    let id = SourceId::new("cam1");
    assert_eq!((id.as_str(), id.to_string()), ("cam1", "cam1".into()));
    assert_eq!(to_value(&id).unwrap(), json!("cam1"));
    assert_eq!(id, SourceId::from("cam1"));
}

#[test]
fn a_field_without_a_word_about_colour_shows_the_picture_as_it_is() {
    let field: Field = from_value(json!({"source": "cam1"})).unwrap();
    assert_eq!(field, Field::of("cam1"));
    assert_eq!(field.false_color, FalseColor::Off);
    let empty: Field = from_value(json!({})).unwrap();
    assert_eq!(empty, Field::default());
}

#[test]
fn a_change_of_a_source_says_only_what_is_different() {
    let args: SourceArgs = from_value(json!({"source": "clock", "zoom": 150})).unwrap();
    let change = SourceChange {
        zoom: Some(150),
        ..SourceChange::default()
    };
    assert_eq!(args.change, change);
    assert_eq!(
        to_value(args).unwrap(),
        json!({"source": "clock", "zoom": 150})
    );
}

/// A vswitcher may be updated before its clients. A tally that cannot read the state goes dark.
#[test]
fn an_old_client_reads_the_state_of_a_newer_vswitcher() {
    let state: State = from_value(json!({
        "api": 1, "version": "2.0.0", "box": "strih-snv", "rev": 7,
        "program": "cam1", "preview": "resolume", "weather": "rain",
        "transition": {"active": true, "kind": "wipe", "durationMs": 500, "from": "cam2"},
        "fades": {"sourcesMs": 500, "cgMs": 500, "pagesMs": 500},
        "tally": {"program": ["cam1", "cam2"], "preview": []},
        "cg": {
            "presenter": {"state": "paused", "fadeMs": 500},
            "clock": {"state": "on", "fadeMs": 0}
        },
        "moderatori": {"camera": "cam3"},
        "grading": {"source": "cam3"},
        "crew": {"cam4": false},
        "recording": {"active": false},
        "sources": [{"id": "resolume", "name": "Resolume", "kind": "hologram", "signal": "frozen"}],
        "views": {"lobby": {"width": 16, "height": 9, "areas": [{
            "x": 0, "y": 0, "width": 16, "height": 9, "cols": 1, "rows": 1,
            "fields": [{"source": "cam1", "falseColor": "zebra"}]
        }]}},
        "outputs": {"HDMI-1": {"show": "clock"}},
        "stream": {"source": "resolume", "live": "paused"},
        "alerts": [{"code": "disk_full", "text": "Disk je plný"}]
    }))
    .unwrap();
    assert_eq!(state.tally.program.len(), 2);
    assert!(state.scenes.is_empty(), "from before the scenes");
    assert_eq!(state.transition.kind, TransitionKind::Unknown);
    assert_eq!(
        state.cg[&SourceId::from("presenter")].state,
        CgPhase::Unknown
    );
    assert_eq!(state.cg[&SourceId::from("clock")].state, CgPhase::On);
    let source = &state.sources[0];
    assert_eq!(
        (source.kind, source.signal),
        (SourceKind::Unknown, Signal::Unknown)
    );
    let field = &state.views[&ViewId::Unknown].areas[0].fields[0];
    assert_eq!(field.false_color, FalseColor::Unknown);
    assert_eq!(state.outputs["HDMI-1"].show, Show::Unknown);
    assert_eq!(state.stream.unwrap().live, Live::Unknown);
    assert_eq!(state.alerts[0].code, AlertCode::Unknown);
}

#[test]
fn a_loss_of_a_new_kind_is_still_a_loss() {
    let told =
        json!({"at": "2026-12-28T10:00:00+01:00", "secondsAgo": 5, "pictures": 2, "kind": "torn"});
    let loss: Loss = from_value(told).unwrap();
    assert_eq!((loss.pictures, loss.kind), (2, LossKind::Unknown));
}

/// And a client may be updated before its vswitcher.
#[test]
fn a_new_client_reads_the_state_of_an_older_vswitcher() {
    let state: State = from_value(json!({
        "api": 1, "version": "0.3.0", "box": "strih-snv", "rev": 7,
        "program": "cam1", "preview": "cam2",
        "transition": {"active": false, "kind": "cut", "durationMs": 500},
        "fades": {"sourcesMs": 500, "cgMs": 500},
        "tally": {"program": ["cam1"], "preview": ["cam2"]},
        "cg": {}, "moderatori": {"camera": "cam3"}, "grading": {"source": "cam3"},
        "crew": {"cam4": false},
        "recording": {"active": false}, "sources": [], "views": {}, "alerts": []
    }))
    .unwrap();
    assert!(state.outputs.is_empty());
    assert!(state.ndi.is_empty());
    assert!(state.luts.is_empty());
    assert_eq!(state.moderatori.over, None);
    assert_eq!(state.camera_recordings, Default::default());
    assert_eq!(state.recorder, Recorder::default());
    assert_eq!(state.stream, None);
    assert_eq!(
        to_value(state.sound).unwrap(),
        json!({"signal": "off", "delayMs": 0})
    );
}

#[test]
fn a_disk_has_room_for_so_many_minutes() {
    // 120 Mb/s are 900 MB in a minute.
    let disk = |free, mbps| {
        let disk = Disk::of(free, mbps, Disk::KEPT);
        (disk.free_gb, disk.minutes_left)
    };
    assert_eq!(disk(347_999_999_999, 120), (347, 384));
    // The last 2 GB are not for the recordings.
    assert_eq!(disk(2_899_999_999, 120), (2, 0));
    assert_eq!(disk(2_900_000_000, 120), (2, 1));
    assert_eq!(disk(2_007_500_000, 0), (2, 1));
    assert_eq!(disk(1_999_999_999, 1), (1, 0));
    // The cameras leave room for the program: 23 Mb/s with its sound are 10.35 GB in an hour.
    assert_eq!(Disk::kept_by_cameras(0, 20), 2_000_000_000);
    assert_eq!(Disk::kept_by_cameras(180, 20), 33_050_000_000);
    let camera = Disk::of(33_822_500_000, 103, Disk::kept_by_cameras(180, 20));
    assert_eq!((camera.free_gb, camera.minutes_left), (33, 1));
}

#[test]
fn what_may_go_is_told_beside_what_is_free() {
    let disk = Disk::of(215_000_000_000, 23, Disk::KEPT);
    let old = disk.with_old(60_999_999_999, 154_999_999_999);
    assert_eq!((old.free_gb, old.may_go_gb), (60, 154));
    assert_eq!(old.minutes_left, disk.minutes_left);
    let told = |disk| serde_json::to_value::<Disk>(disk).unwrap();
    let is = json!({"freeGb": 60, "mayGoGb": 154, "minutesLeft": 1234});
    assert_eq!(told(old), is);
    // Where nothing is ever deleted it looks as before.
    let without = json!({"freeGb": 215, "minutesLeft": 1234});
    assert_eq!(told(disk), without);
    assert_eq!(from_value::<Disk>(without).unwrap(), disk);
}

#[test]
fn the_longer_the_program_is_recorded_the_less_room_is_left_for_it() {
    let after = |hours, minutes: u64| {
        // A minute counts when it is over.
        let recorded = Duration::from_secs(minutes * 60 + 59);
        Disk::minutes_to_come(hours, recorded)
    };
    assert_eq!([0, 1, 200, 239].map(|n| after(7, n)), [420, 419, 220, 181]);
    // Nobody knows how long it really takes.
    assert_eq!([240, 241, 420, 6_000].map(|n| after(7, n)), [180; 4]);
    assert_eq!([after(1, 0), after(1, 30), after(0, 0)], [60, 60, 0]);
    assert_eq!(after(u32::MAX, 0), u32::MAX);
}

/// The program with 23 Mb/s and two cameras with as many each: 172.5 MB in a minute and 345 MB.
#[test]
fn cameras_beside_the_program_take_what_it_does_not_need_any_more() {
    let left = |gb: u64, minutes| {
        let disk = Disk::beside_the_program(gb * 1_000_000_000, 20, 46, minutes);
        assert_eq!(u64::from(disk.free_gb), gb);
        disk.minutes_left
    };
    // 74.45 GB are for the box and for seven hours of the program.
    assert_eq!([74, 75, 119, 143].map(|gb| left(gb, 420)), [0, 1, 129, 198]);
    // From the last three of the seven hours on nothing of its room gets free: 517.5 MB in a minute.
    assert_eq!([157, 158, 189].map(|gb| left(gb, 420)), [239, 241, 301]);
    assert_eq!([12, 13].map(|gb| left(gb, 60)), [0, 1]);
    // Without any room for the program all of them end together.
    assert_eq!([2, 3].map(|gb| left(gb, 0)), [0, 1]);
}

/// The settings on disk and those from an older client know no addresses.
#[test]
fn settings_without_addresses_can_be_read() {
    let old = json!({"fadeMs": 500, "cgFadeMs": 400, "names": []});
    let settings: Settings = from_value(old).unwrap();
    assert_eq!(
        (settings.addresses, settings.moderatori_over),
        (vec![], None)
    );
}

/// To say nothing about the stream is not the same as to take it away.
#[test]
fn the_stream_is_set_taken_away_or_left_as_it_is() {
    let settings =
        json!({"fadeMs": 500, "cgFadeMs": 400, "names": [], "addresses": [], "cameras": []});
    let of = |stream: Option<serde_json::Value>| {
        let mut settings = settings.clone();
        if let Some(stream) = stream {
            settings["stream"] = stream;
        }
        let read: Settings = from_value(settings.clone()).unwrap();
        assert_eq!(
            to_value(&read).unwrap(),
            settings,
            "it is written as it was read"
        );
        read.stream
    };
    assert_eq!(of(None), None);
    assert_eq!(of(Some(json!(null))), Some(None));
    let stream = json!({"source": "stream", "status": "http://stream.example/status"});
    let wanted = StreamSetting {
        source: "stream".into(),
        status: "http://stream.example/status".into(),
    };
    assert_eq!(of(Some(stream)), Some(Some(wanted)));
}

#[test]
fn an_old_client_reads_the_messages_of_a_newer_vswitcher() {
    let read = |v| from_value::<ServerMessage>(v).unwrap();
    let news = json!({"type": "news", "text": "x"});
    assert_eq!(read(news), ServerMessage::Unknown);
    let ServerMessage::Result { outcome, .. } =
        read(json!({"type": "result", "id": "1", "ok": true, "rev": 2, "warning": "hot"}))
    else {
        panic!();
    };
    let Outcome::Done(done) = outcome else {
        panic!();
    };
    assert_eq!(done.warning, Some(Warning::Unknown));
    let ServerMessage::Error { error } =
        read(json!({"type": "error", "error": {"code": "tired", "message": "x"}}))
    else {
        panic!();
    };
    assert_eq!(error.code, ErrorCode::Unknown);
}

#[test]
fn a_view_has_the_same_name_as_in_the_json() {
    for view in ViewId::ALL {
        let name = serde_json::to_value(view).unwrap();
        assert_eq!(name, view.as_str());
        assert_eq!(ViewId::named(view.as_str()), Some(view));
    }
    assert_eq!(ViewId::named("unknown"), None);
}

#[test]
fn false_colour_is_a_type_or_the_next_one() {
    let args = |wish: &str| -> FalseColorArgs {
        let command = json!({ "name": "false-color", "args":
            { "view": "shading", "area": 1, "field": 0, "falseColor": wish } });
        match from_value(command).unwrap() {
            Command::FalseColor(args) => args,
            other => panic!("{other:?}"),
        }
    };
    let next = args("next");
    assert_eq!((next.view, next.area, next.field), (ViewId::Shading, 1, 0));
    assert_eq!(next.false_color, FalseColorWish::NEXT);
    let arri = FalseColorWish::Set(FalseColor::Arri);
    assert_eq!(args("arri").false_color, arri);
    assert_eq!(arri.resolve(&FalseColor::Off, &[]), FalseColor::Arri);
    // Of a newer vswitcher.
    let unknown = FalseColorWish::Set(FalseColor::Unknown);
    assert_eq!(args("something").false_color, unknown);

    let from_off = |luts: &[Lut], times| {
        let mut now = FalseColor::Off;
        let next = |_| {
            now = FalseColorWish::NEXT.resolve(&now, luts);
            to_value(&now).unwrap()
        };
        (0..times).map(next).collect::<Vec<_>>()
    };
    assert_eq!(from_off(&[], 4), ["red-video", "arri", "spectrum", "off"]);
    let own = ["warm", "night"].map(|id| Lut {
        id: id.into(),
        name: "Look".into(),
        points: 33,
    });
    let after = from_off(&own, 7).split_off(2);
    assert_eq!(
        after,
        ["spectrum", "lut:warm", "lut:night", "off", "red-video"]
    );
    // One that is gone, or of a newer vswitcher.
    for lost in [FalseColor::Unknown, FalseColor::Lut("summer".into())] {
        assert_eq!(FalseColorWish::NEXT.resolve(&lost, &own), FalseColor::Off);
    }
}

#[test]
fn a_type_of_false_colour_is_one_word() {
    let lut = FalseColor::Lut("warm-2".into());
    let words = ["off", "red-video", "arri", "spectrum", "lut:warm-2"];
    for (one, word) in FalseColor::TYPES.into_iter().chain([lut]).zip(words) {
        assert_eq!(from_value::<FalseColor>(json!(word)).unwrap(), one);
        assert_eq!(to_value(one).unwrap(), word);
    }
    for unknown in ["zebra", "lut", "LUT:warm", ""] {
        let read: FalseColor = from_value(json!(unknown)).unwrap();
        assert_eq!(read, FalseColor::Unknown, "{unknown}");
    }
    assert!(from_value::<FalseColor>(json!(7)).is_err());
    let schema = to_value(schema_for!(FalseColor)).unwrap();
    assert_eq!(schema["type"], "string");
    assert_eq!(schema["anyOf"][0]["enum"], json!(words[..4]));
    assert_eq!(schema["anyOf"][1]["pattern"], "^lut:[a-z0-9-]+$");
    // Others make types of their own from it, with this name.
    let field = to_value(schema_for!(Field)).unwrap();
    assert_eq!(field["$defs"]["FalseColor"]["anyOf"], schema["anyOf"]);
}

#[test]
fn a_lut_is_given_with_its_name_and_its_text() {
    let json = json!({"name": "Night", "text": "LUT_3D_SIZE 2", "new": true});
    let body: LutBody = from_value(json.clone()).unwrap();
    assert!(body.new);
    assert_eq!(to_value(body).unwrap(), json);
    let json = json!({"name": "Night", "text": ""});
    let body: LutBody = from_value(json.clone()).unwrap();
    assert!(!body.new);
    assert_eq!(to_value(body).unwrap(), json);
}

fn message(message: serde_json::Value) -> String {
    message.to_string()
}

#[test]
fn a_client_follows_the_state_change_by_change() {
    let mut follower = Follower::default();
    let change = |rev: u64| {
        let set = json!({"program": "cam2", "buttons": ["cam2"]});
        message(json!({"type": "change", "rev": rev, "set": set}))
    };
    let state = json!({
        "api": 1, "version": "0.9.0", "box": "strih-snv", "rev": 7,
        "program": "cam1", "preview": "cam2",
        "transition": {"active": false, "kind": "cut", "durationMs": 500},
        "fades": {"sourcesMs": 500, "cgMs": 500},
        "tally": {"program": ["cam1"], "preview": ["cam2"]},
        "cg": {}, "moderatori": {"camera": "cam3"}, "grading": {"source": "cam3"},
        "crew": {"cam4": false},
        "recording": {"active": false}, "sources": [], "views": {}, "alerts": []
    });
    // Nothing is known that could change.
    assert_eq!(follower.hear(&change(8)).unwrap(), Heard::Gap);
    let whole = message(json!({"type": "state", "state": state}));
    let Heard::State(first) = follower.hear(&whole).unwrap() else {
        panic!("it is the state");
    };
    assert_eq!((first.rev, first.program.as_str()), (7, "cam1"));
    let Heard::State(second) = follower.hear(&change(8)).unwrap() else {
        panic!("it is a change");
    };
    assert_eq!((second.rev, second.program.as_str()), (8, "cam2"));
    assert_eq!(second.preview, first.preview);
    assert_eq!(second.buttons, [SourceId::from("cam2")]);
    let stream = |rev: u64, stream: serde_json::Value| {
        message(json!({"type": "change", "rev": rev, "set": {"stream": stream}}))
    };
    let live = json!({"source": "stream", "live": "yes"});
    let heard = [live, json!(null)].into_iter().zip(9..).map(|(is, rev)| {
        let Heard::State(state) = follower.hear(&stream(rev, is)).unwrap() else {
            panic!("it is a change");
        };
        state.stream.as_ref().map(|stream| stream.live)
    });
    let heard: Vec<_> = heard.collect();
    assert_eq!(heard, [Some(Live::Yes), None], "it was taken away");
    // One was missed, and one came twice.
    assert_eq!(follower.hear(&change(12)).unwrap(), Heard::Gap);
    assert_eq!(follower.hear(&change(8)).unwrap(), Heard::Gap);
}

#[test]
fn a_client_knows_from_which_picture_on_the_state_holds() {
    let mut follower = Follower::default();
    let mut state = json!({
        "api": 1, "version": "1.9.0", "box": "strih-snv", "rev": 7, "atMs": 1_798_362_000_033_u64,
        "program": "cam1", "preview": "cam2",
        "transition": {"active": false, "kind": "cut", "durationMs": 500},
        "fades": {"sourcesMs": 500, "cgMs": 500},
        "tally": {"program": ["cam1"], "preview": ["cam2"]},
        "cg": {}, "moderatori": {"camera": "cam3"}, "grading": {"source": "cam3"},
        "crew": {"cam4": false},
        "recording": {"active": false}, "sources": [], "views": {}, "alerts": []
    });
    let mut hear = |value: serde_json::Value| match follower.hear(&message(value)).unwrap() {
        Heard::State(state) => (state.rev, state.at_ms),
        other => panic!("{other:?}"),
    };
    let whole = |state: &serde_json::Value| json!({"type": "state", "state": state});
    assert_eq!(hear(whole(&state)), (7, Some(1_798_362_000_033)));
    let change = json!({"rev": 8, "atMs": 1_798_362_000_066_u64, "set": {"program": "cam2"}});
    let read: Change = from_value(change.clone()).unwrap();
    assert_eq!(to_value(read).unwrap(), change);
    let mut change = change;
    change["type"] = "change".into();
    assert_eq!(hear(change), (8, Some(1_798_362_000_066)));

    // An older vswitcher says no time, and nobody makes one up.
    let older = json!({"type": "change", "rev": 9, "set": {"program": "cam1"}});
    assert_eq!(hear(older), (9, None));
    let older = json!({"rev": 9, "set": {"program": "cam1"}});
    let read: Change = from_value(older.clone()).unwrap();
    assert_eq!(to_value(read).unwrap(), older);
    state.as_object_mut().unwrap().remove("atMs");
    assert_eq!(hear(whole(&state)), (7, None));
    let read: State = from_value(state).unwrap();
    assert_eq!(to_value(read).unwrap().get("atMs"), None);
}

#[test]
fn a_client_hears_answers_and_what_is_no_news() {
    let mut follower = Follower::default();
    let mut hear = |value: serde_json::Value| follower.hear(&message(value));
    let answer = hear(json!({"type": "result", "id": "5", "ok": true, "rev": 9})).unwrap();
    let Heard::Answer { id, outcome } = answer else {
        panic!("{answer:?}");
    };
    assert!(id == "5" && matches!(outcome, Outcome::Done(_)));
    let error = json!({"code": "bad_request", "message": "no JSON"});
    let error = hear(json!({"type": "error", "error": error})).unwrap();
    assert!(matches!(error, Heard::Error(e) if e.code == ErrorCode::BadRequest));
    assert_eq!(hear(json!({"type": "newer"})).unwrap(), Heard::Nothing);
    assert!(hear(json!({"kind": "of another API"})).is_err());
}

#[test]
fn a_layer_that_fades_counts_as_what_it_will_be() {
    use CgPhase::*;
    let is_on = [On, FadingIn, FadingOut, Off, Unknown].map(CgPhase::is_on);
    assert_eq!(is_on, [true, true, false, false, false]);
}

#[test]
fn a_silent_sound_has_the_lowest_bars_and_no_loudness() {
    let bar = ChannelLevel {
        peak_db: ChannelLevel::BOTTOM_DB,
        held_db: ChannelLevel::BOTTOM_DB,
    };
    let silent = Level {
        channels: [bar; 2],
        lufs: None,
    };
    let bar = json!({"peakDb": -60.0, "heldDb": -60.0});
    let json = json!({"channels": [bar, bar]});
    assert_eq!(to_value(silent).unwrap(), json);
    assert_eq!(from_value::<Level>(json).unwrap(), silent);
}

#[test]
fn the_sound_can_also_be_moved_ahead() {
    let is_right = [-501, -500, 0, 1000, 1001].map(|ms| SOUND_DELAY_MS.contains(&ms));
    assert_eq!(is_right, [false, true, true, true, false]);
}

#[test]
fn what_a_field_shows_has_to_be_said() {
    let read = |json: &str| serde_json::from_str::<FieldBody>(json).map(|body| body.source);
    let cam6 = read(r#"{"area":2,"field":1,"source":"cam6"}"#).unwrap();
    assert_eq!(cam6, Some("cam6".into()));
    assert_eq!(read(r#"{"area":2,"field":1,"source":null}"#).unwrap(), None);
    // Otherwise a slip of the pen would empty the field.
    assert!(read(r#"{"area":2,"field":1,"sorce":"cam6"}"#).is_err());
    for schema in [schema_for!(FieldArgs), schema_for!(FieldBody)] {
        let required = schema.get("required").unwrap().as_array().unwrap();
        assert!(required.contains(&json!("source")), "{required:?}");
    }
}

#[test]
fn a_field_stays_in_its_column_and_row_when_its_area_is_divided_again() {
    let mut area = Area {
        x: 0,
        y: 0,
        width: 1280,
        height: 720,
        cols: 2,
        rows: 2,
        fields: ["cam1", "cam2", "cam3", "cam4"].map(Field::of).into(),
    };
    let names = |area: &Area| {
        let name = |field: &Field| {
            field
                .source
                .as_ref()
                .map_or("-", SourceId::as_str)
                .to_owned()
        };
        area.fields.iter().map(name).collect::<Vec<_>>().join(" ")
    };
    area.divide(3, 2);
    assert_eq!((area.cols, area.rows), (3, 2));
    assert_eq!(names(&area), "cam1 cam2 - cam3 cam4 -");
    area.divide(1, 3);
    assert_eq!(names(&area), "cam1 cam3 -");
    let mut layout = Layout {
        width: 1280,
        height: 720,
        areas: vec![area],
    };
    layout.field_mut(0, 2).unwrap().source = Some("bible".into());
    assert_eq!(names(&layout.areas[0]), "cam1 cam3 bible");
    assert_eq!(layout.field_mut(0, 3), None);
    assert_eq!(layout.field_mut(1, 0), None);
}

/// The page does to its own copy what vswitcher will do.
#[test]
fn a_source_moves_by_one_and_stays_at_the_end() {
    let moved = |source: &str, step| {
        let mut items = ["cam1", "bible", "cg"].map(SceneItem::on);
        move_item(&mut items, &source.into(), step);
        items.map(|item| item.source.0).join(" ")
    };
    assert_eq!(moved("cam1", Step::Up), "bible cam1 cg");
    assert_eq!(moved("bible", Step::Up), "cam1 cg bible");
    assert_eq!(moved("cg", Step::Down), "cam1 cg bible");
    assert_eq!(moved("bible", Step::Down), "bible cam1 cg");
    assert_eq!(moved("cg", Step::Up), "cam1 bible cg");
    assert_eq!(moved("cam1", Step::Down), "cam1 bible cg");
    assert_eq!(moved("cam7", Step::Up), "cam1 bible cg");
}

#[test]
fn a_source_is_added_once_and_in_cg_it_waits() {
    let added = |scene: &str, source: &str, on| {
        let mut items = vec![SceneItem::on("cam1")];
        add_item(&mut items, &scene.into(), &source.into(), on);
        let words = items.iter().map(|it| format!("{} {}", it.source, it.on));
        words.collect::<Vec<_>>()
    };
    assert_eq!(added("guests", "bible", None), ["cam1 true", "bible true"]);
    assert_eq!(added("cg", "bible", None), ["cam1 true", "bible false"]);
    assert_eq!(
        added("cg", "bible", Some(true)),
        ["cam1 true", "bible true"]
    );
    assert_eq!(
        added("guests", "bible", Some(false)),
        ["cam1 true", "bible false"]
    );
    assert_eq!(added("guests", "cam1", Some(false)), ["cam1 true"]);
}
