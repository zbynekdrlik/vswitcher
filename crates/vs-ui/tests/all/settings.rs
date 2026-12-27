use vs_api::*;
use vs_core::Switcher;
use vs_ui::settings::*;

use crate::strih::{ids, switcher};

/// What is sent after `write` was written, and the vswitcher that takes it.
fn send(write: impl FnOnce(&mut Form)) -> (Result<Settings, &'static str>, Switcher) {
    let mut switcher = switcher();
    let before = Form::of(&switcher.settings());
    let mut now = before.clone();
    write(&mut now);
    let new = now.changes(&before, &switcher.state());
    if let Ok(new) = &new {
        switcher.set_settings(new.clone()).unwrap();
    }
    (new, switcher)
}

#[test]
fn what_was_not_written_is_not_sent() {
    let (new, switcher) = send(|_| {});
    let expected = Settings {
        buttons: None,
        ..of_buttons(&switcher.state(), Vec::new())
    };
    assert_eq!(new, Ok(expected));
}

#[test]
fn what_was_written_is_there_afterwards() {
    let (new, switcher) = send(|form| {
        form.fade = "1,25".into();
        form.cg_fade = " 0.3 ".into();
        form.program_mbps = " 30 ".into();
        form.camera_mbps = "60".into();
        form.record(&"cam2".into(), true);
        form.record(&"cam3".into(), true);
        form.record(&"cam2".into(), false);
        form.record(&"cam3".into(), true);
        form.record(&"cam5".into(), true);
        form.sound_delay_ms = "-12".into();
        form.ndi[0].name = " Kameramani ".into();
    });
    assert!(new.is_ok());
    let now = switcher.settings();
    assert_eq!((now.fade_ms, now.cg_fade_ms), (1250, 300));
    let numbers = (now.program_mbps, now.camera_mbps, now.sound_delay_ms);
    assert_eq!(numbers, (Some(30), Some(60), Some(-12)));
    assert_eq!(now.record_with_program, Some(ids(&["cam3", "cam5"])));
    assert_eq!(now.ndi.unwrap()[0].name, "Kameramani");
    // It is read as it is written.
    let read = Form::of(&switcher.settings());
    assert_eq!(read.fade, "1,25");
    let numbers = [read.program_mbps, read.camera_mbps, read.sound_delay_ms];
    assert_eq!(numbers, ["30", "60", "-12"]);
    assert_eq!(read.recorded, ids(&["cam3", "cam5"]));
}

#[test]
fn what_cannot_be_set_is_said_and_nothing_is_sent() {
    type Write = fn(&mut Form);
    const FADE: &str = "Prelínačka trvá 0 až 10 sekúnd";
    const MBPS: &str = "Nahrávka má 1 až 120 Mb/s";
    const DELAY: &str = "Oneskorenie zvuku je -500 až 1000 ms";
    const NDI: &str = "Výstup cez NDI má meno z 1 až 64 znakov";
    const TWICE: &str = "Dva výstupy cez NDI majú rovnaké meno";
    let cases: [(Write, &str); 12] = [
        (|form| form.fade = "pol".into(), FADE),
        (|form| form.fade = "-1".into(), FADE),
        (|form| form.cg_fade = "10,1".into(), FADE),
        (|form| form.cg_fade = "".into(), FADE),
        (|form| form.program_mbps = "0".into(), MBPS),
        (|form| form.program_mbps = "121".into(), MBPS),
        (|form| form.camera_mbps = "".into(), MBPS),
        (|form| form.sound_delay_ms = "3 s".into(), DELAY),
        (|form| form.sound_delay_ms = "1001".into(), DELAY),
        (|form| form.ndi[0].name = "".into(), NDI),
        (|form| form.ndi[0].name = "á".repeat(65), NDI),
        (
            |form| form.ndi[0].name = format!(" {} ", form.ndi[1].name),
            TWICE,
        ),
    ];
    for (write, why) in cases {
        assert_eq!(send(write).0, Err(why));
    }
    let highest: [Write; 4] = [
        |form| form.fade = "10".into(),
        |form| form.program_mbps = "120".into(),
        |form| form.sound_delay_ms = "-500".into(),
        |form| form.ndi[0].name = "á".repeat(64),
    ];
    for write in highest {
        assert!(send(write).0.is_ok());
    }
}

#[test]
fn the_stream_is_a_source_with_the_address_of_its_status() {
    const STATUS: &str = "http://stream.example:8910/api/status";
    let mut switcher = switcher();
    let before = Form::of(&switcher.settings());
    assert_eq!((&before.stream, before.stream_status.as_str()), (&None, ""));
    // What is sent when these are written.
    let mut write = |source: Option<&str>, status: &str| {
        let before = Form::of(&switcher.settings());
        let now = Form {
            stream: source.map(SourceId::from),
            stream_status: status.into(),
            ..before.clone()
        };
        let new = now.changes(&before, &switcher.state())?;
        switcher.set_settings(new.clone()).unwrap();
        let read = Form::of(&switcher.settings());
        Ok::<_, &str>((new.stream, read.stream, read.stream_status))
    };
    let set = |source: &str, status: &str| {
        let setting = StreamSetting {
            source: source.into(),
            status: status.into(),
        };
        let sent = Some(Some(setting));
        Ok((sent, Some(source.into()), status.to_string()))
    };
    assert_eq!(write(None, ""), Ok((None, None, String::new())));
    let first = write(Some("sp-program"), &format!(" {STATUS} "));
    assert_eq!(first, set("sp-program", STATUS));
    let same = Ok((None, Some("sp-program".into()), STATUS.into()));
    assert_eq!(write(Some("sp-program"), STATUS), same);
    assert_eq!(write(Some("cam7"), STATUS), set("cam7", STATUS));
    let other = "http://other.example/";
    assert_eq!(write(Some("cam7"), other), set("cam7", other));

    const ADDRESS: &str = "Adresa stavu streamu začína http://";
    for wrong in ["", "stream.example", "https://stream.example/"] {
        assert_eq!(write(Some("cam7"), wrong), Err(ADDRESS), "{wrong}");
    }
    // Without a source it is gone, and its address too.
    let gone = Ok((Some(None), None, String::new()));
    assert_eq!(write(None, other), gone);
    const SOURCE: &str = "K adrese streamu treba vybrať aj zdroj";
    assert_eq!(write(None, STATUS), Err(SOURCE));
    assert_eq!(write(None, "  "), Ok((None, None, String::new())));
}

#[test]
fn a_new_address_belongs_to_the_stream_that_somebody_else_has_set() {
    let mut switcher = switcher();
    let mut set = |source: Option<&str>| {
        let setting = |source: &str| StreamSetting {
            source: source.into(),
            status: "http://stream.example/".into(),
        };
        let mut settings = switcher.settings();
        settings.stream = Some(source.map(setting));
        switcher.set_settings(settings).unwrap();
        (Form::of(&switcher.settings()), switcher.state())
    };
    let (before, _) = set(Some("sp-program"));
    let address = Form {
        stream_status: "http://other.example/".into(),
        ..before.clone()
    };
    let source = Form {
        stream: Some("cam1".into()),
        ..before.clone()
    };
    let sent = |form: &Form, state: &State| {
        let stream = form.changes(&before, state)?.stream.unwrap().unwrap();
        Ok::<_, &str>((stream.source.0, stream.status))
    };
    let (_, state) = set(Some("cam7"));
    let kept = ("cam7".into(), "http://other.example/".into());
    assert_eq!(sent(&address, &state), Ok(kept));
    let own = ("cam1".into(), "http://stream.example/".into());
    assert_eq!(sent(&source, &state), Ok(own.clone()));

    // What somebody took away does not come back with an address, only when it is chosen.
    let (_, state) = set(None);
    const GONE: &str = "Stream medzitým niekto zrušil. Zahoďte zmeny a nastavte ho znova.";
    assert_eq!(sent(&address, &state), Err(GONE));
    assert_eq!(sent(&source, &state), Ok(own));
}

#[test]
fn every_source_can_be_the_stream() {
    let state = switcher().state();
    let all = sources(&state);
    assert_eq!(all.len(), state.sources.len());
    assert_eq!(all[0], ("cam1".into(), "Cam 1".into()));
}

#[test]
fn a_change_made_by_somebody_else_meanwhile_stays() {
    let mut switcher = switcher();
    let before = Form::of(&switcher.settings());
    let mut others = switcher.settings();
    others.fade_ms = 900;
    others.names[0].name = "Ľavá".into();
    others.program_mbps = Some(40);
    switcher.set_settings(others).unwrap();
    let on = Command::Ndi(NdiArgs {
        output: "program".into(),
        on: Switch::Set(true),
    });
    switcher.apply(on, 1).unwrap();

    let mut now = before.clone();
    now.camera_mbps = "60".into();
    now.ndi.push(new_output(&now, &before));
    let new = now.changes(&before, &switcher.state()).unwrap();
    switcher.set_settings(new).unwrap();
    let state = switcher.state();
    assert_eq!(state.fades.sources_ms, 900);
    assert_eq!(state.sources[0].name, "Ľavá");
    let recorder = &state.recorder;
    assert_eq!((recorder.program_mbps, recorder.camera_mbps), (40, 60));
    let on: Vec<_> = state.ndi.iter().filter(|it| it.1.on).collect();
    assert!(on.len() == 1 && on[0].0 == "program", "{on:?}");
    assert_eq!(state.ndi.len(), 6);
}

#[test]
fn the_cameras_that_somebody_else_has_chosen_stay() {
    let mut switcher = switcher();
    let mut set = |cameras: &[&str]| {
        let mut settings = switcher.settings();
        settings.record_with_program = Some(ids(cameras));
        switcher.set_settings(settings).unwrap();
        (Form::of(&switcher.settings()), switcher.state())
    };
    let (before, _) = set(&["cam1", "cam2", "cam3"]);
    let (_, state) = set(&["cam3", "cam2", "cam5"]);
    let changed = |change: &[(&str, bool)]| {
        let mut now = before.clone();
        for (camera, is_on) in change {
            now.record(&(*camera).into(), *is_on);
        }
        now.changes(&before, &state).unwrap().record_with_program
    };
    assert_eq!(changed(&[]), None);
    let both = changed(&[("cam2", false), ("cam6", true)]);
    assert_eq!(both, Some(ids(&["cam3", "cam5", "cam6"])));
    // The other one had the same thought.
    let same = changed(&[("cam5", true), ("cam1", false)]);
    assert_eq!(same, Some(ids(&["cam3", "cam2", "cam5"])));
}

#[test]
fn the_outputs_of_somebody_else_stay() {
    let output = |id: &str, name: &str, on: bool| NdiSetting {
        id: id.into(),
        name: name.into(),
        show: "program".into(),
        on,
    };
    let mut switcher = switcher();
    let set = |switcher: &mut Switcher, ndi: Vec<NdiSetting>| {
        let settings = Settings {
            ndi: Some(ndi),
            ..switcher.settings()
        };
        switcher.set_settings(settings).unwrap();
    };
    set(
        &mut switcher,
        ["a", "b", "c", "d"].map(|id| output(id, id, true)).into(),
    );
    let before = Form::of(&switcher.settings());

    // Meanwhile somebody renames `a` and turns it off, deletes `c` and adds two.
    let others = vec![
        output("a", "A", false),
        output("b", "b", true),
        output("d", "d", true),
        output("output-1", "Projektor", true),
        output("output-2", "x", false),
    ];
    set(&mut switcher, others);

    let mut now = before.clone();
    now.ndi[1].show = "cam3".into();
    now.ndi[2].name = "C".into();
    now.ndi.remove(3);
    now.ndi.push(new_output(&now, &before));
    let new = now.changes(&before, &switcher.state()).unwrap();
    switcher.set_settings(new).unwrap();
    let all = switcher.settings().ndi.unwrap().into_iter();
    let all: Vec<_> = all
        .map(|it| format!("{} {} {} {}", it.id, it.name, it.show, it.on))
        .collect();
    let expected = [
        "a A program false",
        "b b cam3 true",
        // It was deleted, and here it was changed.
        "c C program false",
        "output-1 Projektor program true",
        "output-2 x program false",
        "output-3 Výstup 1 program false",
    ];
    assert_eq!(all, expected);
}

#[test]
fn each_new_output_has_an_id_of_its_own() {
    let mut switcher = switcher();
    let before = Form::of(&switcher.settings());
    // Meanwhile somebody else adds one.
    let mut others = switcher.settings();
    others
        .ndi
        .get_or_insert_default()
        .push(new_output(&Form::default(), &before));
    switcher.set_settings(others).unwrap();
    let mut now = before.clone();
    for name in ["Foyer", "Balkón"] {
        let new = new_output(&now, &before);
        now.ndi.push(NdiSetting {
            name: name.into(),
            ..new
        });
    }
    let new = now.changes(&before, &switcher.state()).unwrap();
    switcher.set_settings(new).unwrap();
    let all = switcher.settings().ndi.unwrap().into_iter();
    let all: Vec<_> = all.map(|it| (it.id, it.name)).collect();
    let expected = [
        ("output-1", "Výstup 1"),
        ("output-2", "Foyer"),
        ("output-3", "Balkón"),
    ];
    let expected = expected.map(|(id, name)| (id.to_string(), name.to_string()));
    assert!(expected.iter().all(|it| all.contains(it)), "{all:?}");
}

#[test]
fn only_what_was_written_about_a_thing_is_sent_and_the_rest_is_as_somebody_else_has_set_it() {
    let mut switcher = switcher();
    let mut others = switcher.settings();
    let before = Form::of(&switcher.settings());
    let ndi = others.ndi.as_mut().unwrap();
    ndi[0].show = "cam3".into();
    ndi[1].name = "Pódium".into();
    switcher.set_settings(others).unwrap();

    let mut now = before.clone();
    now.ndi[0].name = "Kameramani".into();
    now.ndi[1].show = "cam2".into();
    let new = now.changes(&before, &switcher.state()).unwrap();
    switcher.set_settings(new).unwrap();
    let ndi = switcher.settings().ndi.unwrap();
    let outputs: Vec<_> = ndi.iter().map(|it| (&*it.name, it.show.as_str())).collect();
    assert_eq!(outputs[..2], [("Kameramani", "cam3"), ("Pódium", "cam2")]);
}

#[test]
fn a_new_output_is_none_of_those_that_were_there() {
    let mut now = Form::default();
    for n in 1..=3 {
        let new = new_output(&now, &Form::default());
        assert_eq!(new.id, format!("output-{n}"));
        assert_eq!(new.name, format!("Výstup {n}"));
        assert_eq!((new.show.as_str(), new.on), ("program", false));
        now.ndi.push(new);
    }
    let before = now.clone();
    // One was deleted, and another one was given its name.
    now.ndi.remove(0);
    now.ndi[0].name = "Výstup 1".into();
    let new = new_output(&now, &before);
    assert_eq!(
        (new.id.as_str(), new.name.as_str()),
        ("output-4", "Výstup 2")
    );
}

#[test]
fn the_order_of_the_buttons_changes_nothing_else() {
    let mut switcher = switcher();
    let before = switcher.settings();
    let new = of_buttons(&switcher.state(), ids(&["cam2", "bible"]));
    switcher.set_settings(new).unwrap();
    let expected = Settings {
        buttons: Some(ids(&["cam2", "bible"])),
        ..before
    };
    assert_eq!(switcher.settings(), expected);
}
