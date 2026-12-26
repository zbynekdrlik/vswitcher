use vs_api::*;
use vs_core::Switcher;
use vs_ui::scenes::*;

use crate::strih::{state, switcher};

fn at(state: &State, id: &str) -> Vec<SceneItem> {
    state.scenes[&id.into()].clone()
}

/// What is in it, from below. What is off has a minus.
fn said(items: &[SceneItem]) -> String {
    let word = |it: &SceneItem| format!("{}{}", if it.on { "" } else { "-" }, it.source);
    items.iter().map(word).collect::<Vec<_>>().join(" ")
}

fn send(switcher: &mut Switcher, command: Command) {
    switcher.apply(command, 1).unwrap();
}

#[test]
fn every_scene_is_in_the_list_and_cg_is_the_last_one() {
    let state = state();
    let rows = list(&state, &state.scenes);
    let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
    let expected = [
        "Cam 1",
        "Cam 2",
        "Cam 3",
        "Cam 4",
        "Cam 5",
        "Cam 6",
        "Cam 7",
        "Moderatori",
        "Bible",
        "Camera info",
        "Ableset",
        "CG",
    ];
    assert_eq!(names, expected);
    assert!(rows.iter().all(|row| row.count == 2));
    let place = |id: &SourceId| rows.iter().find(|row| row.id == *id).unwrap().place;
    assert_eq!(place(&state.program), Some(Place::Program));
    assert_eq!(place(&state.preview), Some(Place::Preview));
    assert_eq!(rows.iter().filter(|row| row.place.is_some()).count(), 2);
}

#[test]
fn the_highest_source_of_a_scene_is_on_the_top() {
    let mut state = state();
    let scene = state.scenes.get_mut(&"moderatori".into()).unwrap();
    scene[1].on = false;
    scene.push(SceneItem::on("cg"));
    let all = items(&state, &at(&state, "moderatori"));
    let all: Vec<_> = all
        .iter()
        .map(|it| (&*it.name, it.kind, it.is_on))
        .collect();
    let expected = [
        ("CG", "", true),
        ("Moderatori – stránka", "stránka", false),
        ("Cam 3", "kamera", true),
    ];
    assert_eq!(all, expected);
}

#[test]
fn a_source_goes_up_and_down_until_the_end() {
    let items = ["a", "b", "c"].map(SceneItem::on);
    let step = |id: &str, is_up| moved(&items, &id.into(), is_up).map(|items| said(&items));
    assert_eq!(step("a", true).unwrap(), "b a c");
    assert_eq!(step("b", true).unwrap(), "a c b");
    assert_eq!(step("c", true), None);
    assert_eq!(step("c", false).unwrap(), "a c b");
    assert_eq!(step("a", false), None);
    assert_eq!(step("d", true), None);
    assert_eq!(said(&without(&items, &"b".into())), "a c");
    let added = |scene: &str, id: &str| said(&with(&scene.into(), &items, &id.into()));
    assert_eq!(added("cam1", "d"), "a b c d");
    assert_eq!(added("cam1", "a"), "b c a", "it is there once");
    assert_eq!(
        added("cg", "d"),
        "a b c -d",
        "nothing gets on air by itself"
    );
}

#[test]
fn what_can_be_added_is_what_vswitcher_takes() {
    let mut switcher = switcher();
    let state = switcher.state();
    for scene in ["cam1", "moderatori", "cg"] {
        let all = free(&state, &scene.into(), &at(&state, scene));
        let is_there = |id: &str| all.iter().any(|(it, _)| it.as_str() == id);
        assert_eq!(is_there("cam2"), scene != "cg");
        assert_eq!(is_there("cg"), scene == "moderatori");
        assert!(is_there("bible") && !is_there("moderatori"));
        assert_eq!(is_there("presenter"), scene != "cg", "{scene}");
        for (id, _) in all {
            let items = with(&scene.into(), &at(&state, scene), &id);
            let scene = SceneArgs {
                scene: scene.into(),
                name: None,
                items,
            };
            send(&mut switcher, Command::Scene(scene));
        }
    }
    let names = free(&state, &"cam1".into(), &[]);
    let name = |id: &str| {
        names
            .iter()
            .find(|it| it.0.as_str() == id)
            .unwrap()
            .1
            .clone()
    };
    assert_eq!(name("cam1"), "Cam 1 (kamera)");
    assert_eq!(name("sp-program"), "SP-program (NDI zdroj)");
    assert_eq!(name("cg"), "CG");
}

#[test]
fn a_new_scene_and_a_copy_have_an_id_and_a_name_of_their_own() {
    let mut switcher = switcher();
    for (id, name) in [("scene-1", "Nová scéna"), ("scene-2", "Nová scéna 2")] {
        let new = new_scene(&switcher.state());
        assert_eq!((new.scene.as_str(), new.name.as_deref()), (id, Some(name)));
        send(&mut switcher, Command::Scene(new));
    }
    let state = switcher.state();
    let new = copy(&state, &"moderatori".into(), &at(&state, "moderatori"));
    assert_eq!(new.scene.as_str(), "scene-3");
    assert_eq!(new.name.as_deref(), Some("Moderatori – kópia"));
    assert_eq!(said(&new.items), "cam3 moderatori-page");
    send(&mut switcher, Command::Scene(new));
    let again = copy(&switcher.state(), &"moderatori".into(), &[]);
    assert_eq!(again.name.as_deref(), Some("Moderatori – kópia 2"));

    // A long name leaves room for what is added.
    let long = SourceArgs {
        source: "moderatori".into(),
        change: SourceChange {
            name: Some("á".repeat(64)),
            ..SourceChange::default()
        },
    };
    send(&mut switcher, Command::Source(long));
    for _ in 0..3 {
        let new = copy(&switcher.state(), &"moderatori".into(), &[]);
        send(&mut switcher, Command::Scene(new));
    }
}

#[test]
fn a_new_source_is_taken_and_can_be_deleted_until_it_is_used() {
    let mut switcher = switcher();
    for (kind, id, name) in [
        (SourceKind::Page, "page-1", "Nová stránka"),
        (SourceKind::Page, "page-2", "Nová stránka 2"),
        (SourceKind::Ndi, "ndi-1", "Nový NDI zdroj"),
    ] {
        let new = new_source(&switcher.state(), kind);
        assert_eq!(new.source.as_str(), id);
        assert_eq!(new.change.name.as_deref(), Some(name));
        send(&mut switcher, Command::Source(new));
        let state = switcher.state();
        assert_eq!(kind_of(&state, &id.into()), Some(kind));
        assert!(is_deletable(&state, &id.into()));
    }
    let items = with(&"cam2".into(), &[], &"ndi-1".into());
    let scene = |scene: &str| {
        Command::Scene(SceneArgs {
            scene: scene.into(),
            name: None,
            items: items.clone(),
        })
    };
    send(&mut switcher, scene("cam2"));
    send(&mut switcher, scene("moderatori"));
    let state = switcher.state();
    assert!(!is_deletable(&state, &"ndi-1".into()));
    assert_eq!(used(&state, &"ndi-1".into()), ["Cam 2", "Moderatori"]);
    assert_eq!(
        used(&state, &"bible".into()),
        [""; 0],
        "its own does not count"
    );
}

#[test]
fn what_is_always_there_or_seen_now_is_not_deleted() {
    let mut state = state();
    let source = |state: &State, id: &str| is_deletable(state, &id.into());
    let scene = |state: &State, id: &str| is_scene_deletable(state, &id.into());
    assert!(source(&state, "bible") && scene(&state, "bible"));
    for id in ["cam1", "moderatori", "cg", "nobody"] {
        assert!(!source(&state, id) && !scene(&state, id), "{id}");
    }
    assert!(!source(&state, "presenter"), "it is in CG");
    type Seen = fn(&mut State);
    let seen: [Seen; 3] = [
        |s| s.program = "bible".into(),
        |s| s.preview = "bible".into(),
        |s| s.transition.from = Some("bible".into()),
    ];
    let before = state.clone();
    for change in seen {
        change(&mut state);
        assert!(!source(&state, "bible") && !scene(&state, "bible"));
        state = before.clone();
    }
}

#[test]
fn what_was_written_of_a_source_is_there_afterwards() {
    let mut switcher = switcher();
    for (id, part, written, there) in [
        ("cam2", Part::Name, " Pódium ", "Pódium"),
        ("cam3", Part::Zoom, " 105 ", "105"),
        ("bible", Part::Zoom, "150", "150"),
        (
            "bible",
            Part::Address,
            " Http://bible.example/ ",
            "Http://bible.example/",
        ),
        ("bible", Part::Address, "", ""),
        // It has a name in the place of an address.
        ("sp-program", Part::Address, "SP", "SP"),
        ("moderatori", Part::Name, &"á".repeat(64), &"á".repeat(64)),
    ] {
        let id = id.into();
        let new = vs_ui::scenes::written(&switcher.state(), &id, part, written).unwrap();
        send(&mut switcher, Command::Source(new));
        assert_eq!(text(&switcher.state(), &id, part), there);
    }
    assert_eq!(text(&switcher.state(), &"nobody".into(), Part::Name), "");
}

#[test]
fn what_cannot_be_written_is_said() {
    const ZOOM: &str = "Veľkosť stránky je 25 až 500 %";
    const LARGE: &str = "Zväčšenie kamery je 100 až 200 %";
    const NAME: &str = "Názov má 1 až 64 znakov";
    const PAGE: &str = "Adresa stránky začína http:// alebo https://";
    let state = state();
    for (id, part, text, why) in [
        ("cam1", Part::Name, " ", NAME),
        ("cam1", Part::Name, &"á".repeat(65), NAME),
        ("cam1", Part::Zoom, "99", LARGE),
        ("cam1", Part::Zoom, "201", LARGE),
        ("bible", Part::Zoom, "24", ZOOM),
        ("bible", Part::Zoom, "501", ZOOM),
        ("bible", Part::Zoom, "1,5", ZOOM),
        ("bible", Part::Address, "bible.example", PAGE),
        ("bible", Part::Address, "ftp://bible.example", PAGE),
    ] {
        assert_eq!(written(&state, &id.into(), part, text), Err(why), "{text}");
    }
}

/// On a slow line the page shows its own changes until vswitcher has them.
#[test]
fn the_page_does_to_the_scenes_what_vswitcher_does() {
    let mut switcher = switcher();
    let mut scenes = switcher.state().scenes;
    let item = |scene: &str, source: &str, on| {
        Command::SceneItem(SceneItemArgs {
            scene: scene.into(),
            source: source.into(),
            on,
        })
    };
    let new = SceneArgs {
        name: Some("Hostia".into()),
        items: ["cam2", "cg"].map(SceneItem::on).into(),
        ..new_scene(&switcher.state())
    };
    for command in [
        item("moderatori", "cam3", Switch::Set(false)),
        item("cg", "presenter", Switch::TOGGLE),
        Command::Scene(new),
        item("scene-1", "cg", Switch::TOGGLE),
        // It is none of a scene.
        Command::Preview(PreviewArgs {
            source: "scene-1".into(),
        }),
    ] {
        change(&mut scenes, &command);
        send(&mut switcher, command);
        assert_eq!(scenes, switcher.state().scenes);
    }
    let before = scenes.clone();
    change(&mut scenes, &item("nobody", "cam1", Switch::TOGGLE));
    assert_eq!(scenes, before);
}
