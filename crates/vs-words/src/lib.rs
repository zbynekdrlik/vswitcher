//! What people read about vswitcher, in Slovak. The window on the strih and the page in a browser say the same.

use vs_api::{CgPhase, ErrorCode, FalseColor, Signal, SourceId, State, ViewId, Warning};

/// Why a command was not done.
pub fn refused(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::NotSupported => "Táto verzia to ešte nevie",
        ErrorCode::TransitionActive => "Prelínačka ešte beží",
        ErrorCode::NotStored => "Zmena sa neuložila na disk",
        ErrorCode::Unavailable => "vswitcher neodpovedá",
        _ => "Príkaz sa nepodaril",
    }
}

/// What is wrong although a command was done.
pub fn warned(warning: Warning) -> &'static str {
    match warning {
        Warning::NoSignal => "Zdroj v programe nemá obraz",
        Warning::Unknown => "Príkaz je hotový s upozornením",
    }
}

/// How it goes with a layer of CG.
pub fn cg(phase: CgPhase) -> &'static str {
    match phase {
        CgPhase::On => "v programe",
        CgPhase::FadingIn => "zapína sa",
        CgPhase::FadingOut => "vypína sa",
        CgPhase::Off | CgPhase::Unknown => "vypnuté",
    }
}

/// Of a source of pictures or sound.
pub fn signal(signal: Signal) -> &'static str {
    match signal {
        Signal::Ok => "v poriadku",
        Signal::Late => "mešká",
        Signal::Lost => "nemá obraz",
        Signal::Off => "ešte neprišlo nič",
        Signal::Unknown => "neznámy stav",
    }
}

pub fn view(view: ViewId) -> &'static str {
    match view {
        ViewId::Multiview => "Multiview",
        ViewId::Crew => "Obraz pre kameramanov",
        ViewId::Shading => "Obraz pre shading",
        ViewId::Unknown => "Neznámy obraz",
    }
}

pub fn false_color(kind: FalseColor) -> &'static str {
    match kind {
        FalseColor::Off => "Bez false color",
        FalseColor::RedVideo => "RED Video",
        FalseColor::Arri => "ARRI",
        FalseColor::Spectrum => "Spektrum",
        FalseColor::Unknown => "Neznámy typ",
    }
}

/// The name of what a field of a view or an output shows: a source, or a picture that vswitcher makes.
pub fn picture(state: &State, id: &SourceId) -> String {
    let own = match id.as_str() {
        "program" => "Program",
        "preview" => "Náhľad",
        "grading" => "Grading",
        "cg" => "CG",
        other => {
            let source = state.sources.iter().find(|s| s.id == *id);
            return match (source, ViewId::named(other)) {
                (Some(source), _) => source.name.clone(),
                (None, Some(known)) => view(known).to_owned(),
                (None, None) => other.to_owned(),
            };
        }
    };
    own.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn differ(texts: &[&str]) {
        for (n, text) in texts.iter().enumerate() {
            assert!(!text.is_empty() && !texts[..n].contains(text), "{text}");
        }
    }

    #[test]
    fn the_operator_is_told_why() {
        differ(&[
            refused(ErrorCode::NotSupported),
            refused(ErrorCode::TransitionActive),
            refused(ErrorCode::NotStored),
            refused(ErrorCode::Unavailable),
            refused(ErrorCode::BadRequest),
            warned(Warning::NoSignal),
            warned(Warning::Unknown),
        ]);
        assert_eq!(refused(ErrorCode::Unknown), refused(ErrorCode::BadRequest));
    }

    #[test]
    fn every_state_has_a_word_of_its_own() {
        use CgPhase::*;
        differ(&[On, FadingIn, FadingOut, Off].map(cg));
        differ(
            &[
                Signal::Ok,
                Signal::Late,
                Signal::Lost,
                Signal::Off,
                Signal::Unknown,
            ]
            .map(signal),
        );
        differ(&ViewId::ALL.map(view));
        use FalseColor::{Arri, RedVideo, Spectrum, Unknown};
        differ(&[FalseColor::Off, RedVideo, Arri, Spectrum, Unknown].map(false_color));
        assert_eq!(view(ViewId::Unknown), "Neznámy obraz");
    }

    #[test]
    fn a_field_has_the_name_of_what_it_shows() {
        let setup = vs_desk::strih("test-box", "1.0.0");
        let state = vs_core::Switcher::new(setup).unwrap().state();
        for (id, name) in [
            ("program", "Program"),
            ("preview", "Náhľad"),
            ("grading", "Grading"),
            ("cg", "CG"),
            ("cam2", "Cam 2"),
            ("moderatori-page", "Moderatori – stránka"),
            ("shading", "Obraz pre shading"),
            ("cam99", "cam99"),
        ] {
            assert_eq!(picture(&state, &id.into()), name);
        }
    }
}
