use std::collections::BTreeMap;

use vs_api::{NdiSetting, SourceId, SourceKind};
use vs_core::{Setup, SourceDef};

/// The sources of a strih, as on strih-snv on 22.12.2026. Where the pages and the NDI sources come from is
/// in the settings, because each strih has its own.
pub fn strih(box_name: &str, version: &str) -> Setup {
    let mut sources: Vec<SourceDef> = (1..=7)
        .map(|n| SourceDef::new(&format!("cam{n}"), &format!("Cam {n}"), SourceKind::Camera))
        .collect();
    sources.extend([
        SourceDef::new("moderatori", "Moderatori", SourceKind::Composition),
        SourceDef::new("bible", "Bible", SourceKind::Page),
        SourceDef::new("camera-info", "Camera info", SourceKind::Page),
        SourceDef::new("ableset", "Ableset", SourceKind::Page),
        SourceDef::new("presenter", "Presenter", SourceKind::Page),
        SourceDef::new("moderatori-page", "Moderatori – stránka", SourceKind::Page),
        SourceDef::new("moderatori-ndi", "Moderatori – NDI", SourceKind::Ndi),
        SourceDef::new("sp-program", "SP-program", SourceKind::Ndi),
    ]);
    Setup {
        box_name: box_name.into(),
        version: version.into(),
        rate: 30,
        sources,
        program: SourceId::from("cam1"),
        preview: SourceId::from("cam2"),
        moderatori: SourceId::from("cam3"),
        moderatori_over: SourceId::from("moderatori-page"),
        scenes: ["bible", "camera-info", "ableset"]
            .map(SourceId::from)
            .into(),
        cg: ["sp-program", "presenter"].map(SourceId::from).into(),
        grading: SourceId::from("cam1"),
        // Which connectors there are, is said at the start.
        outputs: BTreeMap::new(),
        ndi: [
            ("program", "2ME PGM", "program"),
            ("preview", "2ME PVW", "preview"),
            ("crew", "interkom", "crew"),
            ("grading", "Grading", "grading"),
            ("multiview", "MULTIVIEW", "multiview"),
        ]
        .map(|(id, name, show)| NdiSetting {
            id: id.into(),
            name: name.into(),
            show: show.into(),
            // OBS sends these names from the same computer until it is replaced.
            on: false,
        })
        .into(),
    }
}
