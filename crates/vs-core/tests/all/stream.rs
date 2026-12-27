//! Whether the stream is live. 30 frames are a second.

use serde_json::{Value, json};
use vs_api::*;
use vs_core::*;

use crate::switcher::{send, setup, switcher, try_send};

const STATUS: &str = "http://stream.example:8910/api/status";

fn stream(source: &str, status: &str) -> StreamSetting {
    StreamSetting {
        source: source.into(),
        status: status.into(),
    }
}

/// Changes only the stream.
fn set(m: &mut Switcher, stream: Option<StreamSetting>) -> Result<Applied, CommandError> {
    let mut settings = m.settings();
    settings.stream = Some(stream);
    m.set_settings(settings)
}

/// The one who asks says what the answer was.
fn say(m: &mut Switcher, frame: u64, live: bool) -> Option<Change> {
    let args = json!({"status": STATUS, "live": live});
    send(m, frame, "stream", args).change
}

/// A vswitcher in which `sp-program` is the stream.
fn with_stream() -> Switcher {
    let mut m = switcher();
    set(&mut m, Some(stream("sp-program", STATUS))).unwrap();
    m
}

fn live(m: &Switcher) -> Option<Live> {
    m.state().stream.map(|stream| stream.live)
}

/// What a change says about the stream.
fn told(change: Option<Change>) -> Option<Value> {
    change?.set.get("stream").cloned()
}

#[test]
fn the_state_says_whether_the_stream_is_live() {
    let mut m = switcher();
    assert_eq!(m.state().stream, None);
    let applied = set(&mut m, Some(stream("sp-program", STATUS))).unwrap();
    assert_eq!(applied.effects, [Effect::Store]);
    // Nobody has asked yet.
    let unknown = json!({"source": "sp-program", "live": "unknown"});
    assert_eq!(told(applied.change), Some(unknown));

    let yes = json!({"source": "sp-program", "live": "yes"});
    assert_eq!(told(say(&mut m, 1, true)), Some(yes));
    assert_eq!(say(&mut m, 31, true), None, "it is no news");
    let no = json!({"source": "sp-program", "live": "no"});
    assert_eq!(told(say(&mut m, 61, false)), Some(no));
}

#[test]
fn what_is_said_every_second_is_not_stored() {
    let mut m = with_stream();
    let args = json!({"status": STATUS, "live": true});
    assert_eq!(send(&mut m, 1, "stream", args).effects, []);
}

#[test]
fn after_five_seconds_without_an_answer_nobody_knows() {
    for said in [true, false] {
        let mut m = with_stream();
        say(&mut m, 100, said);
        let is = if said { Live::Yes } else { Live::No };
        assert_eq!(m.step(249), None);
        assert_eq!(live(&m), Some(is));
        // The time alone tells it, and only once.
        let unknown = json!({"source": "sp-program", "live": "unknown"});
        assert_eq!(told(m.step(250)), Some(unknown));
        assert_eq!(m.step(251), None);
        assert_eq!(live(&m), Some(Live::Unknown));
        // An answer that comes after all is good again.
        say(&mut m, 300, said);
        assert_eq!(live(&m), Some(is));
    }
}

/// The program was held up, and one step goes over the end of the time.
#[test]
fn no_frame_has_to_be_the_one_in_which_the_time_is_over() {
    let mut m = with_stream();
    say(&mut m, 100, true);
    m.step(240);
    assert!(m.step(400).is_some());
    assert_eq!(live(&m), Some(Live::Unknown));
}

#[test]
fn every_answer_counts_from_its_own_frame() {
    let mut m = with_stream();
    say(&mut m, 100, true);
    say(&mut m, 200, true);
    assert_eq!(m.step(349), None);
    assert!(m.step(350).is_some());
}

#[test]
fn without_a_setting_there_is_no_stream() {
    let mut m = with_stream();
    say(&mut m, 1, true);
    // What says nothing about it leaves it as it is.
    let mut others = m.settings();
    others.stream = None;
    m.set_settings(others).unwrap();
    assert_eq!(live(&m), Some(Live::Yes));

    let applied = set(&mut m, None).unwrap();
    assert_eq!(m.state().stream, None);
    assert_eq!(
        told(applied.change),
        Some(Value::Null),
        "everybody hears it"
    );
    assert_eq!(m.settings().stream, Some(None));
    let args = json!({"status": STATUS, "live": true});
    let refused = try_send(&mut m, 2, "stream", args).unwrap_err();
    assert_eq!(refused, CommandError::NotFound("stream"));
    assert_eq!(m.step(1000), None);
}

/// Somebody asked the old address while the settings changed.
#[test]
fn what_another_address_said_does_not_count() {
    let mut m = with_stream();
    say(&mut m, 1, true);
    let other = "http://other.example/api/status";
    set(&mut m, Some(stream("sp-program", other))).unwrap();
    assert_eq!(live(&m), Some(Live::Unknown));
    let late = json!({"status": STATUS, "live": true});
    let refused = try_send(&mut m, 2, "stream", late).unwrap_err();
    assert_eq!(refused, CommandError::NotFound("stream"));
    assert_eq!(live(&m), Some(Live::Unknown));

    // Another source with the same address is the same stream.
    send(&mut m, 3, "stream", json!({"status": other, "live": true}));
    set(&mut m, Some(stream("cam7", other))).unwrap();
    let state = m.state().stream.unwrap();
    assert_eq!((state.source, state.live), ("cam7".into(), Live::Yes));
}

#[test]
fn a_stream_that_cannot_be_is_refused() {
    let mut m = with_stream();
    let before = m.settings();
    let long = format!("http://stream.example/{}", "x".repeat(1024));
    for (source, status, why) in [
        ("cam9", STATUS, "no source 'cam9'"),
        ("program", STATUS, "no source 'program'"),
        (
            "cam1",
            "",
            "the address of the status of the stream is empty",
        ),
        (
            "cam1",
            "stream.example",
            "the address of the status of the stream is not a web address",
        ),
        (
            "cam1",
            "http://me:secret@stream.example/",
            "the address of the status of the stream has a password in it, and everybody can read it here",
        ),
        (
            "cam1",
            "https://stream.example/",
            "the address of the status of the stream does not begin with http://",
        ),
        (
            "cam1",
            &long,
            "the address of the status of the stream is too long",
        ),
    ] {
        let refused = set(&mut m, Some(stream(source, status))).unwrap_err();
        assert_eq!(refused.to_string(), why, "{status}");
    }
    assert_eq!(m.settings(), before);
}

#[test]
fn the_stream_comes_back_after_a_stop() {
    let m = with_stream();
    let stored = m.stored();
    let mut started = Switcher::new(setup()).unwrap();
    assert_eq!(started.restore(stored.clone()), []);
    assert_eq!(started.settings().stream, m.settings().stream);
    assert_eq!(live(&started), Some(Live::Unknown));

    // A file from before it says nothing.
    let mut old = stored.clone();
    old.settings.stream = None;
    let mut started = Switcher::new(setup()).unwrap();
    assert_eq!(started.restore(old), []);
    assert_eq!(started.settings().stream, Some(None));

    // What does not fit is left out, and the rest is taken.
    let mut wrong = stored;
    wrong.settings.fade_ms = 700;
    wrong.settings.stream = Some(Some(stream("cam9", STATUS)));
    let mut started = Switcher::new(setup()).unwrap();
    let unknown = CommandError::UnknownSource("cam9".into());
    assert_eq!(started.restore(wrong), [unknown]);
    assert_eq!(started.settings().stream, Some(None));
    assert_eq!(started.settings().fade_ms, 700);
}

#[test]
fn a_deleted_source_is_no_stream_any_more() {
    let mut m = with_stream();
    let page = json!({"source": "clock", "kind": "page", "name": "Hodiny"});
    send(&mut m, 1, "source", page.clone());
    set(&mut m, Some(stream("clock", STATUS))).unwrap();
    say(&mut m, 1, true);
    send(&mut m, 1, "delete-source", json!({"source": "bible"}));
    assert_eq!(live(&m), Some(Live::Yes), "it was another one");
    send(&mut m, 1, "delete-source", json!({"source": "clock"}));
    assert_eq!(m.settings().stream, Some(None));
    assert_eq!(m.state().stream, None);
    send(&mut m, 1, "source", page);
    assert_eq!(m.state().stream, None, "a new one with its id is not it");
}
