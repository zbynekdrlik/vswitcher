//! What a source looks like. One rule for the program, the preview and the fields of the views.

use vs_api::{SceneItem, SourceId, SourceKind, State};

use crate::scenes;

/// A picture before it is mixed: a camera, or black without one, and what lies over it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub camera: Option<SourceId>,
    /// From below.
    pub over: Vec<Over>,
}

/// A page or an NDI source over the picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Over {
    pub source: SourceId,
    /// How much of it, out of [`Over::FULL`].
    pub level: u32,
}

impl Over {
    pub const FULL: u32 = 1 << 16;

    /// The whole of it.
    pub fn full(source: SourceId) -> Self {
        Self {
            source,
            level: Self::FULL,
        }
    }
}

impl Look {
    /// A camera with nothing over it.
    pub fn camera(id: SourceId) -> Self {
        Self {
            camera: Some(id),
            over: Vec::new(),
        }
    }

    /// The whole of CG over black, whether it is on or not: it is looked at before it goes on air.
    pub fn cg(state: &State) -> Self {
        let items = state.scenes.get(&SourceId::new(SourceId::CG));
        let items = items.into_iter().flatten();
        Self {
            camera: None,
            over: items.map(|item| Over::full(item.source.clone())).collect(),
        }
    }

    /// What is seen of the scene of a source, without CG. None when the state does not have the source.
    pub fn of(id: &SourceId, state: &State) -> Option<Self> {
        let kind = |id: &SourceId| {
            let source = state.sources.iter().find(|s| s.id == *id);
            source.map(|source| source.kind)
        };
        kind(id)?;
        let usual = || scenes::usual(id);
        let items = state.scenes.get(id).cloned().unwrap_or_else(usual);
        Some(Self::seen(&items, kind, &[]))
    }

    /// What is in the program with CG as it is switched, for whoever reads the state. A fade counts as its end.
    pub fn of_program(state: &State) -> Self {
        let kind = |id: &SourceId| {
            let source = state.sources.iter().find(|s| s.id == *id);
            source.map(|source| source.kind)
        };
        let cg = SourceId::new(SourceId::CG);
        let cg = state.scenes.get(&cg).into_iter().flatten();
        let is_on = |item: &&SceneItem| {
            let layer = state.cg.get(&item.source);
            layer.is_some_and(|layer| layer.state.is_on())
        };
        let cg = cg.filter(is_on);
        let cg: Vec<_> = cg.map(|item| Over::full(item.source.clone())).collect();
        let usual = || scenes::usual(&state.program);
        let items = state.scenes.get(&state.program).cloned();
        Self::seen(&items.unwrap_or_else(usual), kind, &cg)
    }

    /// What is seen of the sources in a scene. A camera fills the picture, so nothing is seen of what is under it.
    /// `cg` is what is seen of CG where it lies.
    pub(crate) fn seen(
        items: &[SceneItem],
        kind: impl Fn(&SourceId) -> Option<SourceKind>,
        cg: &[Over],
    ) -> Self {
        let mut look = Self::default();
        for SceneItem { source, .. } in items.iter().filter(|item| item.on) {
            match kind(source) {
                Some(SourceKind::Camera) => look = Self::camera(source.clone()),
                Some(SourceKind::Page | SourceKind::Ndi) => {
                    look.over.push(Over::full(source.clone()));
                }
                // Besides them only CG can be in a scene.
                _ => look.over.extend_from_slice(cg),
            }
        }
        look
    }
}
