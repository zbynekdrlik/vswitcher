//! Which cameras the pages can have.

use std::collections::BTreeSet;

use vs_api::{Signal, SourceId, SourceKind, State};

/// The cameras that were given to the server already. Each stays: its picture costs next to nothing while nobody looks.
#[derive(Debug, Default)]
pub(crate) struct Cameras(BTreeSet<SourceId>);

impl Cameras {
    /// Those that came for the first time. One that was left at home gets nothing.
    pub(crate) fn newcomers(&mut self, state: &State) -> Vec<SourceId> {
        let cameras = state.sources.iter().filter(|source| {
            source.kind == SourceKind::Camera && matches!(source.signal, Signal::Ok | Signal::Late)
        });
        let cameras = cameras.map(|source| source.id.clone());
        cameras.filter(|id| self.0.insert(id.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use vs_core::Switcher;

    use super::*;

    #[test]
    fn each_camera_is_there_from_its_first_picture_on_and_only_once() {
        let mut state = Switcher::new(vs_desk::strih("test", "0")).unwrap().state();
        for source in &mut state.sources {
            source.signal = Signal::Off;
        }
        let mut signal = |id: &str, signal| {
            let mut sources = state.sources.iter_mut();
            sources.find(|one| one.id.as_str() == id).unwrap().signal = signal;
            state.clone()
        };
        let mut cameras = Cameras::default();
        assert_eq!(cameras.newcomers(&signal("bible", Signal::Ok)), []);
        assert_eq!(cameras.newcomers(&signal("cam3", Signal::Lost)), []);
        assert_eq!(
            cameras.newcomers(&signal("cam4", Signal::Ok)),
            ["cam4".into()]
        );
        assert_eq!(cameras.newcomers(&signal("cam4", Signal::Lost)), []);
        signal("cam1", Signal::Late);
        let both = signal("cam4", Signal::Ok);
        assert_eq!(cameras.newcomers(&both), ["cam1".into()]);
        assert_eq!(cameras.newcomers(&both), []);
    }
}
