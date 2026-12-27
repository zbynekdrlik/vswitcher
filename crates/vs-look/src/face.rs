use vs_api::{FalseColor, Signal, SourceId, SourceKind, State};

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
}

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
        // A page that stands still has a picture too, the last one, and its caption says so.
        let is_well = fill == Fill::Picture && !matches!(caption, Caption::Lost(_));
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
    let mut name = name(source, state);
    if let Some(mark) = false_colour::mark(false_color) {
        name = format!("{name} · {mark}");
    }
    let lost = |s: &&vs_api::Source| s.id == *source && s.signal == Signal::Lost;
    if state.sources.iter().any(|s| lost(&s)) {
        Caption::Lost(format!("{name} · bez signálu"))
    } else {
        Caption::Name(name)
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

/// Whether the source is on air, also inside a composition or while it fades out, or in preview.
fn mark(source: &SourceId, state: &State) -> Option<Mark> {
    let on_air = *source == state.program
        || state.transition.from.as_ref() == Some(source)
        || state.tally.program.contains(source);
    if on_air {
        Some(Mark::Program)
    } else if *source == state.preview || state.tally.preview.contains(source) {
        Some(Mark::Preview)
    } else {
        None
    }
}
