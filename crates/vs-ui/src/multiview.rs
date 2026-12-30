//! The multiview on the control screen: what is in its fields.

use vs_api::*;
use vs_look::{Caption, Fill, Mark, faces, spots};

use crate::control::Look;

/// A field of the multiview, as it is without its picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// As `vs_hand` counts them.
    pub number: usize,
    /// What a click is about, as in the window of the strih: of fields that lie over each other the first one gets it.
    /// `None` when there is nothing to choose.
    pub source: Option<SourceId>,
    pub name: String,
    /// When it is the picture of the stream: whether it is live.
    pub live: Option<Live>,
    pub look: Look,
    /// In percent of the picture: from the left and the top, and how wide and high it is.
    pub place: [f64; 4],
}

impl Field {
    /// Its class in the style sheet. The frame of the stream says whether it is live, and nothing else.
    pub fn class(&self) -> &'static str {
        match self.live {
            None => self.look.class(),
            Some(Live::Yes) => "stream is-live",
            Some(Live::No) => "stream not-live",
            Some(Live::Unknown) => "stream maybe-live",
        }
    }
}

/// The size of the multiview and its fields.
#[derive(Clone, Debug, PartialEq)]
pub struct Multiview {
    pub width: u32,
    pub height: u32,
    pub fields: Vec<Field>,
}

/// None when this vswitcher has no multiview.
pub fn multiview(state: &State) -> Option<Multiview> {
    let layout = state.views.get(&ViewId::Multiview)?;
    let (width, height) = (layout.width, layout.height);
    let faces = faces(&spots(layout), state, |_| Fill::Unseen);
    let fields = faces.into_iter().enumerate().map(|(number, face)| {
        let part = |length: u32, whole: u32| f64::from(length) * 100.0 / f64::from(whole.max(1));
        let spot = &face.spot;
        let middle = |start: u32, length: u32| f64::from(start) + f64::from(length) / 2.0;
        let (x, y) = (middle(spot.x, spot.width), middle(spot.y, spot.height));
        let clicked = vs_hand::field_at(layout, x, y).map(|(_, source)| source);
        let live = match face.caption {
            Some(Caption::Stream(live, _)) => Some(live),
            _ => None,
        };
        Field {
            number,
            source: clicked.filter(|id| vs_hand::picked(id, state).is_some()),
            name: match face.caption {
                Some(
                    Caption::Tag(name)
                    | Caption::Name(name)
                    | Caption::Lost(name)
                    | Caption::Stream(_, name),
                ) => name,
                None if spot.shows_status() => "Stav".into(),
                None => String::new(),
            },
            live,
            look: match face.mark {
                Some(Mark::Program) => Look::Program,
                Some(Mark::Preview) => Look::Preview,
                None => Look::Plain,
            },
            place: [
                part(spot.x, width),
                part(spot.y, height),
                part(spot.width, width),
                part(spot.height, height),
            ],
        }
    });
    Some(Multiview {
        width,
        height,
        fields: fields.collect(),
    })
}

/// Whether the multiview says itself what is in program and in preview.
pub fn shows_on_air(state: &State) -> bool {
    let layout = state.views.get(&ViewId::Multiview);
    let spots = layout.map(spots).unwrap_or_default();
    let shows = |what: &str| {
        // One of many in its area says only that it is the program.
        let mut alone = spots.iter().filter(|spot| spot.is_alone);
        alone.any(|spot| spot.source.as_ref().is_some_and(|id| id.as_str() == what))
    };
    shows("program") && shows("preview")
}
