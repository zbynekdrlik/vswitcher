use vs_api::{CgPhase, FalseColor, Live, SceneItem, Signal, SourceId, SourceKind, State};

use crate::Spot;
use crate::false_colour;

/// What a field shows besides its picture. Two equal faces look the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    pub spot: Spot,
    pub fill: Fill,
    pub mark: Option<Mark>,
    /// `None` for a field without a source or with the status, and for a big one with a page: that says itself what it is.
    pub caption: Option<Caption>,
}

/// What the field is filled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// The picture of its source.
    Picture,
    /// Its source has no picture.
    Missing,
    /// Its source may have one, but not here.
    Unseen,
    /// It has no source, or it shows the status, which is laid over it.
    Free,
}

/// The colour of the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Preview,
    Program,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caption {
    /// In the corner of the big fields that show the preview, the program or the picture for shading.
    Tag(String),
    /// Under the picture of a source.
    Name(String),
    /// The same for a source whose picture stands still because nothing comes any more.
    Lost(String),
    /// In the corner of the picture that goes out to the people: what it is, and whether they see it.
    Stream(Live, String),
}

/// After the name of a source whose picture stands still.
const LOST: &str = " · bez signálu";

/// What every field shows now. `fill` knows it for the ids that a layout can have.
pub fn faces(spots: &[Spot], state: &State, fill: impl Fn(&SourceId) -> Fill) -> Vec<Face> {
    let face = |spot: &Spot| {
        let source = spot.source.as_ref().filter(|_| !spot.shows_status());
        let Some(source) = source else {
            return Face {
                spot: spot.clone(),
                fill: Fill::Free,
                mark: None,
                caption: None,
            };
        };
        let mark = match source.as_str() {
            "preview" => Some(Mark::Preview),
            "program" => Some(Mark::Program),
            _ => mark(source, state),
        };
        let fill = fill(source);
        let caption = caption(spot, source, state);
        // A page that stands still has a picture too, the last one, and its caption says so. So it is with one that
        // is the stream.
        let is_well = fill == Fill::Picture && matches!(caption, Caption::Name(_));
        let says_itself = spot.is_alone && is_well && is_page(source, state);
        Face {
            spot: spot.clone(),
            fill,
            mark,
            caption: (!says_itself).then_some(caption),
        }
    };
    spots.iter().map(face).collect()
}

/// The same for a view with nothing over its pictures. Only one that stands still says so: nobody can see it on the
/// picture, and it must not be taken for how the camera is now.
pub fn bare(faces: Vec<Face>, state: &State) -> Vec<Face> {
    let bare = |face: Face| {
        let source = face.spot.source.as_ref();
        let source = source.map(|source| behind(source, state));
        let lost = source.filter(|source| is_lost(source, state));
        let words = lost.map(|source| format!("{}{LOST}", name(source, state)));
        Face {
            mark: None,
            caption: words.map(Caption::Lost),
            ..face
        }
    };
    faces.into_iter().map(bare).collect()
}

/// The source that is in program, in preview or chosen for shading now, or the one itself.
fn behind<'a>(source: &'a SourceId, state: &'a State) -> &'a SourceId {
    match source.as_str() {
        "grading" if state.grading.source != *source => behind(&state.grading.source, state),
        "program" => &state.program,
        "preview" => &state.preview,
        _ => source,
    }
}

fn is_lost(source: &SourceId, state: &State) -> bool {
    let is = |s: &vs_api::Source| s.id == *source && s.signal == Signal::Lost;
    state.sources.iter().any(is)
}

fn caption(spot: &Spot, source: &SourceId, state: &State) -> Caption {
    let tag = match source.as_str() {
        "preview" => Some(("NÁHĽAD", &state.preview)),
        "program" => Some(("PROGRAM", &state.program)),
        "grading" => Some(("GRADING", &state.grading.source)),
        _ => None,
    };
    match tag.filter(|_| spot.is_alone) {
        Some((what, source)) => {
            let false_colour = false_colour::name(&spot.false_color, &state.luts);
            let false_colour = false_colour.map(|name| format!(" · {name}"));
            let name = name(source, state);
            Caption::Tag(format!(
                "{what} · {name}{}",
                false_colour.unwrap_or_default()
            ))
        }
        None => name_of(source, &spot.false_color, state),
    }
}

fn name_of(source: &SourceId, false_color: &FalseColor, state: &State) -> Caption {
    let stream = state.stream.as_ref().filter(|it| it.source == *source);
    let live = stream.map(|stream| stream.live);
    let mut name = match live {
        Some(Live::Yes) => "LIVE".into(),
        Some(Live::No) => "VÝSTUP STREAMU".into(),
        Some(Live::Unknown) => "VÝSTUP STREAMU · LIVE?".into(),
        None if is_layer(source, state) => format!("CG {}", name(source, state)),
        None => name(source, state),
    };
    if let Some(mark) = false_colour::mark(false_color) {
        name = format!("{name} · {mark}");
    }
    let is_lost = is_lost(source, state);
    if is_lost {
        name += LOST;
    }
    match live {
        Some(live) => Caption::Stream(live, name),
        None if is_lost => Caption::Lost(name),
        None => Caption::Name(name),
    }
}

/// The name people know the source by.
fn name(source: &SourceId, state: &State) -> String {
    match source.as_str() {
        "program" => return "PGM".into(),
        "preview" => return "PVW".into(),
        "grading" => return "Grading".into(),
        "cg" => return "CG".into(),
        _ => {}
    }
    let known = state.sources.iter().find(|s| s.id == *source);
    known.map_or_else(|| source.to_string(), |s| s.name.clone())
}

fn is_page(source: &SourceId, state: &State) -> bool {
    let is = |s: &vs_api::Source| s.id == *source && s.kind == SourceKind::Page;
    state.sources.iter().any(is)
}

/// Whether the source is there only to lie over others: it is in CG and has no scene of its own.
pub fn is_layer(source: &SourceId, state: &State) -> bool {
    let cg = state.scenes.get(&SourceId::new(SourceId::CG));
    let is_in_cg = cg.is_some_and(|items| items.iter().any(|item| item.source == *source));
    is_in_cg && !state.scenes.contains_key(source)
}

/// Whether something of this source of CG is seen in the program.
fn is_layer_on_air(source: &SourceId, state: &State) -> bool {
    let layer = state.cg.get(source).map(|layer| layer.state);
    let is_seen = matches!(
        layer,
        Some(CgPhase::FadingIn | CgPhase::On | CgPhase::FadingOut)
    );
    let on_air = [Some(&state.program), state.transition.from.as_ref()];
    is_seen && on_air.into_iter().flatten().any(|id| shows_cg(id, state))
}

/// Whether CG is seen in the scene of a source: it is on there and no camera lies over it.
fn shows_cg(id: &SourceId, state: &State) -> bool {
    let Some(items) = state.scenes.get(id) else {
        // Without a scene the source is alone, with CG over it.
        return true;
    };
    let is_camera = |item: &&SceneItem| {
        let source = state.sources.iter().find(|s| s.id == item.source);
        source.is_some_and(|source| source.kind == SourceKind::Camera)
    };
    let from_above = items.iter().rev().filter(|item| item.on);
    let mut over_the_camera = from_above.take_while(|item| !is_camera(item));
    over_the_camera.any(|item| item.source.as_str() == SourceId::CG)
}

/// Whether the source is on air, also inside a composition or while it fades out, or in preview.
fn mark(source: &SourceId, state: &State) -> Option<Mark> {
    let on_air = *source == state.program
        || state.transition.from.as_ref() == Some(source)
        || state.tally.program.contains(source)
        || is_layer_on_air(source, state);
    if on_air {
        Some(Mark::Program)
    } else if *source == state.preview || state.tally.preview.contains(source) {
        Some(Mark::Preview)
    } else {
        None
    }
}
