//! The screen that shows one camera large, for example to the operator of the cable camera. Nothing there cuts.

use vs_api::*;
use wstack_view::rules::Why;

use crate::control::{Look, tiles};
use crate::live;

/// The name of the screen in the address of the page. A camera can follow: `#kamera/cam4`.
pub const SCREEN: &str = "kamera";

/// The button of a camera.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub id: SourceId,
    pub name: String,
    /// Whether it is seen in the program or in the preview, also as a part of a scene.
    pub look: Look,
    pub signal: Signal,
}

/// The cameras that have a button on the control screen, in the same order. Without one all of them.
pub fn cameras(state: &State) -> Vec<Camera> {
    let find = |id: &SourceId| of(state, id);
    let with_button: Vec<_> = tiles(state)
        .iter()
        .filter_map(|tile| find(&tile.id))
        .collect();
    if !with_button.is_empty() {
        return with_button;
    }
    state
        .sources
        .iter()
        .filter_map(|source| find(&source.id))
        .collect()
}

/// `None` when it is no camera.
pub fn of(state: &State, id: &SourceId) -> Option<Camera> {
    let mut sources = state.sources.iter();
    let source = sources.find(|one| one.id == *id && one.kind == SourceKind::Camera)?;
    let look = if state.tally.program.contains(id) {
        Look::Program
    } else if state.tally.preview.contains(id) {
        Look::Preview
    } else {
        Look::Plain
    };
    Some(Camera {
        id: id.clone(),
        name: source.name.clone(),
        look,
        signal: source.signal,
    })
}

/// The camera that is shown: the one in the address, else the last one in this browser, else the first that has a
/// picture. One that is not there does not count.
pub fn chosen(state: &State, asked: Option<&str>, last: Option<&str>) -> Option<SourceId> {
    let wanted = [asked, last].into_iter().flatten();
    let mut wanted = wanted.filter_map(|id| of(state, &id.into()));
    let first = || {
        let all = cameras(state);
        let comes = |camera: &&Camera| vs_words::trouble(camera.signal).is_none();
        all.iter().find(comes).or(all.first()).cloned()
    };
    wanted.next().or_else(first).map(|camera| camera.id)
}

/// The camera in the address of the page.
pub fn asked(hash: &str) -> Option<&str> {
    let (screen, camera) = hash.strip_prefix('#')?.split_once('/')?;
    (screen == SCREEN && !camera.is_empty()).then_some(camera)
}

/// Whether the address opens this screen and does not say with which camera.
pub fn is_any(hash: &str) -> bool {
    hash.trim_end_matches('/').strip_prefix('#') == Some(SCREEN)
}

/// The part of the page's address that opens this camera.
pub fn address(camera: &SourceId) -> String {
    format!("#{SCREEN}/{camera}")
}

/// Where its live picture is.
pub fn picture(camera: &SourceId) -> String {
    format!("/api/v1/cameras/{camera}/live")
}

/// What people are told in the place of the picture while nothing comes from the camera itself. While it is recorded, its
/// last picture goes on coming to the page, and nobody may take that for a live one.
pub fn nothing_comes(camera: &Camera) -> Option<String> {
    matches!(camera.signal, Signal::Lost | Signal::Off)
        .then(|| format!("{} nedáva obraz.", camera.name))
}

/// What people are told while there is no live picture. `None` when it comes in a moment.
pub fn without_picture(why: Why, detail: &str, is_long: bool) -> Option<String> {
    match why {
        Why::NotThere | Why::Off => Some("Živý obraz je teraz vypnutý.".into()),
        why => live::without_picture(why, detail, is_long, "túto kameru"),
    }
}
