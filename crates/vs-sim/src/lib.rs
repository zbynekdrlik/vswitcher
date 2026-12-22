//! A vswitcher without pictures: the real server and the real mixing logic, and sources that only
//! pretend. The Companion module and the other clients are made against it.

mod control;
mod owner;

use vs_api::{SourceId, SourceKind};
use vs_core::{Setup, SourceDef};

pub use control::{Control, SetSignal, router as control_router};
pub use owner::{Simulator, start};

/// The sources of a strih, as on strih-snv on 22.12.2026.
pub fn strih(box_name: &str) -> Setup {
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
        version: env!("CARGO_PKG_VERSION").into(),
        rate: 30,
        sources,
        program: SourceId::from("cam1"),
        preview: SourceId::from("cam2"),
        moderatori: SourceId::from("cam3"),
        grading: SourceId::from("cam1"),
    }
}
