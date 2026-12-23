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
        form.names[1].1 = " Pódium ".into();
        form.addresses[0].address = " http://bible.example/ ".into();
        form.addresses[0].zoom = Some(" 150".into());
        form.over = Some("sp-program".into());
        form.fade = "1,25".into();
        form.cg_fade = " 0.3 ".into();
        form.program_mbps = " 30 ".into();
        form.camera_mbps = "60".into();
        form.sound_delay_ms = "-12".into();
        form.ndi[0].name = " Kameramani ".into();
    });
    let new = new.unwrap();
    assert_eq!((new.names.len(), new.addresses.len()), (1, 1));
    let now = switcher.settings();
    assert_eq!((now.fade_ms, now.cg_fade_ms), (1250, 300));
    assert_eq!(now.names[1].name, "Pódium");
    assert_eq!(now.addresses[0].address, "http://bible.example/");
    assert_eq!(now.addresses[0].zoom, Some(150));
    assert_eq!(now.moderatori_over, Some("sp-program".into()));
    let numbers = (now.program_mbps, now.camera_mbps, now.sound_delay_ms);
    assert_eq!(numbers, (Some(30), Some(60), Some(-12)));
    assert_eq!(now.ndi.unwrap()[0].name, "Kameramani");
    // It is read as it is written.
    let read = Form::of(&switcher.settings());
    assert_eq!(read.fade, "1,25");
    let numbers = [read.program_mbps, read.camera_mbps, read.sound_delay_ms];
    assert_eq!(numbers, ["30", "60", "-12"]);
}

#[test]
fn what_is_no_number_is_said_and_nothing_is_sent() {
    type Write = fn(&mut Form);
    let cases: [(Write, &str); 8] = [
        (
            |form| form.fade = "pol".into(),
            "Prelínačka trvá 0 až 10 sekúnd",
        ),
        (
            |form| form.fade = "-1".into(),
            "Prelínačka trvá 0 až 10 sekúnd",
        ),
        (
            |form| form.cg_fade = "10,1".into(),
            "Prelínačka trvá 0 až 10 sekúnd",
        ),
        (
            |form| form.cg_fade = "".into(),
            "Prelínačka trvá 0 až 10 sekúnd",
        ),
        (
            |form| form.program_mbps = "-3".into(),
            "Nahrávka má 1 až 120 Mb/s",
        ),
        (
            |form| form.camera_mbps = "".into(),
            "Nahrávka má 1 až 120 Mb/s",
        ),
        (
            |form| form.sound_delay_ms = "3 s".into(),
            "Oneskorenie zvuku je -500 až 1000 ms",
        ),
        (
            |form| form.addresses[0].zoom = Some("1,5".into()),
            "Veľkosť stránky je celé číslo v percentách",
        ),
    ];
    for (write, why) in cases {
        assert_eq!(send(write).0, Err(why));
    }
    let (longest, switcher) = send(|form| form.fade = "10".into());
    assert!(longest.is_ok());
    assert_eq!(switcher.settings().fade_ms, MAX_FADE_MS);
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
    now.names[1].1 = "Pódium".into();
    now.ndi.push(new_output(&now.ndi));
    let new = now.changes(&before, &switcher.state()).unwrap();
    switcher.set_settings(new).unwrap();
    let state = switcher.state();
    assert_eq!(state.fades.sources_ms, 900);
    let names = [&state.sources[0].name, &state.sources[1].name];
    assert_eq!(names, ["Ľavá", "Pódium"]);
    assert_eq!(state.recorder.program_mbps, 40);
    let on: Vec<_> = state.ndi.iter().filter(|it| it.1.on).collect();
    assert!(on.len() == 1 && on[0].0 == "program", "{on:?}");
    assert_eq!(state.ndi.len(), 6);
}

#[test]
fn a_new_output_has_a_name_of_its_own() {
    let mut all = Vec::new();
    for n in 1..=3 {
        let new = new_output(&all);
        assert_eq!(new.id, format!("output-{n}"));
        assert_eq!(new.name, format!("Výstup {n}"));
        assert_eq!((new.show.as_str(), new.on), ("program", false));
        all.push(new);
    }
    // One was given another name, and another one has the name of the one that is gone.
    all.remove(0);
    all[0].name = "Výstup 1".into();
    assert_eq!(new_output(&all).id, "output-4");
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
