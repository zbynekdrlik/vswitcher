//! The rules of the screens, with the state of a real vswitcher. How they are drawn is tested in browsers
//! (`e2e`).

mod away;
mod control;
mod layouts;
mod luts;
mod multiview;
mod scenes;
mod settings;
mod status;
mod strih;

use vs_ui::version::is_old;

#[test]
fn a_page_of_another_version_loads_itself_again_but_once() {
    assert!(!is_old("0.9.0", "0.9.0", None));
    assert!(is_old("0.9.0", "0.10.0", None));
    assert!(is_old("0.9.0", "0.10.0", Some("0.9.1")));
    assert!(!is_old("0.9.0", "0.10.0", Some("0.10.0")));
}
