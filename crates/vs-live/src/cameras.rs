//! Which cameras the pages can have.

use std::collections::BTreeSet;

use vs_api::{SourceId, SourceKind, State};

/// The cameras that were given to the server already. Each stays: its picture costs next to nothing while nobody looks.
/// One without a signal is among them from the start too: the card is opened for each, and a recording that runs loses
/// pictures then. That must not happen when a camera is switched on in the middle of it.
#[derive(Debug, Default)]
pub(crate) struct Cameras(BTreeSet<SourceId>);

impl Cameras {
    /// Those that were not there before.
    pub(crate) fn newcomers(&mut self, state: &State) -> Vec<SourceId> {
        let sources = state.sources.iter();
        let cameras = sources.filter(|source| source.kind == SourceKind::Camera);
        let cameras = cameras.map(|source| source.id.clone());
        cameras.filter(|id| self.0.insert(id.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use vs_api::Signal;
    use vs_core::Switcher;

    use super::*;

    #[test]
    fn each_camera_is_there_from_the_start_and_only_once() {
        let mut state = Switcher::new(vs_desk::strih("test", "0")).unwrap().state();
        for source in &mut state.sources {
            source.signal = Signal::Off;
        }
        let all = ["cam1", "cam2", "cam3", "cam4", "cam5", "cam6", "cam7"].map(SourceId::from);
        let mut cameras = Cameras::default();
        assert_eq!(cameras.newcomers(&state), all);
        state.sources[0].signal = Signal::Ok;
        assert_eq!(cameras.newcomers(&state), []);
        // The engine was started again with one more.
        let mut more = state.sources[0].clone();
        more.id = "cam8".into();
        state.sources.push(more);
        assert_eq!(cameras.newcomers(&state), ["cam8".into()]);
    }
}
