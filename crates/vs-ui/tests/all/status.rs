use vs_api::*;
use vs_ui::status::*;

use crate::strih::{state, switcher};

/// The line with this label.
fn line(state: &State, label: &str) -> (String, Mood) {
    let line = whole(state, None).into_iter().find(|it| it.label == label);
    let line = line.unwrap_or_else(|| panic!("no line '{label}'"));
    (line.value, line.mood)
}

fn is(value: &str, mood: Mood) -> (String, Mood) {
    (value.into(), mood)
}

#[test]
fn the_program_is_bad_when_nobody_takes_it_or_the_card_is_away() {
    let mut switcher = switcher();
    let program = |state: State| line(&state, "Program do streamu");
    assert_eq!(program(switcher.state()), is("v poriadku", Mood::Good));
    switcher.set_program_unheard(true);
    let unheard = is("nikto ho neprijíma", Mood::Bad);
    assert_eq!(program(switcher.state()), unheard);
    switcher.set_card_failed(true);
    let without_card = is("ide bez grafickej karty", Mood::Bad);
    assert_eq!(program(switcher.state()), without_card);
    let health = Health {
        missed: 6,
        missed_at_start: Some(2),
    };
    switcher.set_health(health);
    let missed = line(&switcher.state(), "Vynechané snímky");
    assert_eq!(missed, is("4", Mood::Plain));
}

#[test]
fn two_versions_at_once_are_told() {
    let state = state();
    let own = state.version.clone();
    let version = |server| whole(&state, server).pop().unwrap();
    assert_eq!(version(None).label, "Verzia");
    for server in [None, Some(own.as_str())] {
        assert_eq!(
            (version(server).value, version(server).mood),
            is(&own, Mood::Plain)
        );
    }
    let other = version(Some("99.0.0"));
    let both = format!("strih {own}, server 99.0.0");
    assert_eq!((other.value, other.mood), is(&both, Mood::Bad));
}

#[test]
fn the_cameras_that_do_not_come_are_named() {
    let mut switcher = switcher();
    let all = is("všetkých 7", Mood::Good);
    assert_eq!(line(&switcher.state(), "Kamery"), all);
    switcher.set_signal(&"cam6".into(), Signal::Lost).unwrap();
    let one = is("6 zo 7, chýba Cam 6", Mood::Bad);
    assert_eq!(line(&switcher.state(), "Kamery"), one);
    switcher.set_signal(&"cam2".into(), Signal::Late).unwrap();
    let two = is("5 zo 7, chýba Cam 2, Cam 6", Mood::Bad);
    assert_eq!(line(&switcher.state(), "Kamery"), two);
    // One that has not come since the start may be at home.
    let mut state = state();
    state.sources[0].signal = Signal::Off;
    let at_home = is("6 zo 7, chýba Cam 1", Mood::Plain);
    assert_eq!(line(&state, "Kamery"), at_home);
}

#[test]
fn the_sound_and_the_disk_have_their_lines() {
    let mut state = state();
    for (signal, value, mood) in [
        (Signal::Ok, "v poriadku", Mood::Good),
        (Signal::Late, "mešká", Mood::Bad),
        (Signal::Lost, "neprichádza", Mood::Bad),
        (Signal::Off, "nepoužíva sa", Mood::Plain),
    ] {
        state.sound.signal = signal;
        assert_eq!(line(&state, "Zvuk z pultu"), is(value, mood));
    }
    let mut disk = |minutes_left, may_go_gb| {
        state.recorder.disk = Some(Disk {
            free_gb: 347,
            may_go_gb,
            minutes_left,
        });
        line(&state, "Miesto na nahrávky")
    };
    assert_eq!(disk(365, 0), is("347 GB, na 6 h 5 min", Mood::Good));
    assert_eq!(disk(60, 0), is("347 GB, na 1 h 0 min", Mood::Good));
    assert_eq!(disk(59, 0), is("347 GB, na 0 h 59 min", Mood::Bad));
    let old = is("347 GB a 155 GB zo starých, na 20 h 5 min", Mood::Good);
    assert_eq!(disk(1205, 155), old);
    state.recorder.disk = None;
    let none = is("nahrávanie nebeží", Mood::Plain);
    assert_eq!(line(&state, "Miesto na nahrávky"), none);
}

#[test]
fn it_says_since_when_something_is_recorded() {
    let mut state = state();
    let program = |state: &State| line(state, "Nahrávanie programu");
    let cameras = |state: &State| line(state, "Nahrávanie kamier");
    assert_eq!(program(&state), is("nenahráva sa", Mood::Plain));
    let none = is("nenahráva sa žiadna", Mood::Plain);
    assert_eq!(cameras(&state), none);

    let since = |time: &str| Recording {
        active: true,
        since: Some(format!("2026-12-24T{time}:07+01:00")),
        ..Recording::default()
    };
    state.recording.active = true;
    assert_eq!(program(&state), is("začína sa", Mood::Plain));
    state.recording = since("09:58");
    assert_eq!(program(&state), is("od 09:58", Mood::Good));
    let late = Recording {
        active: true,
        ..Recording::default()
    };
    let recordings = [("cam4", late), ("cam2", since("10:05"))];
    state.camera_recordings = recordings.map(|(id, it)| (id.into(), it)).into();
    let both = is("Cam 2 od 10:05, Cam 4 sa začína", Mood::Good);
    assert_eq!(cameras(&state), both);

    // It does not begin at all.
    let alert = |source: Option<&str>| Alert {
        code: AlertCode::NotRecording,
        source: source.map(Into::into),
        text: "sa nenahráva".into(),
        reason: None,
    };
    state.alerts = vec![alert(Some("cam4"))];
    let not_all = is("Cam 2 od 10:05, Cam 4 sa nenahráva", Mood::Bad);
    assert_eq!(cameras(&state), not_all);
    assert_eq!(program(&state), is("od 09:58", Mood::Good));
    state.alerts = vec![alert(None)];
    assert_eq!(cameras(&state), both);
    state.recording.since = None;
    assert_eq!(program(&state), is("nenahráva sa", Mood::Bad));
}

#[test]
fn the_pages_and_the_ndi_sources_that_are_used_are_there() {
    let mut switcher = switcher();
    assert_eq!(guests(&switcher.state()), []);
    let mut settings = switcher.settings();
    for at in &mut settings.addresses {
        match at.id.as_str() {
            "bible" => at.address = "http://bible.example/".into(),
            "sp-program" => at.address = "SP-program".into(),
            _ => {}
        }
    }
    switcher.set_settings(settings).unwrap();
    switcher.set_signal(&"bible".into(), Signal::Ok).unwrap();
    let guests = guests(&switcher.state());
    let seen = guests.iter().map(|it| {
        let Line { label, value, mood } = &it.line;
        (
            it.id.as_str(),
            label.as_str(),
            value.as_str(),
            *mood,
            it.is_page,
        )
    });
    let expected = [
        ("bible", "Bible", "v poriadku", Mood::Good, true),
        (
            "sp-program",
            "SP-program",
            "ešte neprišlo nič",
            Mood::Bad,
            false,
        ),
    ];
    assert!(seen.eq(expected), "{guests:#?}");
}

#[test]
fn an_output_over_ndi_says_who_takes_it() {
    let mut state = state();
    let mut seen = |on, signal, receivers| {
        let output = state.ndi.get_mut("program").unwrap();
        (output.on, output.signal, output.receivers) = (on, signal, receivers);
        let sender = senders(&state).into_iter().find(|it| it.id == "program");
        let Sender { line, is_on, .. } = sender.unwrap();
        assert_eq!((line.label.as_str(), is_on), ("2ME PGM", on));
        (line.value, line.mood)
    };
    // The switch beside it says that it is off.
    assert_eq!(seen(false, Signal::Off, 0), is("", Mood::Plain));
    assert_eq!(
        seen(true, Signal::Off, 0),
        is("ešte sa nehlási", Mood::Plain)
    );
    assert_eq!(seen(true, Signal::Lost, 1), is("nejde von", Mood::Bad));
    for (count, words) in [
        (0, "nikto ho neberie"),
        (1, "berie ho 1 zariadenie"),
        (2, "berú ho 2 zariadenia"),
        (4, "berú ho 4 zariadenia"),
        (5, "berie ho 5 zariadení"),
    ] {
        assert_eq!(seen(true, Signal::Ok, count), is(words, Mood::Good));
    }
}

#[test]
fn a_screen_has_the_name_of_its_connector() {
    let screens = screens(&state());
    let expected = Screen {
        name: "HDMI-1".into(),
        show: Show::Program,
    };
    assert_eq!(screens, [expected]);
}

#[test]
fn every_mood_has_a_look() {
    let classes = [Mood::Good, Mood::Bad, Mood::Plain].map(Mood::class);
    assert_eq!(classes, ["good", "bad", "plain"]);
}
