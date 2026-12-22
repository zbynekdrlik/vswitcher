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
        self.0.join("deeper").join("vswitcher.json")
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
    let mut m = Switcher::new(setup()).unwrap();
    let mut s = m.settings();
    s.fade_ms = 700;
    s.names[0].name = "Ľavá".into();
    m.set_settings(s).unwrap();
    let mut crew = m.state().views[&ViewId::Crew].clone();
    crew.areas[3].fields[0] = Field::of("cam4");
    m.set_view(ViewId::Crew, crew).unwrap();
    m.stored().save(&dir.file()).unwrap();
    m.stored().save(&dir.file()).unwrap();

    let mut again = Switcher::new(setup()).unwrap();
    let stored = Stored::load(&dir.file()).unwrap().unwrap();
    assert_eq!(again.restore(stored), []);
    assert_eq!(again.state().alerts, []);
    assert_eq!(again.stored(), m.stored());
    assert_eq!(again.state().sources[0].name, "Ľavá");
    assert!(!dir.file().with_extension("new").exists());
}

#[test]
fn nothing_stored_is_no_error() {
    assert_eq!(Stored::load(&Dir::new("none").file()).unwrap(), None);
}

#[test]
fn a_damaged_file_is_named_and_put_aside() {
    let dir = Dir::new("damaged");
    fs::create_dir_all(dir.file().parent().unwrap()).unwrap();
    fs::write(dir.file(), "{").unwrap();
    let e = Stored::load(&dir.file()).unwrap_err();
    assert!(matches!(e, StoreError::Damaged { .. }));
    assert!(e.to_string().contains("vswitcher.json"));
    let aside = fs::read_to_string(dir.file().with_extension("damaged"));
    assert_eq!(aside.unwrap(), "{");
    assert_eq!(Stored::load(&dir.file()).unwrap(), None);
}

#[test]
fn a_place_that_cannot_be_written_or_read_is_named() {
    let dir = Dir::new("place");
    fs::create_dir_all(dir.file()).unwrap();
    let stored = Switcher::new(setup()).unwrap().stored();
    assert!(matches!(
        stored.save(&dir.file()),
        Err(StoreError::Io { .. })
    ));
    assert!(matches!(
        Stored::load(&dir.file()),
        Err(StoreError::Io { .. })
    ));
}

/// A vswitcher that does not start is worse than one with a part of the settings.
#[test]
fn what_no_longer_fits_is_left_out_and_the_operator_is_told() {
    let mut old = Switcher::new(setup()).unwrap();
    let mut s = old.settings();
    s.names[0].name = "Ľavá".into();
    s.fade_ms = 700;
    old.set_settings(s).unwrap();
    let mut stored = old.stored();
    let start = Switcher::new(setup()).unwrap().stored();
    stored.settings.names[1].id = "cam9".into();
    let crew = stored.views.get_mut(&ViewId::Crew).unwrap();
    crew.areas[0].fields[0] = Field::of("cam9");
    let shading = stored.views.get_mut(&ViewId::Shading).unwrap();
    shading.areas[0].fields[0] = Field::of("cam7");
    let shading = shading.clone();

    let mut m = Switcher::new(setup()).unwrap();
    let unknown = || CommandError::UnknownSource("cam9".into());
    assert_eq!(m.restore(stored), [unknown(), unknown()]);
    let state = m.state();
    assert_eq!(state.sources[0].name, "Ľavá");
    assert_eq!(state.views[&ViewId::Shading], shading);
    assert_eq!(state.views[&ViewId::Crew], start.views[&ViewId::Crew]);
    assert_eq!(m.settings().fade_ms, 700);
    assert_eq!(state.alerts.len(), 1);
    assert_eq!(state.alerts[0].code, AlertCode::SettingsIncomplete);

    m.set_view(ViewId::Crew, shading).unwrap();
    assert_eq!(m.state().alerts, [], "the operator has set them again");
}

#[test]
fn a_length_that_no_longer_fits_is_left_out() {
    let mut m = Switcher::new(setup()).unwrap();
    let mut stored = m.stored();
    (stored.settings.fade_ms, stored.settings.cg_fade_ms) = (99_999, 200);
    assert_eq!(m.restore(stored).len(), 1);
    assert_eq!((m.settings().fade_ms, m.settings().cg_fade_ms), (500, 200));
    m.set_settings(m.settings()).unwrap();
    assert_eq!(m.state().alerts, []);
}
