//! A live picture from the strih: how it goes, and what is said while there is none.

use wstack_view::page::Shown;
use wstack_view::rules::Why;

/// Whether what is drawn is the picture of now.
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
/// this vswitcher has none. `is_long` when it should have come already, and `what` is not given now, when it is that.
pub fn without_picture(why: Why, detail: &str, is_long: bool, what: &str) -> Option<String> {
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
        Why::NoWriter => return Some(format!("vswitcher teraz {what} nedáva.")),
        Why::Refused => return Some(format!("Živý obraz sa nedá ukázať: {detail}")),
        Why::Stalled => "Živý obraz stojí.",
    };
    Some(words.into())
}
