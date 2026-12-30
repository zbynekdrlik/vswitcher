//! What people read about vswitcher, in Slovak. The window on the strih and the page in a browser say the same.

use vs_api::{
    AlertCode, CgPhase, ErrorCode, FalseColor, Lut, Signal, SourceId, SourceKind, State, ViewId,
    Warning,
};

/// Why a command was not done.
pub fn refused(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::NotSupported => "Táto verzia to ešte nevie",
        ErrorCode::TransitionActive => "Prelínačka ešte beží",
        ErrorCode::Unavailable => "vswitcher neodpovedá",
        ErrorCode::InUse => "Nedá sa zmazať, ešte sa používa",
        ErrorCode::Exists => "Medzitým to pridal niekto iný, skús to znova",
        ErrorCode::Full => {
            "Viac sa nezmestí: cez seba leží najviac 6 zdrojov, spolu je 12 stránok a NDI zdrojov, 32 pridaných scén a 16 LUT"
        }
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

/// What is wrong with the picture of a camera or a composition, in short.
pub fn trouble(signal: Signal) -> Option<&'static str> {
    match signal {
        Signal::Ok => None,
        Signal::Late => Some("mešká"),
        Signal::Lost | Signal::Off | Signal::Unknown => Some("bez obrazu"),
    }
}

/// Whether vswitcher says that this one should be recorded and is not. `None` is the program.
pub fn is_not_recorded(state: &State, source: Option<&SourceId>) -> bool {
    let mut alerts = state.alerts.iter();
    alerts.any(|alert| alert.code == AlertCode::NotRecording && alert.source.as_ref() == source)
}

/// How long something goes on, as `00:42:10`.
pub fn clock(seconds: u64) -> String {
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    format!("{:02}:{:02}:{seconds:02}", minutes / 60, minutes % 60)
}

pub fn view(view: ViewId) -> &'static str {
    match view {
        ViewId::Multiview => "Multiview",
        ViewId::Crew => "Obraz pre kameramanov",
        ViewId::Shading => "Obraz pre shading",
        ViewId::ShadingBig => "Veľký obraz pre shading",
        ViewId::Unknown => "Neznámy obraz",
    }
}

/// A LUT has the name that somebody gave it.
pub fn false_color(of: &FalseColor, luts: &[Lut]) -> String {
    let word = match of {
        FalseColor::Off => "Bez false color",
        FalseColor::RedVideo => "RED Video",
        FalseColor::Arri => "ARRI",
        FalseColor::Spectrum => "Spektrum",
        FalseColor::Lut(id) => {
            let lut = luts.iter().find(|lut| lut.id == *id);
            lut.map_or(id, |lut| &lut.name)
        }
        FalseColor::Unknown => "Neznámy typ",
    };
    word.into()
}

/// What a source is.
pub fn kind(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Camera => "kamera",
        SourceKind::Page => "stránka",
        SourceKind::Ndi => "NDI zdroj",
        SourceKind::Composition => "scéna",
        SourceKind::Unknown => "iný zdroj",
    }
}

/// The name of what a field of a view or an output shows: a source, or a picture that vswitcher makes.
pub fn picture(state: &State, id: &SourceId) -> String {
    let own = match id.as_str() {
        "program" => "Program",
        "preview" => "Náhľad",
        "grading" => "Grading",
        "cg" => "CG",
        SourceId::STATUS => "Stav",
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

/// What a field can show, with its name: what vswitcher makes, and then the sources.
pub fn pictures(state: &State) -> Vec<(SourceId, String)> {
    let own = ["preview", "program", "grading", "cg", SourceId::STATUS].map(SourceId::from);
    let sources = state.sources.iter().map(|s| s.id.clone());
    let all = own.into_iter().chain(sources);
    all.map(|id| (id.clone(), picture(state, &id))).collect()
}

/// What an output over NDI can show, with its name.
pub fn outputs(state: &State) -> Vec<(SourceId, String)> {
    let views = ViewId::ALL.map(|view| SourceId::from(view.as_str()));
    let mut all = pictures(state);
    all.retain(|(id, _)| id.as_str() != SourceId::STATUS);
    all.extend(views.map(|id| (id.clone(), picture(state, &id))));
    all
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
    fn what_should_be_recorded_and_is_not_is_known_by_its_alert() {
        let setup = vs_desk::strih("test", "0.0.0");
        let mut state = vs_core::Switcher::new(setup).unwrap().state();
        let (cam2, cam4) = (SourceId::from("cam2"), SourceId::from("cam4"));
        let mut missing = |code, source: Option<&SourceId>| {
            state.alerts = vec![vs_api::Alert {
                code,
                source: source.cloned(),
                text: String::new(),
                reason: None,
            }];
            [None, Some(&cam2), Some(&cam4)].map(|source| is_not_recorded(&state, source))
        };
        let code = AlertCode::NotRecording;
        assert_eq!(missing(code, None), [true, false, false]);
        assert_eq!(missing(code, Some(&cam4)), [false, false, true]);
        assert_eq!(missing(AlertCode::SourceLost, Some(&cam4)), [false; 3]);
    }

    #[test]
    fn the_operator_is_told_why() {
        differ(&[
            refused(ErrorCode::NotSupported),
            refused(ErrorCode::TransitionActive),
            refused(ErrorCode::Unavailable),
            refused(ErrorCode::InUse),
            refused(ErrorCode::Exists),
            refused(ErrorCode::Full),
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
        let luts = [Lut {
            id: "night".into(),
            name: "Nočné kino".into(),
            points: 33,
        }];
        let lut = |id: &str| FalseColor::Lut(id.into());
        let types = FalseColor::TYPES.into_iter();
        let types = types.chain([lut("night"), lut("gone"), FalseColor::Unknown]);
        let types: Vec<_> = types.map(|of| false_color(&of, &luts)).collect();
        differ(&types.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(types[4..6], ["Nočné kino", "gone"]);
        assert_eq!(view(ViewId::Unknown), "Neznámy obraz");
        let kinds = [
            SourceKind::Camera,
            SourceKind::Page,
            SourceKind::Ndi,
            SourceKind::Composition,
            SourceKind::Unknown,
        ];
        differ(&kinds.map(kind));
    }

    fn state() -> State {
        let setup = vs_desk::strih("test-box", "1.0.0");
        vs_core::Switcher::new(setup).unwrap().state()
    }

    #[test]
    fn a_field_shows_a_source_or_what_vswitcher_makes_and_an_output_also_a_view() {
        let state = state();
        let pictures = pictures(&state);
        let own: Vec<_> = pictures.iter().take(5).map(|it| it.1.as_str()).collect();
        assert_eq!(own, ["Náhľad", "Program", "Grading", "CG", "Stav"]);
        assert_eq!(pictures.len(), 5 + state.sources.len());
        assert_eq!(pictures[5], ("cam1".into(), "Cam 1".into()));
        // The status is no picture, so it cannot go out alone.
        let outputs = outputs(&state);
        let shown = [&pictures[..4], &pictures[5..]].concat();
        assert_eq!(outputs[..shown.len()], shown);
        let views: Vec<_> = outputs[shown.len()..]
            .iter()
            .map(|it| it.1.as_str())
            .collect();
        let expected = [
            "Multiview",
            "Obraz pre kameramanov",
            "Obraz pre shading",
            "Veľký obraz pre shading",
        ];
        assert_eq!(views, expected);
    }

    #[test]
    fn the_time_of_a_recording_is_read_as_on_a_clock() {
        assert_eq!(clock(0), "00:00:00");
        assert_eq!(clock(59), "00:00:59");
        assert_eq!(clock(42 * 60 + 10), "00:42:10");
        assert_eq!(clock(3600 * 11 + 60), "11:01:00");
    }

    #[test]
    fn only_a_picture_that_does_not_come_is_a_trouble() {
        assert_eq!(trouble(Signal::Ok), None);
        assert_eq!(trouble(Signal::Late), Some("mešká"));
        for signal in [Signal::Lost, Signal::Off, Signal::Unknown] {
            assert_eq!(trouble(signal), Some("bez obrazu"));
        }
    }

    #[test]
    fn a_field_has_the_name_of_what_it_shows() {
        let state = state();
        for (id, name) in [
            ("program", "Program"),
            ("preview", "Náhľad"),
            ("grading", "Grading"),
            ("cg", "CG"),
            ("cam2", "Cam 2"),
            ("moderatori-page", "Moderatori – stránka"),
            ("shading", "Obraz pre shading"),
            ("shading-big", "Veľký obraz pre shading"),
            ("cam99", "cam99"),
        ] {
            assert_eq!(picture(&state, &id.into()), name);
        }
    }
}
