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

fn add(scene: &str, source: &str) -> Command {
    Command::AddSceneItem(AddSceneItemArgs {
        scene: scene.into(),
        source: source.into(),
        on: None,
    })
}

/// The operator reads the list while somebody else cuts.
#[test]
fn the_open_scene_stays_until_another_one_is_picked_or_it_is_deleted() {
    let state = state();
    let mut rows = list(&state, &state.scenes);
    let [bible, cam7]: [SourceId; 2] = ["bible", "cam7"].map(SourceId::from);
    assert_eq!(open(&rows, None, None), Some(state.program.clone()));
    assert_eq!(open(&rows, None, Some(&cam7)), Some(cam7.clone()));
    assert_eq!(open(&rows, Some(&bible), Some(&cam7)), Some(bible.clone()));
    rows.retain(|row| row.id != bible);
    assert_eq!(open(&rows, Some(&bible), Some(&cam7)), Some(cam7));
    assert_eq!(open(&rows, Some(&bible), Some(&bible)), Some(state.program));
    rows.iter_mut().for_each(|row| row.place = None);
    assert_eq!(open(&rows, None, None), Some("cam1".into()));
    assert_eq!(open(&[], None, None), None);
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
            send(&mut switcher, add(scene, id.as_str()));
            let source = id;
            send(
                &mut switcher,
                Command::DeleteSceneItem(DeleteSceneItemArgs {
                    scene: scene.into(),
                    source,
                }),
            );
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
        assert!(new.change.new, "somebody else may add one at the same time");
        send(&mut switcher, Command::Source(new));
        let state = switcher.state();
        assert_eq!(kind_of(&state, &id.into()), Some(kind));
        assert!(is_deletable(&state, &id.into()));
    }
    send(&mut switcher, add("cam2", "ndi-1"));
    send(&mut switcher, add("moderatori", "ndi-1"));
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
    let send: Seen = |s| {
        let output = s.ndi.values_mut().next().unwrap();
        (output.name, output.show) = ("Čistá".into(), "bible".into());
    };
    let seen: [Seen; 4] = [
        send,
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
    send(&mut state);
    assert_eq!(sent(&state, &"bible".into()), ["Čistá"]);
    let words = |state: &State, id: &str| sent_words(state, &id.into());
    assert_eq!(
        words(&state, "bible").unwrap(),
        "Ukazuje ju výstup cez NDI: Čistá. Dovtedy sa nedá zmazať."
    );
    let mut other = state.clone();
    other.ndi.values_mut().next().unwrap().show = "moderatori".into();
    assert_eq!(words(&other, "bible"), None);
    assert_eq!(
        words(&other, "moderatori").unwrap(),
        "Ukazuje ju výstup cez NDI: Čistá.",
        "it is never deleted"
    );
    let text = "stránka · len vo svojej scéne · cez NDI: Čistá";
    assert_eq!(about(&state, &"bible".into()), text);
}

#[test]
fn the_list_of_sources_says_where_each_of_them_is() {
    let mut switcher = switcher();
    send(&mut switcher, add("cam2", "bible"));
    send(&mut switcher, add("moderatori", "bible"));
    let told = |switcher: &Switcher, id: &str| about(&switcher.state(), &id.into());
    let text = "stránka · v scénach: Cam 2, Moderatori";
    assert_eq!(told(&switcher, "bible"), text);
    assert_eq!(told(&switcher, "sp-program"), "NDI zdroj · v scénach: CG");
    assert_eq!(told(&switcher, "cam3"), "kamera · v scénach: Moderatori");
    assert_eq!(told(&switcher, "cam1"), "kamera · len vo svojej scéne");
    let new = new_source(&switcher.state(), SourceKind::Page);
    let id = new.source.clone();
    send(&mut switcher, Command::Source(new));
    let text = "stránka · v žiadnej scéne";
    assert_eq!(told(&switcher, id.as_str()), text);

    // It gets a scene, and then it has one.
    assert!(is_without_scene(&switcher.state(), &id));
    send(&mut switcher, Command::Scene(own_scene(&id)));
    let state = switcher.state();
    assert!(!is_without_scene(&state, &id));
    assert_eq!(said(&at(&state, id.as_str())), format!("{id} cg"));
    assert!(!is_without_scene(&state, &"nobody".into()));
}

#[test]
fn a_scene_is_full_when_vswitcher_takes_no_other_source() {
    let mut switcher = switcher();
    let all = [
        "bible",
        "camera-info",
        "ableset",
        "moderatori-page",
        "moderatori-ndi",
        "presenter",
        "sp-program",
    ];
    // Without CG there is room for six, with it for so many less as are in it.
    for (scene, room) in [("moderatori", 5), ("cam1", 4), ("cg", 3)] {
        let id = SourceId::from(scene);
        let mut added = 0;
        for source in all {
            let state = switcher.state();
            let items = at(&state, scene);
            if items.iter().any(|item| item.source.as_str() == source) {
                continue;
            }
            let is_taken = switcher.apply(add(scene, source), 1).is_ok();
            assert_eq!(
                is_taken,
                !is_full(&state, &id, &items),
                "{source} to {scene}"
            );
            added += usize::from(is_taken);
        }
        assert_eq!(added, room, "{scene}");
        if scene != "cg" {
            let empty = SceneArgs {
                scene: id,
                name: None,
                items: ["bible", "cg"].map(SceneItem::on).into(),
                new: false,
            };
            send(&mut switcher, Command::Scene(empty));
        }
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
    let item = |scene: &str, source: &str, on, step| {
        Command::SceneItem(SceneItemArgs {
            scene: scene.into(),
            source: source.into(),
            on,
            step,
        })
    };
    let take_out = |scene: &str, source: &str| {
        Command::DeleteSceneItem(DeleteSceneItemArgs {
            scene: scene.into(),
            source: source.into(),
        })
    };
    let off = Some(Switch::Set(false));
    for command in [
        item("moderatori", "cam3", off, None),
        item("cg", "presenter", Some(Switch::TOGGLE), None),
        item("moderatori", "cam3", None, Some(Step::Up)),
        item("moderatori", "cam3", None, Some(Step::Up)),
        item("cg", "presenter", off, Some(Step::Down)),
        add("moderatori", "bible"),
        add("moderatori", "bible"),
        add("cg", "bible"),
        take_out("moderatori", "moderatori-page"),
        take_out("cg", "sp-program"),
        // It is none of a scene.
        Command::Preview(PreviewArgs {
            source: "cam4".into(),
        }),
    ] {
        change(&mut scenes, &command);
        send(&mut switcher, command);
        assert_eq!(scenes, switcher.state().scenes);
    }
    assert_eq!(said(&scenes[&"moderatori".into()]), "-cam3 bible");
    assert_eq!(said(&scenes[&"cg".into()]), "-presenter -bible");
    let before = scenes.clone();
    change(&mut scenes, &take_out("nobody", "cam1"));
    assert_eq!(scenes, before);
}

#[test]
fn a_full_scene_says_what_can_still_be_added() {
    let words = |id: &str| full_words(&id.into());
    let full = "Cez seba leží najviac 6 stránok a NDI zdrojov aj s tými z CG.";
    assert_eq!(words("cg"), full);
    assert_eq!(words("cam1"), format!("{full} Pridať sa dá ešte kamera."));
}

#[test]
fn a_source_without_a_kind_has_no_dot_in_front_of_the_word() {
    assert_eq!(under_name("kamera", false), "kamera · upraviť");
    assert_eq!(under_name("kamera", true), "kamera · zavrieť");
    assert_eq!(under_name("", false), "upraviť");
}
