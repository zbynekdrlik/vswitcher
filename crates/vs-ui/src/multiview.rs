//! The multiview on the control screen: what is in its fields, and what is said while there is no picture.

use vs_api::*;
use vs_look::{Caption, Fill, Mark, faces, spots};
use wstack_view::page::Shown;
use wstack_view::rules::Why;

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

/// Whether what is drawn in the fields is the picture of now.
pub fn is_live(shown: &Shown) -> bool {
    shown.stream.is_some() && shown.why.is_none()
}

/// How old the picture is when it is drawn, in ms, over the last seconds. For measurements.
pub fn delay_ms(shown: &Shown) -> Option<f64> {
    let (middle, _) = shown.numbers.as_ref()?.delay?;
    Some(middle.round())
}

/// Whether the picture is on its way, which takes a moment.
pub fn comes(why: Option<Why>) -> bool {
    matches!(why, Some(Why::Connecting | Why::Starting))
}

/// What people are told while there is no live picture. `None` when there is nothing to tell: it comes in a moment, or
/// this vswitcher has none. `is_long` when it should have come already.
pub fn without_picture(why: Why, detail: &str, is_long: bool) -> Option<String> {
    let words = match why {
        why if is_long && comes(Some(why)) => "Na živý obraz sa stále čaká.",
        Why::Connecting | Why::Starting | Why::NotThere | Why::Off => return None,
        Why::NotSecure => "Živý obraz ide len na adrese, ktorá sa začína https://.",
        Why::NoDecoder => "Tento prehliadač nevie ukázať živý obraz, treba novší.",
        Why::NotThisCodec => "Tento prehliadač nevie rozbaliť živý obraz.",
        Why::OtherVersion => "Stránka je z inej verzie, treba ju načítať znova.",
        Why::NoServer => "Živý obraz neprichádza, skúša sa to znova.",
        Why::NotLoggedIn => "Na živý obraz sa treba znova prihlásiť.",
        Why::NoProgram => "Živý obraz na strihu nie je spustený.",
        Why::NoWriter => "vswitcher teraz multiview nedáva.",
        Why::Refused => return Some(format!("Živý obraz sa nedá ukázať: {detail}")),
        Why::Stalled => "Živý obraz stojí.",
    };
    Some(words.into())
}
