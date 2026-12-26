use std::collections::BTreeMap;

use vs_api::{NdiSetting, Show, SourceId, SourceKind};

/// A source vswitcher knows from its start.
#[derive(Clone, Debug)]
pub struct SourceDef {
    pub id: SourceId,
    pub name: String,
    pub kind: SourceKind,
    /// Of a page or an NDI source. Empty, it is not used.
    pub address: String,
    /// How large a page is drawn or the picture of a camera is made, in percent.
    pub zoom: u32,
    /// Whether the camera under an NDI source is seen where its picture covers nothing.
    pub transparent: bool,
}

impl SourceDef {
    pub fn new(id: &str, name: &str, kind: SourceKind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            address: String::new(),
            zoom: 100,
            transparent: true,
        }
    }

    pub(crate) fn is_page(&self) -> bool {
        self.kind == SourceKind::Page
    }

    pub(crate) fn is_ndi(&self) -> bool {
        self.kind == SourceKind::Ndi
    }

    pub(crate) fn is_camera(&self) -> bool {
        self.kind == SourceKind::Camera
    }

    /// Whether it comes from an address that can be set.
    pub(crate) fn has_address(&self) -> bool {
        matches!(self.kind, SourceKind::Page | SourceKind::Ndi)
    }
}

/// What vswitcher starts with.
#[derive(Clone, Debug)]
pub struct Setup {
    pub box_name: String,
    pub version: String,
    /// Frames per second of the grid.
    pub rate: u32,
    pub sources: Vec<SourceDef>,
    pub program: SourceId,
    pub preview: SourceId,
    /// The camera in Moderatori.
    pub moderatori: SourceId,
    /// The page or the NDI source over that camera.
    pub moderatori_over: SourceId,
    /// The pages and the NDI sources that have a scene, as each camera has one.
    pub scenes: Vec<SourceId>,
    /// The sources of CG, from below. All are off.
    pub cg: Vec<SourceId>,
    pub grading: SourceId,
    /// The outputs to screens by their connectors, and what they show at the first start.
    pub outputs: BTreeMap<String, Show>,
    /// The outputs over NDI at the first start.
    pub ndi: Vec<NdiSetting>,
}
