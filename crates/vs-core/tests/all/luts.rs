//! LUTs that somebody has given to vswitcher.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Value, json};
use vs_api::*;
use vs_core::*;

use crate::switcher::{send, switcher, try_send};

const COLOURS: usize = LutTable::SIDE.pow(3);

/// Every colour becomes this one.
fn table(colour: [f32; 3]) -> LutTable {
    LutTable::of(|_| colour)
}

fn lut(id: &str, name: &str) -> Lut {
    Lut {
        id: id.into(),
        name: name.into(),
        points: 17,
    }
}

fn add(m: &mut Switcher, id: &str) -> Applied {
    m.set_lut(lut(id, "Look"), table([0.5; 3]), true).unwrap()
}

fn refused(result: Result<Applied, CommandError>) -> (ErrorCode, String) {
    let error = Failed::from(result.unwrap_err()).error;
    (error.code, error.message)
}

/// Gives a field of the shading view a false colour.
fn paint(m: &mut Switcher, (area, field): (usize, usize), wish: &str) {
    let args = json!({ "view": "shading", "area": area, "field": field, "falseColor": wish });
    send(m, 1, "false-color", args);
}

fn colour(m: &Switcher, (area, field): (usize, usize)) -> String {
    let layout = &m.state().views[&ViewId::Shading];
    layout.areas[area].fields[field].false_color.clone().into()
}

#[test]
fn a_table_has_every_colour_in_ten_bits() {
    let table = LutTable::of(|[r, g, b]| [r, 1.0 - g, b * b]);
    assert_eq!(table.colours().len(), 65 * 65 * 65);
    let at = |r: usize, g: usize, b: usize| {
        let packed = table.colours()[r + 65 * (g + 65 * b)];
        [0, 10, 20].map(|by| packed >> by & 1023)
    };
    assert_eq!(at(0, 0, 0), [0, 1020, 0]);
    assert_eq!(at(32, 0, 0), [510, 1020, 0]);
    assert_eq!(at(1, 16, 32), [16, 765, 255]);
    assert_eq!(at(64, 64, 64), [1020, 0, 1020]);
    // A LUT can make more than white and less than black.
    let wild = LutTable::of(|_| [-3.0, 7.0, f32::NAN]);
    assert_eq!(wild.colours()[5], 1020 << 10);
    assert_eq!(format!("{table:?}"), "LutTable");
}

#[test]
fn only_what_the_card_can_take_is_read_as_a_table() {
    let text = |colours: &[u32]| {
        let bytes: Vec<_> = colours.iter().map(|one| one.to_le_bytes()).collect();
        BASE64_STANDARD.encode(bytes.as_flattened())
    };
    let read = |change: fn(&mut Vec<u32>)| {
        let mut colours = vec![1020 | 1020 << 10 | 1020 << 20; COLOURS];
        change(&mut colours);
        serde_json::from_value::<LutTable>(json!(text(&colours)))
    };
    let white = read(|_| {}).unwrap();
    assert_eq!(white, table([1.0; 3]));
    let again: LutTable = serde_json::from_value(json!(white)).unwrap();
    assert_eq!(again, white);
    let wrong: [fn(&mut Vec<u32>); 6] = [
        |all| all.truncate(COLOURS - 1),
        |all| all.push(0),
        |all| all[7] = 1021,
        |all| all[7] = 1021 << 10,
        |all| all[7] = 1021 << 20,
        |all| all[7] = 1 << 30,
    ];
    for (n, change) in wrong.into_iter().enumerate() {
        let error = read(change).unwrap_err().to_string();
        assert!(error.contains("not the table of a LUT"), "{n}: {error}");
    }
    let whole = text(table([1.0; 3]).colours());
    // Another letter, and one byte too much.
    let more = BASE64_STANDARD.encode(vec![0; 4 * COLOURS + 1]);
    for wrong in [whole.replacen('/', "!", 1), more, String::new()] {
        let error = serde_json::from_value::<LutTable>(json!(wrong)).unwrap_err();
        assert!(
            error.to_string().contains("not the table of a LUT"),
            "{error}"
        );
    }
}

/// It goes to the engine while somebody waits, and there is room for four megabytes.
#[test]
fn a_table_is_short_and_the_same_everywhere() {
    let table = LutTable::of(|of| of);
    let json = serde_json::to_string(&table).unwrap();
    assert_eq!(json.len(), (4 * COLOURS).div_ceil(3) * 4 + 2);
    // Black, and then the first two steps of red.
    assert!(json.starts_with("\"AAAAABAAAAAg"), "{}", &json[..20]);
    assert_eq!(serde_json::from_str::<LutTable>(&json).unwrap(), table);
}

#[test]
fn a_lut_is_in_the_state_and_stored() {
    let mut m = switcher();
    assert_eq!(m.state().luts, []);
    let applied = add(&mut m, "warm");
    assert_eq!(applied.effects, [Effect::Store]);
    let told = json!([{ "id": "warm", "name": "Look", "points": 17 }]);
    assert_eq!(applied.change.unwrap().set["luts"], told);
    add(&mut m, "a-2");
    // In the order in which they came.
    let luts = [lut("warm", "Look"), lut("a-2", "Look")];
    assert_eq!(m.state().luts, luts);
    assert_eq!(m.stored().luts, luts);
    assert_eq!(m.lut_tables()["a-2"], table([0.5; 3]));
}

#[test]
fn a_lut_with_the_same_id_takes_the_place_of_the_other() {
    let mut m = switcher();
    add(&mut m, "warm");
    add(&mut m, "cold");
    paint(&mut m, (3, 0), "lut:warm");
    let before = Arc::clone(m.lut_tables());
    let again = m.set_lut(lut("warm", "Another"), table([0.7; 3]), true);
    let (code, text) = refused(again);
    assert_eq!(
        (code, &*text),
        (ErrorCode::Exists, "'warm' is there already")
    );
    assert!(Arc::ptr_eq(&before, m.lut_tables()));

    let applied = m.set_lut(lut("warm", "Another"), table([0.7; 3]), false);
    assert_eq!(applied.unwrap().effects, [Effect::Store]);
    assert_eq!(
        m.state().luts,
        [lut("warm", "Another"), lut("cold", "Look")]
    );
    assert_eq!(m.lut_tables()["warm"], table([0.7; 3]));
    assert_eq!(before["warm"], table([0.5; 3]), "the views draw with it");
    assert_eq!(colour(&m, (3, 0)), "lut:warm");
}

#[test]
fn an_id_and_a_name_have_their_limits() {
    let mut m = switcher();
    let long = "a".repeat(33);
    for id in ["", "Warm", "../warm", "warm.json", "a b", "ľ", &long] {
        let (code, text) = refused(m.set_lut(lut(id, "Look"), table([0.0; 3]), false));
        assert_eq!(code, ErrorCode::BadRequest, "{id}");
        assert!(text.contains("no id for a LUT"), "{text}");
    }
    for name in ["", "  ", &"ž".repeat(65)] {
        let (code, _) = refused(m.set_lut(lut("warm", name), table([0.0; 3]), false));
        assert_eq!(code, ErrorCode::BadRequest, "{name}");
    }
    assert_eq!(m.state().luts, []);
    let longest = lut(&long[1..], &"ž".repeat(64));
    m.set_lut(longest, table([0.0; 3]), false).unwrap();
}

#[test]
fn there_is_room_for_so_many_luts() {
    let mut m = switcher();
    for n in 0..MAX_LUTS {
        add(&mut m, &format!("lut-{n}"));
    }
    let (code, text) = refused(m.set_lut(lut("more", "Look"), table([0.0; 3]), false));
    assert_eq!(
        (code, &*text),
        (ErrorCode::Full, "there are already 16 LUTs")
    );
    // One that is there can still be changed.
    m.set_lut(lut("lut-3", "Other"), table([0.0; 3]), false)
        .unwrap();
}

#[test]
fn a_field_has_only_a_lut_that_is_there() {
    let mut m = switcher();
    add(&mut m, "warm");
    paint(&mut m, (1, 0), "lut:warm");
    assert_eq!(colour(&m, (1, 0)), "lut:warm");
    let args = json!({ "view": "shading", "area": 1, "field": 0, "falseColor": "lut:cold" });
    let (code, text) = refused(try_send(&mut m, 1, "false-color", args));
    assert_eq!(
        (code, &*text),
        (ErrorCode::BadRequest, "there is no LUT 'cold'")
    );
    let mut layout = m.state().views[&ViewId::Crew].clone();
    layout.areas[0].fields[0].false_color = FalseColor::Lut("cold".into());
    let (_, text) = refused(m.set_view(ViewId::Crew, layout.clone()));
    assert_eq!(text, "area 0: there is no LUT 'cold'");
    layout.areas[0].fields[0].false_color = FalseColor::Lut("warm".into());
    m.set_view(ViewId::Crew, layout.clone()).unwrap();
    assert_eq!(m.state().views[&ViewId::Crew], layout);
    // The next ones come after the types.
    let seen = [(); 3].map(|()| {
        paint(&mut m, (1, 0), "next");
        colour(&m, (1, 0))
    });
    assert_eq!(seen, ["off", "red-video", "arri"]);
}

#[test]
fn a_lut_that_is_deleted_leaves_its_fields() {
    let mut m = switcher();
    add(&mut m, "warm");
    add(&mut m, "cold");
    paint(&mut m, (2, 0), "lut:warm");
    paint(&mut m, (2, 1), "lut:cold");
    // The one in the smaller grid has no place, and comes back.
    paint(&mut m, (3, 8), "lut:warm");
    paint(&mut m, (3, 7), "lut:cold");
    let divide = |n: u32| json!({ "view": "shading", "area": 3, "cols": n, "rows": n });
    send(&mut m, 1, "divide", divide(2));
    let applied = send(&mut m, 2, "delete-lut", json!({ "lut": "warm" }));
    assert_eq!(applied.effects, [Effect::Store]);
    send(&mut m, 3, "divide", divide(3));
    let now = [(2, 0), (2, 1), (3, 8), (3, 7)].map(|at| colour(&m, at));
    assert_eq!(now, ["off", "lut:cold", "off", "lut:cold"]);
    assert_eq!(m.state().luts, [lut("cold", "Look")]);
    assert_eq!(m.lut_tables().keys().collect::<Vec<_>>(), ["cold"]);
    let again = try_send(&mut m, 4, "delete-lut", json!({ "lut": "warm" }));
    assert_eq!(refused(again).0, ErrorCode::NotFound);
}

/// Stores everything as a vswitcher does.
fn store(m: &Switcher, files: &mut LutFiles, path: &Path) {
    let stored = m.stored();
    files.write(&stored.lut_tables).unwrap();
    stored.save(path).unwrap();
    files.clean(&stored.lut_tables).unwrap();
}

/// Starts again with what is stored. Gives also what was left out, first of the files and then of the settings.
fn start(path: &Path) -> (Switcher, LutFiles, [Vec<String>; 2]) {
    let mut files = LutFiles::beside(path);
    let mut stored = Stored::load(path).unwrap().unwrap();
    let (tables, left_out) = files.read(&stored.luts);
    stored.lut_tables = Arc::new(tables);
    let mut m = switcher();
    let wrong = m.restore(stored);
    files.leave_others(m.lut_tables());
    let left_out = left_out.iter().map(ToString::to_string).collect();
    let wrong = wrong.iter().map(ToString::to_string).collect();
    (m, files, [left_out, wrong])
}

#[test]
fn luts_come_back_after_a_start() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("deeper/vswitcher.json");
    let mut m = switcher();
    add(&mut m, "warm");
    m.set_lut(lut("cold", "Zima"), table([0.1, 0.2, 0.3]), true)
        .unwrap();
    paint(&mut m, (3, 8), "lut:cold");
    let divide = json!({ "view": "shading", "area": 3, "cols": 1, "rows": 1 });
    send(&mut m, 1, "divide", divide);
    paint(&mut m, (1, 0), "lut:warm");
    let mut files = LutFiles::beside(&path);
    store(&m, &mut files, &path);

    let (mut again, mut files, left_out) = start(&path);
    assert_eq!(left_out, [const { Vec::<String>::new() }; 2]);
    assert_eq!(again.state().luts, m.state().luts);
    assert_eq!(again.stored(), m.stored());
    assert_eq!(again.state().alerts, m.state().alerts);

    // What is on the disk is not written with every cut, only what is new.
    let file = |id: &str| path.with_extension("luts").join(format!("{id}.json"));
    fs::write(file("warm"), "mine").unwrap();
    again
        .set_lut(lut("cold", "Zima"), table([0.9; 3]), false)
        .unwrap();
    store(&again, &mut files, &path);
    assert_eq!(fs::read_to_string(file("warm")).unwrap(), "mine");
    let cold: LutTable = serde_json::from_slice(&fs::read(file("cold")).unwrap()).unwrap();
    assert_eq!(cold, table([0.9; 3]));

    // One that is deleted leaves nothing.
    send(&mut again, 2, "delete-lut", json!({ "lut": "cold" }));
    store(&again, &mut files, &path);
    assert!(!file("cold").exists());
    assert!(file("warm").exists());
    // Also when somebody has deleted its file before.
    fs::remove_file(file("warm")).unwrap();
    send(&mut again, 3, "delete-lut", json!({ "lut": "warm" }));
    store(&again, &mut files, &path);
    let stored: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(stored.get("luts"), None);
}

/// The others are written, and so is everything else.
#[test]
fn only_the_lut_that_cannot_be_written_is_left_out_of_the_settings() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("vswitcher.json");
    let mut m = switcher();
    for (n, id) in ["cold", "warm"].into_iter().enumerate() {
        add(&mut m, id);
        paint(&mut m, (2, n), &format!("lut:{id}"));
        paint(&mut m, (3, 7 + n), &format!("lut:{id}"));
    }
    let divide = |n: u32| json!({ "view": "shading", "area": 3, "cols": n, "rows": n });
    send(&mut m, 1, "divide", divide(2));
    // A folder is in the place where its new file would be.
    let place = path.with_extension("luts").join("cold.new");
    fs::create_dir_all(&place).unwrap();
    let mut files = LutFiles::beside(&path);
    let stored = m.stored();
    assert!(files.write(&stored.lut_tables).is_err());
    assert_eq!(["cold", "warm"].map(|id| files.has(id)), [false, true]);
    stored.with_luts_of(&files).save(&path).unwrap();

    let (mut again, _, left_out) = start(&path);
    assert_eq!(left_out, [const { Vec::<String>::new() }; 2]);
    assert_eq!(again.state().luts, [lut("warm", "Look")]);
    send(&mut again, 1, "divide", divide(3));
    let now = [(2, 0), (2, 1), (3, 7), (3, 8)].map(|at| colour(&again, at));
    assert_eq!(now, ["off", "lut:warm", "off", "lut:warm"]);

    fs::remove_dir(&place).unwrap();
    files.write(m.lut_tables()).unwrap();
    assert!(files.has("cold"));
}

#[test]
fn a_file_that_cannot_be_deleted_is_tried_again() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("vswitcher.json");
    let mut files = LutFiles::beside(&path);
    let mut m = switcher();
    add(&mut m, "warm");
    store(&m, &mut files, &path);
    let file = path.with_extension("luts").join("warm.json");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    send(&mut m, 1, "delete-lut", json!({ "lut": "warm" }));
    assert!(files.clean(m.lut_tables()).is_err());
    fs::remove_dir(&file).unwrap();
    fs::write(&file, "").unwrap();
    files.clean(m.lut_tables()).unwrap();
    assert!(!file.exists());
}

#[test]
fn a_lut_whose_file_is_damaged_is_left_out() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("vswitcher.json");
    let mut m = switcher();
    for (n, id) in ["warm", "cold", "lost"].into_iter().enumerate() {
        add(&mut m, id);
        paint(&mut m, (3, n), &format!("lut:{id}"));
    }
    // One more has no place now, and comes back.
    paint(&mut m, (3, 8), "lut:lost");
    let divide = |rows: u32| json!({ "view": "shading", "area": 3, "cols": 3, "rows": rows });
    send(&mut m, 1, "divide", divide(1));
    store(&m, &mut LutFiles::beside(&path), &path);
    let file = |name: &str| path.with_extension("luts").join(name);
    fs::write(file("warm.json"), "[1, 2").unwrap();
    fs::remove_file(file("lost.json")).unwrap();

    let (mut again, _, [files, settings]) = start(&path);
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(
        files[0].contains("warm.json is damaged and was put aside"),
        "{files:?}"
    );
    assert!(files[1].contains("lost.json"), "{files:?}");
    assert!(file("warm.damaged").exists());
    assert_eq!(
        settings,
        [
            "the LUT 'warm' has lost its colours",
            "the LUT 'lost' has lost its colours",
            "'shading' has a LUT that is not there",
        ]
    );
    assert_eq!(again.state().luts, [lut("cold", "Look")]);
    let now = [0, 1, 2].map(|n| colour(&again, (3, n)));
    assert_eq!(now, ["off", "lut:cold", "off"]);
    let mut views = m.state().views;
    for n in [0, 2] {
        let field = views.get_mut(&ViewId::Shading).unwrap().field_mut(3, n);
        field.unwrap().false_color = FalseColor::Off;
    }
    assert_eq!(again.state().views, views, "the rest of the view stays");
    let alerts = again.state().alerts;
    assert_eq!(alerts[0].code, AlertCode::SettingsIncomplete);
    assert!(again.stored().would_lose(&path));
    let source = |m: &Switcher| {
        let layout = &m.state().views[&ViewId::Shading];
        layout.areas[3].fields[8].source.clone()
    };
    for m in [&mut m, &mut again] {
        send(m, 1, "divide", divide(3));
    }
    assert!(source(&m).is_some());
    assert_eq!(source(&again), source(&m));
    assert_eq!(colour(&again, (3, 8)), "off");
}

/// The settings of a newer vswitcher can have more of them. They are kept, and so is what they speak of.
#[test]
fn the_file_of_a_lut_that_is_not_taken_stays() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("vswitcher.json");
    let mut stored = switcher().stored();
    let ids: Vec<_> = (0..=MAX_LUTS).map(|n| format!("lut-{n:02}")).collect();
    stored.luts = ids.iter().map(|id| lut(id, "Look")).collect();
    let grey = table([0.5; 3]);
    let tables = ids.iter().map(|id| (id.clone(), grey.clone()));
    stored.lut_tables = Arc::new(tables.collect());
    LutFiles::beside(&path).write(&stored.lut_tables).unwrap();
    stored.save(&path).unwrap();

    let (again, mut files, [unread, left_out]) = start(&path);
    assert_eq!((unread.len(), left_out.len()), (0, 1), "{left_out:?}");
    assert_eq!(again.state().luts.len(), MAX_LUTS);
    store(&again, &mut files, &path);
    let file = |id: &String| path.with_extension("luts").join(format!("{id}.json"));
    assert!(ids.iter().map(file).all(|file| file.exists()));
}

#[test]
fn what_is_written_into_the_settings_leads_to_no_other_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("vswitcher.json");
    let secret = folder.path().join("secret.json");
    fs::write(&secret, "no table").unwrap();
    fs::create_dir(path.with_extension("luts")).unwrap();
    let mut files = LutFiles::beside(&path);
    let (tables, left_out) = files.read(&[lut("../secret", "Look")]);
    assert_eq!((tables.len(), left_out.len()), (0, 1));
    assert!(secret.exists(), "it was put aside");
}
