//! vswitcher as it is on a strih.

use vs_api::*;
use vs_core::Switcher;

/// It has pictures of all cameras.
pub fn switcher() -> Switcher {
    let mut setup = vs_desk::strih("strih-test", "0.9.0");
    setup.outputs = [("HDMI-1".to_string(), Show::Program)].into();
    let mut switcher = Switcher::new(setup).unwrap();
    for n in 1..=7 {
        let camera = SourceId::new(format!("cam{n}"));
        switcher.set_signal(&camera, Signal::Ok).unwrap();
    }
    switcher
}

pub fn state() -> State {
    switcher().state()
}

pub fn ids(names: &[&str]) -> Vec<SourceId> {
    names.iter().map(|name| SourceId::from(*name)).collect()
}
