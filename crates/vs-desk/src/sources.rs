use std::collections::BTreeMap;

use vs_api::{SourceId, SourceKind};
use vs_core::{Setup, SourceDef};

/// The sources of a strih, as on strih-snv on 22.12.2026.
pub fn strih(box_name: &str, version: &str) -> Setup {
    let mut sources: Vec<SourceDef> = (1..=7)
        .map(|n| SourceDef::new(&format!("cam{n}"), &format!("Cam {n}"), SourceKind::Camera))
        .collect();
    sources.extend([
        SourceDef::new("moderatori", "Moderatori", SourceKind::Composition),
        SourceDef::new("bible", "Bible", SourceKind::Page),
        SourceDef::new("camera-info", "Camera info", SourceKind::Page),
        SourceDef::new("ableset", "Ableset", SourceKind::Page),
    ]);
    Setup {
        box_name: box_name.into(),
        version: version.into(),
        rate: 30,
        sources,
        program: SourceId::from("cam1"),
        preview: SourceId::from("cam2"),
        moderatori: SourceId::from("cam3"),
        grading: SourceId::from("cam1"),
        // Which connectors there are, is said at the start.
        outputs: BTreeMap::new(),
    }
}
