//! The scenes and the sources in them, as people put them together.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use vs_api::*;
use vs_core::*;

use crate::switcher::{look, send, setup, switcher, try_send};

/// What is in a scene, from below. What is off has a minus.
fn items(m: &Switcher, scene: &str) -> Vec<String> {
    let state = m.state();
    let items = state.scenes.get(&scene.into()).into_iter().flatten();
    let word = |item: &SceneItem| match item.on {
        true => item.source.to_string(),
        false => format!("-{}", item.source),
    };
    items.map(word).collect()
}

/// The same way it is said to vswitcher.
fn scene(id: &str, items: &[&str]) -> Value {
    let item = |word: &&str| match word.strip_prefix('-') {
        Some(id) => json!({"source": id, "on": false}),
        None => json!({"source": word, "on": true}),
    };
    json!({"scene": id, "items": items.iter().map(item).collect::<Vec<_>>()})
}

fn named(mut scene: Value, name: &str) -> Value {
    scene["name"] = name.into();
    scene
}

fn put(m: &mut Switcher, id: &str, items: &[&str]) {
    let done = send(m, 1, "scene", scene(id, items));
    assert_eq!(done.effects, [Effect::Store]);
}

fn cut(m: &mut Switcher, frame: u64, id: &str) -> Applied {
    send(m, frame, "program", json!({"source": id, "kind": "cut"}))
}

fn turn(m: &mut Switcher, frame: u64, id: &str, source: &str, on: Value) -> Applied {
    let args = json!({"scene": id, "source": source, "on": on});
    send(m, frame, "scene-item", args)
}

fn why(result: Result<Applied, CommandError>) -> (ErrorCode, String) {
    let failed = Failed::from(result.unwrap_err());
    (failed.error.code, failed.error.message)
}

fn add_page(m: &mut Switcher, id: &str) {
    let args = json!({"source": id, "kind": "page", "name": id});
    send(m, 1, "source", args);
}

#[test]
fn at_the_start_the_scenes_are_as_they_always_were() {
    let m = switcher();
    let state = m.state();
    for n in 1..=7 {
        let id = format!("cam{n}");
        assert_eq!(items(&m, &id), [&id, "cg"]);
    }
    for id in ["bible", "camera-info", "ableset"] {
        assert_eq!(items(&m, id), [id, "cg"]);
    }
    assert_eq!(items(&m, "moderatori"), ["cam3", "moderatori-page"]);
    assert_eq!(items(&m, "cg"), ["-sp-program", "-presenter"]);
    assert_eq!(state.scenes.len(), 7 + 3 + 2, "the others have none");
}

#[test]
fn a_source_in_a_scene_is_switched_off_and_on() {
    let mut m = switcher();
    cut(&mut m, 1, "moderatori");
    let seen = |m: &Switcher| {
        let program = m.on_air().program;
        let (camera, over) = look(&program);
        (camera.map(str::to_owned), over.len())
    };
    assert_eq!(seen(&m), (Some("cam3".into()), 1));
    let done = turn(&mut m, 2, "moderatori", "moderatori-page", json!("toggle"));
    assert_eq!(done.effects, [Effect::Store]);
    let set = done.change.unwrap().set;
    assert_eq!(set.keys().collect::<Vec<_>>(), ["moderatori", "scenes"]);
    assert_eq!(seen(&m), (Some("cam3".into()), 0));
    assert_eq!(items(&m, "moderatori"), ["cam3", "-moderatori-page"]);
    assert_eq!(m.state().moderatori.over, None);
    // Whoever sets it by its name later still finds it.
    let over = m.settings().moderatori_over;
    assert_eq!(over, Some("moderatori-page".into()));

    turn(&mut m, 3, "moderatori", "cam3", json!(false));
    assert_eq!(seen(&m), (None, 0));
    assert!(m.state().tally.program.is_empty(), "no camera is seen");
    turn(&mut m, 4, "moderatori", "cam3", json!("toggle"));
    turn(&mut m, 5, "moderatori", "moderatori-page", json!(true));
    assert_eq!(seen(&m), (Some("cam3".into()), 1));

    let wrong = |m: &mut Switcher, id: &str, source: &str| {
        let args = json!({"scene": id, "source": source, "on": true});
        why(try_send(m, 6, "scene-item", args)).0
    };
    assert_eq!(wrong(&mut m, "moderatori", "cam1"), ErrorCode::NotFound);
    assert_eq!(wrong(&mut m, "presenter", "presenter"), ErrorCode::NotFound);
}

#[test]
fn a_camera_covers_what_is_under_it() {
    let mut m = switcher();
    put(&mut m, "cam1", &["bible", "cam1", "ableset", "cg"]);
    let of = |m: &Switcher| Look::of(&"cam1".into(), &m.state()).unwrap();
    assert_eq!(look(&of(&m)), (Some("cam1"), vec![("ableset", 100)]));
    // Another camera on the top, and nothing is left of the first one.
    put(&mut m, "cam1", &["cam1", "ableset", "cam2"]);
    assert_eq!(look(&of(&m)), (Some("cam2"), vec![]));
    let args = json!({"source": "cam1"});
    send(&mut m, 2, "preview", args);
    assert_eq!(m.state().tally.preview, ["cam2".into()]);
    put(&mut m, "cam1", &["cam1", "ableset", "-cam2"]);
    assert_eq!(look(&of(&m)), (Some("cam1"), vec![("ableset", 100)]));
    put(&mut m, "cam1", &[]);
    assert_eq!(look(&of(&m)), (None, vec![]));
}

#[test]
fn cg_is_seen_where_it_lies_in_the_scene() {
    let mut m = switcher();
    let on = json!({"layer": "presenter", "on": true, "fadeMs": 0});
    send(&mut m, 1, "cg", on);
    put(&mut m, "cam1", &["cam1", "cg", "bible"]);
    cut(&mut m, 2, "cam1");
    let program = m.on_air().program;
    let over = vec![("presenter", 100), ("bible", 100)];
    assert_eq!(look(&program), (Some("cam1"), over));
    put(&mut m, "cam1", &["cam1", "-cg", "bible"]);
    let program = m.on_air().program;
    assert_eq!(look(&program), (Some("cam1"), vec![("bible", 100)]));
    put(&mut m, "moderatori", &["cam3", "cg"]);
    cut(&mut m, 3, "moderatori");
    let program = m.on_air().program;
    assert_eq!(look(&program), (Some("cam3"), vec![("presenter", 100)]));
}

/// Whoever has only the state sees the program as it is mixed.
#[test]
fn what_is_in_the_program_can_be_read_from_the_state() {
    let mut m = switcher();
    let seen = |m: &Switcher| Look::of_program(&m.state());
    let camera = |id: &str| Some(SourceId::from(id));
    assert_eq!(look(&seen(&m)), (Some("cam5"), vec![]));
    send(&mut m, 1, "cg", json!({"layer": "presenter", "on": true}));
    assert_eq!(seen(&m).over, [Over::full("presenter".into())]);
    put(&mut m, "moderatori", &["cam3", "bible", "-cam4", "cg"]);
    cut(&mut m, 2, "moderatori");
    let now = seen(&m);
    assert_eq!(now.camera, camera("cam3"));
    let over = ["bible", "presenter"].map(|id| Over::full(id.into()));
    assert_eq!(now.over, over);
}

#[test]
fn the_sources_of_cg_can_be_others() {
    let mut m = switcher();
    let on = |layer: &str| json!({"layer": layer, "on": true, "fadeMs": 0});
    send(&mut m, 1, "cg", on("presenter"));
    // 500 ms are 15 frames.
    put(&mut m, "cg", &["presenter", "bible", "-ableset"]);
    let phase = |m: &Switcher, id: &str| m.state().cg.get(&id.into()).map(|cg| cg.state);
    assert_eq!(phase(&m, "presenter"), Some(CgPhase::On), "it stayed");
    assert_eq!(phase(&m, "bible"), Some(CgPhase::FadingIn));
    assert_eq!(phase(&m, "ableset"), Some(CgPhase::Off));
    assert_eq!(phase(&m, "sp-program"), None);
    let program = m.on_air().program;
    assert_eq!(look(&program), (Some("cam5"), vec![("presenter", 100)]));
    m.step(16);
    let program = m.on_air().program;
    let over = vec![("presenter", 100), ("bible", 100)];
    assert_eq!(look(&program), (Some("cam5"), over));
    send(&mut m, 17, "cg", on("ableset"));
    assert_eq!(items(&m, "cg"), ["presenter", "bible", "ableset"]);
    assert_eq!(phase(&m, "ableset"), Some(CgPhase::On));
    let gone = why(try_send(&mut m, 18, "cg", on("sp-program")));
    assert_eq!(gone.0, ErrorCode::NotFound);
    // Its switch in the scene is the one on the Stream Deck.
    turn(&mut m, 19, "cg", "presenter", json!("toggle"));
    assert_eq!(phase(&m, "presenter"), Some(CgPhase::FadingOut));
}

#[test]
fn a_scene_is_added_and_deleted() {
    let mut m = switcher();
    let new = scene("guests", &["cam2", "bible"]);
    let nameless = why(try_send(&mut m, 1, "scene", new.clone()));
    assert_eq!(nameless.0, ErrorCode::BadRequest);
    send(&mut m, 1, "scene", named(new, "Hostia"));
    let of = |m: &Switcher, id: &str| {
        let mut sources = m.state().sources.into_iter();
        sources.find(|s| s.id.as_str() == id)
    };
    let source = of(&m, "guests").unwrap();
    assert_eq!(source.kind, SourceKind::Composition);
    assert_eq!(
        (source.name.as_str(), source.signal),
        ("Hostia", Signal::Ok)
    );
    assert_eq!(items(&m, "guests"), ["cam2", "bible"]);

    // It is cut, shown and has a button like any other.
    let mut settings = m.settings();
    settings.buttons = Some(vec!["cam1".into(), "guests".into()]);
    m.set_settings(settings).unwrap();
    let field = json!({"view": "crew", "area": 0, "field": 0, "source": "guests"});
    send(&mut m, 2, "field", field);
    cut(&mut m, 3, "guests");
    assert_eq!(m.state().tally.program, ["cam2".into()]);
    let delete = |m: &mut Switcher, id: &str| try_send(m, 4, "delete-scene", json!({"scene": id}));
    let on_air = (
        ErrorCode::InUse,
        "'guests' is in program or in preview".to_owned(),
    );
    assert_eq!(why(delete(&mut m, "guests")), on_air);
    cut(&mut m, 5, "cam1");
    assert_eq!(why(delete(&mut m, "guests")), on_air, "it is in preview");
    send(&mut m, 6, "preview", json!({"source": "cam2"}));

    send(&mut m, 7, "scene", named(scene("guests", &["cam4"]), "Iní"));
    assert_eq!(of(&m, "guests").unwrap().name, "Iní");
    put(&mut m, "guests", &["cam3"]);
    assert_eq!(of(&m, "guests").unwrap().name, "Iní", "left out, it stays");
    let done = delete(&mut m, "guests").unwrap();
    assert_eq!(done.effects, [Effect::Store]);
    let state = m.state();
    assert!(of(&m, "guests").is_none() && !state.scenes.contains_key(&"guests".into()));
    assert_eq!(state.buttons, ["cam1".into()]);
    assert_eq!(state.views[&ViewId::Crew].areas[0].fields[0].source, None);
    assert_eq!(why(delete(&mut m, "guests")).0, ErrorCode::NotFound);

    // A page goes on without its scene, and looks as it did.
    delete(&mut m, "bible").unwrap();
    assert!(of(&m, "bible").is_some());
    cut(&mut m, 8, "bible");
    let program = m.on_air().program;
    assert_eq!(look(&program), (None, vec![("bible", 100)]));
    for id in ["cam1", "moderatori", "cg"] {
        assert_eq!(why(delete(&mut m, id)).0, ErrorCode::BadRequest, "{id}");
    }
}

#[test]
fn a_scene_that_fades_away_is_not_deleted() {
    let mut m = switcher();
    send(
        &mut m,
        1,
        "scene",
        named(scene("guests", &["cam2"]), "Hostia"),
    );
    cut(&mut m, 2, "guests");
    let fade = json!({"source": "cam1", "kind": "fade", "durationMs": 200});
    send(&mut m, 3, "program", fade);
    send(&mut m, 4, "preview", json!({"source": "cam3"}));
    let delete = json!({"scene": "guests"});
    let early = why(try_send(&mut m, 5, "delete-scene", delete.clone()));
    assert_eq!(early.0, ErrorCode::InUse);
    send(&mut m, 9, "delete-scene", delete);
}

#[test]
fn what_cannot_be_in_a_scene_is_refused() {
    let mut m = switcher();
    for id in ["bible-2", "clock", "third"] {
        add_page(&mut m, id);
    }
    let before = m.state();
    let mut refused = |id: &str, items: &[&str]| {
        let (code, _) = why(try_send(
            &mut m,
            1,
            "scene",
            named(scene(id, items), "Meno"),
        ));
        code
    };
    use ErrorCode::*;
    assert_eq!(refused("cam1", &["cam9"]), UnknownSource);
    assert_eq!(refused("cam1", &["cam1", "cam1"]), BadRequest);
    assert_eq!(refused("cam1", &["moderatori"]), WrongKind);
    assert_eq!(refused("cam1", &["program"]), UnknownSource);
    for id in ["Hostia", "a b", "", "program", "preview", "crew", "status"] {
        assert_eq!(refused(id, &["cam1"]), BadRequest, "{id}");
    }
    // Four pages and the two sources of CG are all that fit.
    let five = ["cam1", "bible", "ableset", "bible-2", "clock", "third"];
    assert_eq!(refused("cam1", &[&five[..], &["cg"]].concat()), Full);
    assert_eq!(refused("cg", &["presenter"]), BadRequest, "it has no name");
    let mut refused = |items: &[&str]| why(try_send(&mut m, 1, "scene", scene("cg", items))).0;
    assert_eq!(refused(&["cam1"]), WrongKind);
    assert_eq!(refused(&["cg"]), UnknownSource);
    assert_eq!(refused(&["moderatori"]), WrongKind);
    assert_eq!(m.state(), before);

    put(&mut m, "cam1", &five);
    let four = [&five[..5], &["cg"]].concat();
    put(&mut m, "cam1", &four);
    let cg = why(try_send(
        &mut m,
        1,
        "scene",
        scene("cg", &["presenter", "sp-program", "third"]),
    ));
    assert_eq!(cg.0, Full, "too many over camera 1");
    put(&mut m, "cam1", &["cam1", "bible", "cg"]);
    let most = ["presenter", "sp-program", "third", "clock", "bible-2"];
    put(&mut m, "cg", &most);
    let more = [&most[..], &["ableset"]].concat();
    put(&mut m, "cam1", &["cam1"]);
    let own = why(try_send(&mut m, 1, "scene", scene("cg", &more)));
    assert_eq!(own.0, Full, "a page without a scene has CG over it");
}

#[test]
fn a_source_is_added_changed_and_deleted() {
    let mut m = switcher();
    let clock = json!({
        "source": "clock", "kind": "page", "name": "Hodiny", "address": "http://clock/", "zoom": 150
    });
    let done = send(&mut m, 1, "source", clock);
    assert_eq!(done.effects, [Effect::Store]);
    let resolume = json!({"source": "resolume", "kind": "ndi", "name": "R", "transparent": false});
    send(&mut m, 1, "source", resolume);
    let of = |m: &Switcher, id: &str| {
        let mut sources = m.state().sources.into_iter();
        sources.find(|s| s.id.as_str() == id)
    };
    let source = of(&m, "clock").unwrap();
    assert_eq!(source.kind, SourceKind::Page);
    assert_eq!((source.name.as_str(), source.zoom), ("Hodiny", Some(150)));
    assert_eq!(source.address.as_deref(), Some("http://clock/"));
    let ndi = of(&m, "resolume").unwrap();
    assert_eq!((ndi.kind, ndi.transparent), (SourceKind::Ndi, Some(false)));

    // Only what is said changes.
    send(&mut m, 2, "source", json!({"source": "clock", "zoom": 200}));
    let args = json!({"source": "clock", "kind": "page", "name": "Čas"});
    send(&mut m, 2, "source", args);
    let source = of(&m, "clock").unwrap();
    assert_eq!((source.name.as_str(), source.zoom), ("Čas", Some(200)));
    assert_eq!(source.address.as_deref(), Some("http://clock/"));
    let camera = json!({"source": "cam1", "zoom": 110, "name": "Vľavo"});
    send(&mut m, 2, "source", camera);
    let camera = of(&m, "cam1").unwrap();
    assert_eq!((camera.name.as_str(), camera.zoom), ("Vľavo", Some(110)));
    send(
        &mut m,
        2,
        "source",
        json!({"source": "moderatori", "name": "Mod"}),
    );
    assert_eq!(of(&m, "moderatori").unwrap().name, "Mod");

    put(&mut m, "cam1", &["cam1", "clock"]);
    let delete =
        |m: &mut Switcher, id: &str| try_send(m, 3, "delete-source", json!({"source": id}));
    let in_scene = (
        ErrorCode::InUse,
        "'clock' is in the scene 'cam1'".to_owned(),
    );
    assert_eq!(why(delete(&mut m, "clock")), in_scene);
    put(&mut m, "cam1", &["cam1"]);
    delete(&mut m, "clock").unwrap();
    assert!(of(&m, "clock").is_none());
    assert_eq!(why(delete(&mut m, "clock")).0, ErrorCode::UnknownSource);
    // A page goes with its own scene.
    delete(&mut m, "bible").unwrap();
    assert!(!m.state().scenes.contains_key(&"bible".into()));
    let cg = why(delete(&mut m, "presenter"));
    assert_eq!(cg.1, "'presenter' is in the scene 'cg'");
    for id in ["cam1", "moderatori"] {
        assert_eq!(why(delete(&mut m, id)).0, ErrorCode::WrongKind, "{id}");
    }
    send(&mut m, 4, "preview", json!({"source": "ableset"}));
    assert_eq!(why(delete(&mut m, "ableset")).0, ErrorCode::InUse);
}

#[test]
fn what_goes_out_over_ndi_is_not_deleted() {
    let mut m = switcher();
    send(
        &mut m,
        1,
        "scene",
        named(scene("guests", &["cam2"]), "Hostia"),
    );
    let mut settings = m.settings();
    let output = |id: &str| NdiSetting {
        id: format!("out-{id}"),
        name: format!("To {id}"),
        show: id.into(),
        on: false,
    };
    settings.ndi = Some(vec![output("guests"), output("ableset")]);
    m.set_settings(settings).unwrap();
    let scene = try_send(&mut m, 2, "delete-scene", json!({"scene": "guests"}));
    let text = "'guests' is sent over NDI as 'To guests'";
    assert_eq!(why(scene), (ErrorCode::InUse, text.into()));
    let source = try_send(&mut m, 2, "delete-source", json!({"source": "ableset"}));
    assert_eq!(why(source).0, ErrorCode::InUse);
}

#[test]
fn a_wrong_source_is_refused() {
    let mut m = switcher();
    let before = m.state();
    for args in [
        json!({"source": "clock", "name": "Hodiny"}),
        json!({"source": "clock", "kind": "page"}),
        json!({"source": "clock", "kind": "page", "name": " "}),
        json!({"source": "clock", "kind": "camera", "name": "Kamera"}),
        json!({"source": "clock", "kind": "composition", "name": "Scéna"}),
        json!({"source": "Clock", "kind": "page", "name": "Hodiny"}),
        json!({"source": "grading", "kind": "page", "name": "Hodiny"}),
        json!({"source": "multiview", "kind": "ndi", "name": "Hodiny"}),
        json!({"source": "clock", "kind": "page", "name": "Hodiny", "address": "file:///etc"}),
        json!({"source": "clock", "kind": "page", "name": "Hodiny", "zoom": 5}),
        json!({"source": "clock", "kind": "page", "name": "Hodiny", "transparent": true}),
        json!({"source": "clock", "kind": "ndi", "name": "Hodiny", "zoom": 100}),
        json!({"source": "bible", "kind": "ndi"}),
        json!({"source": "cam1", "address": "http://cam1/"}),
        json!({"source": "cam1", "zoom": 90}),
        json!({"source": "cam1", "name": ""}),
        json!({"source": "moderatori", "zoom": 100}),
    ] {
        let (code, text) = why(try_send(&mut m, 1, "source", args.clone()));
        assert_eq!(code, ErrorCode::BadRequest, "{args}: {text}");
    }
    assert_eq!(m.state(), before);
}

#[test]
fn there_is_room_for_so_many_sources_and_scenes() {
    let mut m = switcher();
    let guests = |m: &Switcher| {
        let sources = m.state().sources.into_iter();
        let guest = |s: &Source| matches!(s.kind, SourceKind::Page | SourceKind::Ndi);
        sources.filter(guest).count()
    };
    for n in guests(&m)..MAX_GUESTS {
        add_page(&mut m, &format!("page-{n}"));
    }
    assert_eq!(guests(&m), MAX_GUESTS);
    let more = json!({"source": "more", "kind": "ndi", "name": "Viac"});
    assert_eq!(why(try_send(&mut m, 1, "source", more)).0, ErrorCode::Full);
    // Those that are there can still be changed.
    send(&mut m, 1, "source", json!({"source": "bible", "zoom": 50}));
    for n in 1..MAX_SCENES {
        let new = scene(&format!("scene-{n}"), &["cam1"]);
        send(&mut m, 1, "scene", named(new, "Scéna"));
    }
    let more = named(scene("more", &[]), "Viac");
    assert_eq!(why(try_send(&mut m, 1, "scene", more)).0, ErrorCode::Full);
    put(&mut m, "scene-1", &["cam2"]);
}

#[test]
fn the_camera_for_moderatori_takes_the_place_of_the_highest_one() {
    let mut m = switcher();
    let choose = |m: &mut Switcher, id: &str| send(m, 2, "moderatori", json!({"camera": id}));
    choose(&mut m, "cam6");
    assert_eq!(items(&m, "moderatori"), ["cam6", "moderatori-page"]);
    put(
        &mut m,
        "moderatori",
        &["cam1", "bible", "-cam2", "moderatori-page", "cg"],
    );
    let done = choose(&mut m, "cam1");
    assert_eq!(done.effects, [Effect::Store]);
    let expected = ["bible", "cam1", "moderatori-page", "cg"];
    assert_eq!(items(&m, "moderatori"), expected);
    assert_eq!(m.state().moderatori.camera, "cam1".into());
    put(&mut m, "moderatori", &["bible"]);
    assert_eq!(m.state().moderatori.camera, "cam1".into(), "the last one");
    choose(&mut m, "cam4");
    assert_eq!(items(&m, "moderatori"), ["cam4", "bible"]);

    let mut over = |id: &str| {
        let mut settings = m.settings();
        settings.moderatori_over = Some(id.into());
        m.set_settings(settings).unwrap();
        items(&m, "moderatori")
    };
    assert_eq!(over("ableset"), ["cam4", "ableset"]);
    put(&mut m, "moderatori", &["cam4", "bible", "-ableset"]);
    let mut over = |id: &str| {
        let mut settings = m.settings();
        settings.moderatori_over = Some(id.into());
        m.set_settings(settings).unwrap();
        items(&m, "moderatori")
    };
    // Settings that are sent back as they were read change nothing.
    assert_eq!(over("ableset"), ["cam4", "bible", "-ableset"]);
    // Another one is there to be seen.
    assert_eq!(over("bible"), ["cam4", "bible"]);
    put(&mut m, "moderatori", &["cam4", "cg"]);
    let settings = m.settings();
    assert_eq!(settings.moderatori_over, None);
    m.set_settings(settings).unwrap();
    assert_eq!(items(&m, "moderatori"), ["cam4", "cg"]);
    put(&mut m, "moderatori", &["cam4"]);
    let mut settings = m.settings();
    settings.moderatori_over = Some("bible".into());
    m.set_settings(settings).unwrap();
    assert_eq!(items(&m, "moderatori"), ["cam4", "bible"]);
}

/// Who asks for the camera of Moderatori wants the one that is seen, and so does 1.5.0 when it comes back.
#[test]
fn the_camera_of_moderatori_is_the_highest_one_that_is_on() {
    let mut m = switcher();
    put(&mut m, "moderatori", &["cam1", "cam2", "-cam4"]);
    assert_eq!(m.state().moderatori.camera, "cam2".into());
    let chosen = |m: &Switcher| m.stored().chosen.unwrap().moderatori;
    assert_eq!(chosen(&m), "cam2".into());
    turn(&mut m, 2, "moderatori", "cam2", json!(false));
    assert_eq!(chosen(&m), "cam1".into());
    turn(&mut m, 3, "moderatori", "cam1", json!(false));
    assert_eq!(m.state().moderatori.camera, "cam1".into(), "the last one");
    assert_eq!(chosen(&m), "cam1".into());
    let (mut m, left_out) = restarted(m.stored());
    assert_eq!(left_out, []);
    let camera = |m: &Switcher| m.state().moderatori.camera;
    assert_eq!(camera(&m), "cam1".into(), "also after a stop");
    assert_eq!(items(&m, "moderatori"), ["-cam1", "-cam2", "-cam4"]);
    turn(&mut m, 4, "moderatori", "cam2", json!(true));
    let mut stored = m.stored();
    stored.chosen.as_mut().unwrap().moderatori = "cam1".into();
    let (m, _) = restarted(stored);
    assert_eq!(camera(&m), "cam2".into(), "one that is on counts more");
}

#[test]
fn a_source_is_moved_added_and_taken_out_alone() {
    let mut m = switcher();
    put(&mut m, "cam1", &["cam1", "-bible", "cg"]);
    let step = |m: &mut Switcher, source: &str, to: &str| {
        let args = json!({"scene": "cam1", "source": source, "move": to});
        assert_eq!(send(m, 2, "scene-item", args).effects, [Effect::Store]);
        items(m, "cam1")
    };
    assert_eq!(step(&mut m, "bible", "up"), ["cam1", "cg", "-bible"]);
    assert_eq!(step(&mut m, "bible", "up"), ["cam1", "cg", "-bible"]);
    assert_eq!(step(&mut m, "cg", "down"), ["cg", "cam1", "-bible"]);
    assert_eq!(step(&mut m, "cg", "down"), ["cg", "cam1", "-bible"]);
    let both = json!({"scene": "cam1", "source": "bible", "on": true, "move": "down"});
    send(&mut m, 2, "scene-item", both);
    assert_eq!(items(&m, "cam1"), ["cg", "bible", "cam1"]);

    let add = |m: &mut Switcher, scene: &str, source: &str, on: Value| {
        let mut args = json!({"scene": scene, "source": source});
        if !on.is_null() {
            args["on"] = on;
        }
        try_send(m, 3, "add-scene-item", args)
    };
    let done = add(&mut m, "cam1", "ableset", Value::Null).unwrap();
    assert_eq!(done.effects, [Effect::Store]);
    add(&mut m, "cam1", "cam2", json!(false)).unwrap();
    let all = ["cg", "bible", "cam1", "ableset", "-cam2"];
    assert_eq!(items(&m, "cam1"), all);
    // Two who add the same one at once.
    add(&mut m, "cam1", "cam2", json!(true)).unwrap();
    assert_eq!(items(&m, "cam1"), all);
    // Nothing gets on air by itself.
    add(&mut m, "cg", "bible", Value::Null).unwrap();
    assert_eq!(items(&m, "cg"), ["-sp-program", "-presenter", "-bible"]);
    add(&mut m, "cg", "ableset", json!(true)).unwrap();
    assert_eq!(items(&m, "cg").last().unwrap(), "ableset");
    let wrong =
        |m: &mut Switcher, scene: &str, source: &str| why(add(m, scene, source, Value::Null)).0;
    assert_eq!(wrong(&mut m, "presenter", "bible"), ErrorCode::NotFound);
    assert_eq!(wrong(&mut m, "cam1", "cam9"), ErrorCode::UnknownSource);
    assert_eq!(wrong(&mut m, "cg", "cam1"), ErrorCode::WrongKind);
    assert_eq!(wrong(&mut m, "cam1", "presenter"), ErrorCode::Full);

    let take_out = |m: &mut Switcher, source: &str| {
        let args = json!({"scene": "cam1", "source": source});
        try_send(m, 4, "delete-scene-item", args)
    };
    let done = take_out(&mut m, "bible").unwrap();
    assert_eq!(done.effects, [Effect::Store]);
    assert_eq!(items(&m, "cam1"), ["cg", "cam1", "ableset", "-cam2"]);
    assert_eq!(why(take_out(&mut m, "bible")).0, ErrorCode::NotFound);
}

/// Two who add something at once find the same free id.
#[test]
fn what_is_added_as_new_does_not_overwrite_another_one() {
    let mut m = switcher();
    let new = |mut args: Value| {
        args["new"] = true.into();
        args
    };
    let guests = || new(named(scene("guests", &["cam2"]), "Hostia"));
    send(&mut m, 1, "scene", guests());
    assert_eq!(
        why(try_send(&mut m, 1, "scene", guests())).0,
        ErrorCode::Exists
    );
    let of_camera = new(scene("cam1", &[]));
    assert_eq!(
        why(try_send(&mut m, 1, "scene", of_camera)).0,
        ErrorCode::Exists
    );
    // A page without a scene gets one.
    send(
        &mut m,
        1,
        "scene",
        new(scene("presenter", &["presenter", "cg"])),
    );
    assert_eq!(items(&m, "presenter"), ["presenter", "cg"]);
    let clock = || new(json!({"source": "clock", "kind": "page", "name": "Hodiny"}));
    send(&mut m, 1, "source", clock());
    assert_eq!(
        why(try_send(&mut m, 1, "source", clock())).0,
        ErrorCode::Exists
    );
}

#[test]
fn an_id_is_not_longer_than_the_names_made_of_it_can_be() {
    let mut m = switcher();
    add_page(&mut m, &"a".repeat(LONGEST_ID));
    let long = "a".repeat(LONGEST_ID + 1);
    let args = json!({"source": long, "kind": "page", "name": "a"});
    assert_eq!(
        why(try_send(&mut m, 1, "source", args)).0,
        ErrorCode::BadRequest
    );
    let args = named(scene(&long, &[]), "a");
    assert_eq!(
        why(try_send(&mut m, 1, "scene", args)).0,
        ErrorCode::BadRequest
    );
}

#[test]
fn a_change_of_a_scene_or_a_source_ends_the_alert_about_the_settings() {
    let is_told = |m: &Switcher| {
        let alerts = m.state().alerts;
        alerts
            .iter()
            .any(|it| it.code == AlertCode::SettingsIncomplete)
    };
    let mut m = switcher();
    for (name, args) in [
        (
            "source",
            json!({"source": "clock", "kind": "page", "name": "Hodiny"}),
        ),
        ("scene", named(scene("guests", &["cam2"]), "Hostia")),
        (
            "add-scene-item",
            json!({"scene": "guests", "source": "clock"}),
        ),
        (
            "scene-item",
            json!({"scene": "guests", "source": "clock", "on": false}),
        ),
        (
            "delete-scene-item",
            json!({"scene": "guests", "source": "clock"}),
        ),
        ("delete-scene", json!({"scene": "guests"})),
        ("delete-source", json!({"source": "clock"})),
    ] {
        m.settings_lost();
        assert!(is_told(&m));
        send(&mut m, 1, name, args);
        assert!(!is_told(&m), "{name}");
    }
}

/// It is a key on a Stream Deck. Nobody has read the alert by then.
#[test]
fn what_changes_no_scene_leaves_the_alert_about_the_settings() {
    let mut m = switcher();
    m.settings_lost();
    let is_told = |m: &Switcher| !m.state().alerts.is_empty();
    assert!(is_told(&m));
    turn(&mut m, 1, "cam1", "cg", json!(true));
    turn(&mut m, 1, "cg", "presenter", json!("toggle"));
    let there = json!({"scene": "cam1", "source": "cg"});
    let done = send(&mut m, 1, "add-scene-item", there);
    assert_eq!(done.effects, [Effect::Store]);
    assert!(is_told(&m));
    turn(&mut m, 1, "cam1", "cg", json!(false));
    assert!(!is_told(&m));
    m.settings_lost();
    let new = json!({"scene": "cg", "source": "bible"});
    send(&mut m, 1, "add-scene-item", new);
    assert!(!is_told(&m));
}

/// A field that is put aside, because its area has fewer of them now, comes back when there are more again.
#[test]
fn a_deleted_source_does_not_come_back_with_a_field() {
    let mut m = switcher();
    let divide = |cols: u32| json!({"view": "crew", "area": 0, "cols": cols, "rows": 1});
    send(&mut m, 1, "divide", divide(3));
    let field = |n: u32, id: &str| json!({"view": "crew", "area": 0, "field": n, "source": id});
    send(&mut m, 1, "field", field(1, "camera-info"));
    send(&mut m, 1, "field", field(2, "cam7"));
    send(&mut m, 1, "divide", divide(1));
    send(&mut m, 1, "delete-source", json!({"source": "camera-info"}));
    let is_known = |m: &Switcher| {
        let stored = serde_json::to_string(&m.stored()).unwrap();
        stored.contains("camera-info")
    };
    assert!(!is_known(&m));
    send(&mut m, 1, "divide", divide(3));
    let fields = &m.state().views[&ViewId::Crew].areas[0].fields;
    let shown = |n: usize| fields.get(n).and_then(|field| field.source.clone());
    assert_eq!((shown(1), shown(2)), (None, Some("cam7".into())));
}

#[test]
fn a_scene_says_whether_it_has_a_picture() {
    let mut m = switcher();
    let signal = |m: &Switcher, id: &str| {
        let mut sources = m.state().sources.into_iter();
        sources.find(|s| s.id.as_str() == id).unwrap().signal
    };
    m.set_signal(&"cam3".into(), Signal::Lost).unwrap();
    assert_eq!(signal(&m, "moderatori"), Signal::Lost);
    assert_eq!(
        cut(&mut m, 1, "moderatori").done.warning,
        Some(Warning::NoSignal)
    );
    // Without a camera it is the highest of the others.
    send(
        &mut m,
        2,
        "source",
        json!({"source": "bible", "address": "http://b/"}),
    );
    m.set_signal(&"bible".into(), Signal::Ok).unwrap();
    put(&mut m, "moderatori", &["-cam3", "ableset", "bible"]);
    assert_eq!(signal(&m, "moderatori"), Signal::Ok);
    put(&mut m, "moderatori", &["-cam3"]);
    assert_eq!(signal(&m, "moderatori"), Signal::Off);
    // Camera 1 comes, but its scene shows another one.
    put(&mut m, "cam1", &["cam1", "cam3"]);
    assert_eq!(signal(&m, "cam1"), Signal::Ok, "of the camera itself");
    assert_eq!(cut(&mut m, 3, "cam1").done.warning, Some(Warning::NoSignal));
}

/// What was stored, taken over by another start.
fn restarted(stored: Stored) -> (Switcher, Vec<CommandError>) {
    let mut m = Switcher::new(setup()).unwrap();
    let left_out = m.restore(stored);
    (m, left_out)
}

#[test]
fn the_scenes_come_back_after_a_stop() {
    let mut m = switcher();
    add_page(&mut m, "clock");
    send(
        &mut m,
        1,
        "scene",
        named(scene("guests", &["cam2", "-clock"]), "Hostia"),
    );
    put(&mut m, "cam1", &["cam1", "clock"]);
    put(&mut m, "moderatori", &["bible"]);
    put(&mut m, "cg", &["presenter", "clock"]);
    send(&mut m, 1, "delete-source", json!({"source": "sp-program"}));
    send(&mut m, 1, "delete-scene", json!({"scene": "ableset"}));
    cut(&mut m, 2, "guests");
    m.step(100);
    let stored: Stored = serde_json::from_value(serde_json::to_value(m.stored()).unwrap()).unwrap();
    let (new, left_out) = restarted(stored);
    assert_eq!(left_out, []);
    let (new, old) = (new.state(), m.state());
    assert_eq!(new.scenes, old.scenes);
    assert_eq!(new.program, "guests".into());
    let sources = |state: &State| -> Vec<_> {
        let sources = state.sources.iter();
        sources
            .map(|s| (s.id.clone(), s.name.clone(), s.kind))
            .collect()
    };
    assert_eq!(sources(&new), sources(&old));
    assert_eq!(new.cg.len(), 2);
    assert!(new.cg.values().all(|cg| cg.state == CgPhase::On));
    assert_eq!(new.moderatori, old.moderatori);
}

/// A file of 1.5.0 and before says only which camera is in Moderatori and what lies over it.
#[test]
fn a_file_from_before_the_scenes_gives_the_same_pictures() {
    let mut old = switcher().stored();
    (old.sources, old.scenes) = (None, None);
    old.settings.moderatori_over = Some("bible".into());
    old.chosen.as_mut().unwrap().moderatori = "cam6".into();
    old.chosen.as_mut().unwrap().cg = vec!["presenter".into()];
    let (m, left_out) = restarted(old);
    assert_eq!(left_out, []);
    assert_eq!(items(&m, "moderatori"), ["cam6", "bible"]);
    assert_eq!(items(&m, "cam1"), ["cam1", "cg"]);
    assert_eq!(items(&m, "cg"), ["-sp-program", "presenter"]);
    let state = m.state();
    assert_eq!(state.moderatori.camera, "cam6".into());
    assert_eq!(state.sources.len(), switcher().state().sources.len());
}

#[test]
fn what_does_not_fit_after_a_stop_is_left_out() {
    let source = |id: &str, kind| StoredSource {
        id: id.into(),
        kind,
    };
    let mut stored = switcher().stored();
    let sources = stored.sources.as_mut().unwrap();
    sources.retain(|it| it.id.as_str() != "ableset");
    sources.push(source("Wrong", SourceKind::Page));
    sources.push(source("cam8", SourceKind::Camera));
    sources.push(source("cam1", SourceKind::Page));
    let scenes = stored.scenes.as_mut().unwrap();
    scenes.insert("nobody".into(), Vec::new());
    scenes.insert("cam1".into(), vec![SceneItem::on("cam9")]);
    scenes.insert("cam2".into(), vec![SceneItem::on("cam3")]);
    let (m, left_out) = restarted(stored);
    // The page that is gone also has a name, an address, a scene and a field in two views in this file.
    assert_eq!(left_out.len(), 3 + 2 + 3 + 2, "{left_out:?}");
    assert_eq!(items(&m, "cam1"), ["cam1", "cg"], "as without a file");
    assert_eq!(items(&m, "cam2"), ["cam3"]);
    let state = m.state();
    assert!(!state.scenes.contains_key(&"ableset".into()));
    assert!(state.sources.iter().all(|s| s.id.as_str() != "ableset"));
    let is_told = |alert: &Alert| alert.code == AlertCode::SettingsIncomplete;
    assert!(state.alerts.iter().any(is_told));
}

/// Somebody may write the file by hand, or a version that is still to come leaves something out.
#[test]
fn a_file_that_says_nothing_of_a_scene_leaves_it_as_it_is() {
    let mut m = switcher();
    send(
        &mut m,
        1,
        "scene",
        named(scene("guests", &["cam2"]), "Hostia"),
    );
    let mut stored = m.stored();
    stored.scenes = Some(BTreeMap::new());
    let (mut m, left_out) = restarted(stored);
    let text = "nothing says what is in the scene 'guests'";
    assert_eq!(left_out, [CommandError::BadValue(text.into())]);
    assert_eq!(items(&m, "moderatori"), ["cam3", "moderatori-page"]);
    assert_eq!(items(&m, "cam1"), ["cam1", "cg"]);
    assert_eq!(items(&m, "cg"), ["-sp-program", "-presenter"]);
    assert!(
        !m.state().scenes.contains_key(&"bible".into()),
        "it was deleted"
    );
    // It is empty, and can be filled or deleted.
    assert!(m.state().scenes[&"guests".into()].is_empty());
    send(&mut m, 1, "delete-scene", json!({"scene": "guests"}));
}

#[test]
fn a_source_that_the_file_does_not_have_is_in_no_scene() {
    let mut stored = switcher().stored();
    let sources = stored.sources.as_mut().unwrap();
    let deleted = ["moderatori-page", "sp-program"];
    sources.retain(|it| !deleted.contains(&it.id.as_str()));
    stored.scenes = None;
    let (m, _) = restarted(stored);
    assert_eq!(items(&m, "moderatori"), ["cam3"]);
    assert_eq!(items(&m, "bible"), ["bible", "cg"]);
    assert_eq!(items(&m, "cg"), ["-presenter"]);
    let layers = m.state().cg.into_keys().collect::<Vec<_>>();
    assert_eq!(layers, ["presenter".into()], "each has its switch");
}
