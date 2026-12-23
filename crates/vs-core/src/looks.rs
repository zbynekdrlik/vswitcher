//! What a source looks like. One rule for the program, the preview and the fields of the views.

use vs_api::{CgLayer, Moderatori, SourceId, SourceKind, State};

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

/// The layers of CG from below, and the sources that are in them.
pub(crate) const CG: [(CgLayer, &str); 2] = [
    (CgLayer::SpProgram, "sp-program"),
    (CgLayer::Presenter, "presenter"),
];

impl Look {
    /// A camera with nothing over it.
    pub fn camera(id: SourceId) -> Self {
        Self {
            camera: Some(id),
            over: Vec::new(),
        }
    }

    /// The whole of CG over black, whether it is on or not: it is looked at before it goes on air.
    pub fn cg() -> Self {
        Self {
            camera: None,
            over: CG.map(|(_, id)| Over::full(id.into())).into(),
        }
    }

    /// What a source looks like, without CG. None when the state does not have it.
    pub fn of(id: &SourceId, state: &State) -> Option<Self> {
        let source = state.sources.iter().find(|s| s.id == *id)?;
        Some(Self::new(id, source.kind, &state.moderatori))
    }

    pub(crate) fn new(id: &SourceId, kind: SourceKind, moderatori: &Moderatori) -> Self {
        let (camera, over) = match kind {
            SourceKind::Camera => (Some(id), None),
            SourceKind::Composition => (Some(&moderatori.camera), moderatori.over.as_ref()),
            SourceKind::Page | SourceKind::Ndi => (None, Some(id)),
            SourceKind::Unknown => (None, None),
        };
        Self {
            camera: camera.cloned(),
            over: over.cloned().map(Over::full).into_iter().collect(),
        }
    }
}
