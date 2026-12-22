//! A vswitcher without pictures: the real server and the real mixing logic, and sources that only
//! pretend. The Companion module and the other clients are made against it.

mod control;
mod owner;

use vs_api::Show;
use vs_core::Setup;

pub use control::{Control, SetSignal, router as control_router};
pub use owner::{Simulator, start};

/// The simulator's own set-up: the sources of a strih under the simulator's version, and one output.
pub fn strih(box_name: &str) -> Setup {
    let mut setup = vs_desk::strih(box_name, env!("CARGO_PKG_VERSION"));
    setup.outputs.insert("HDMI-1".into(), Show::Program);
    setup
}
