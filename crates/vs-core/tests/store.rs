//! Settings and layouts survive a stop.

use std::fs;
use std::path::PathBuf;

use vs_api::*;
use vs_core::*;

fn setup() -> Setup {
    let camera = |n: u32| SourceDef::new(&format!("cam{n}"), "Cam", SourceKind::Camera);
    let page = |id: &str| SourceDef::new(id, id, SourceKind::Page);
    let mut sources: Vec<SourceDef> = (1..=7).map(camera).collect();
    sources.extend(["bible", "camera-info", "ableset"].map(page));
    sources.push(SourceDef::new("moderatori", "M", SourceKind::Composition));
    Setup {
        box_name: "test".into(),
        version: "0.0.0".into(),
        rate: 30,
        sources,
        program: "cam1".into(),
        preview: "cam2".into(),
        moderatori: "cam3".into(),
        grading: "program".into(),
    }
}

/// A directory of its own for each test, gone at its end.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("vs-core-{name}-{}", std::process::id()));
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("deeper").join("mixer.json")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn what_was_set_comes_back() {
    let dir = Dir::new("back");
    let mut m = Mixer::new(setup()).unwrap();
    let mut s = m.settings();
    s.fade_ms = 700;
    s.names[0].name = "Ľavá".into();
    m.set_settings(s).unwrap();
    let mut crew = m.state().views[&ViewId::Crew].clone();
    crew.areas[3].fields[0] = Field::of("cam4");
    m.set_view(ViewId::Crew, crew).unwrap();
    m.stored().save(&dir.file()).unwrap();
    m.stored().save(&dir.file()).unwrap();

    let mut again = Mixer::new(setup()).unwrap();
    let stored = Stored::load(&dir.file()).unwrap().unwrap();
    again.restore(stored).unwrap();
    assert_eq!(again.stored(), m.stored());
    assert_eq!(again.state().sources[0].name, "Ľavá");
    assert!(!dir.file().with_extension("new").exists());
}

#[test]
fn nothing_stored_is_no_error() {
    assert_eq!(Stored::load(&Dir::new("none").file()).unwrap(), None);
}

#[test]
fn a_damaged_file_is_named() {
    let dir = Dir::new("damaged");
    fs::create_dir_all(dir.file().parent().unwrap()).unwrap();
    fs::write(dir.file(), "{").unwrap();
    let e = Stored::load(&dir.file()).unwrap_err();
    assert!(matches!(e, StoreError::Damaged { .. }));
    assert!(e.to_string().contains("mixer.json"));
}

#[test]
fn a_place_that_cannot_be_written_or_read_is_named() {
    let dir = Dir::new("place");
    fs::create_dir_all(dir.file()).unwrap();
    let stored = Mixer::new(setup()).unwrap().stored();
    assert!(matches!(
        stored.save(&dir.file()),
        Err(StoreError::Io { .. })
    ));
    assert!(matches!(
        Stored::load(&dir.file()),
        Err(StoreError::Io { .. })
    ));
}

#[test]
fn stored_things_that_no_longer_fit_are_refused() {
    let mut m = Mixer::new(setup()).unwrap();
    let before = m.stored();
    let mut wrong_view = before.clone();
    let views = wrong_view.views.get_mut(&ViewId::Crew).unwrap();
    views.areas[0].fields[0] = Field::of("cam9");
    let mut wrong_name = before.clone();
    wrong_name.settings.names[0].id = "cam9".into();
    for wrong in [wrong_view, wrong_name] {
        assert!(m.restore(wrong).is_err());
    }
    assert_eq!(m.stored(), before);
}
