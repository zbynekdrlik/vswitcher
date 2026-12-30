//! A vswitcher without pictures: the real server and the real mixing logic, and sources that only
//! pretend. The Companion module and the other clients are made against it.

mod control;
mod owner;
mod recorder;
mod strih;
mod tone;

use vs_api::{Show, SourceKind};
use vs_core::Setup;

pub use control::{Control, SetSignal, router as control_router};
pub use owner::{Simulator, start};
pub use strih::Strih;
pub use tone::tone;

/// The simulator's own set-up: the sources of a strih under the simulator's version, and one output.
pub fn strih(box_name: &str) -> Setup {
    let mut setup = vs_desk::strih(box_name, env!("CARGO_PKG_VERSION"));
    setup.outputs.insert("HDMI-1".into(), Show::Program);
    for source in &mut setup.sources {
        source.address = match source.kind {
            SourceKind::Page => format!("http://{}.example/", source.id),
            SourceKind::Ndi => format!("RESOLUME ({})", source.name),
            _ => continue,
        };
    }
    setup
}
