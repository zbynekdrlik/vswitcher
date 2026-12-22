use vs_api::{Signal, SourceId, State};

use crate::Spot;

/// What a field shows besides its picture. Two equal faces look the same.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Face {
    pub spot: Spot,
    pub fill: Fill,
    pub mark: Option<Mark>,
    /// `None` for a field without a source.
    pub caption: Option<Caption>,
}

/// What the field is filled with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// The picture of its source.
    Picture,
    /// Its source has no picture.
    Missing,
    /// It has no source.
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
    /// In the corner of the fields that always show the preview or the program.
    Tag(String),
    /// Under the picture of a source.
    Name(String),
    /// The same for a source whose picture stands still because nothing comes any more.
    Lost(String),
}

/// What every field shows now. `has_picture` knows it for the ids that a layout can have.
pub fn faces(spots: &[Spot], state: &State, has_picture: impl Fn(&SourceId) -> bool) -> Vec<Face> {
    let face = |spot: &Spot| {
        let Some(source) = &spot.source else {
            return Face {
                spot: spot.clone(),
                fill: Fill::Free,
                mark: None,
                caption: None,
            };
        };
        let (mark, caption) = match source.as_str() {
            "preview" => (Some(Mark::Preview), tag("NÁHĽAD", &state.preview, state)),
            "program" => (Some(Mark::Program), tag("PROGRAM", &state.program, state)),
            _ => (mark(source, state), name_of(source, state)),
        };
        Face {
            spot: spot.clone(),
            fill: if has_picture(source) {
                Fill::Picture
            } else {
                Fill::Missing
            },
            mark,
            caption: Some(caption),
        }
    };
    spots.iter().map(face).collect()
}

fn tag(what: &str, source: &SourceId, state: &State) -> Caption {
    Caption::Tag(format!("{what} · {}", name(source, state)))
}

fn name_of(source: &SourceId, state: &State) -> Caption {
    let name = name(source, state);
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
        "grading" => return "Grading".into(),
        "cg" => return "CG".into(),
        _ => {}
    }
    let known = state.sources.iter().find(|s| s.id == *source);
    known.map_or_else(|| source.to_string(), |s| s.name.clone())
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
