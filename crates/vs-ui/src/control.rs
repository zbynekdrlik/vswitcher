//! The control screen: what its buttons show and what they do.

use vs_api::*;

/// How a button looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Look {
    #[default]
    Plain,
    Program,
    Preview,
    /// What it stands for is on.
    On,
}

impl Look {
    /// The class in the style sheet.
    pub fn class(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Program => "program",
            Self::Preview => "preview",
            Self::On => "on",
        }
    }
}

impl Look {
    /// For who does not see the colour.
    pub fn words(self) -> Option<&'static str> {
        match self {
            Self::Program => Some("v programe"),
            Self::Preview => Some("v náhľade"),
            Self::Plain | Self::On => None,
        }
    }
}

/// The button of a source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub id: SourceId,
    pub name: String,
    pub look: Look,
    /// What is wrong with its picture.
    pub trouble: Option<&'static str>,
}

/// The sources with a button, in the order that is kept in the settings.
pub fn tiles(state: &State) -> Vec<Tile> {
    let known = |id: &SourceId| state.sources.iter().find(|s| s.id == *id);
    shown(state)
        .iter()
        .filter_map(known)
        .map(|source| tile(state, source))
        .collect()
}

/// The sources with a button. Without a choice of the people they are the cameras and the compositions.
pub fn shown(state: &State) -> Vec<SourceId> {
    if !state.buttons.is_empty() {
        return state.buttons.clone();
    }
    let usual = |s: &&Source| matches!(s.kind, SourceKind::Camera | SourceKind::Composition);
    let usual = state.sources.iter().filter(usual);
    usual.map(|s| s.id.clone()).collect()
}

/// Sources with the names that people see.
pub type Names = Vec<(SourceId, String)>;

/// The names of these sources, in this order.
pub fn with_button(state: &State, shown: &[SourceId]) -> Names {
    let named = |id: &SourceId| {
        let source = state.sources.iter().find(|s| s.id == *id)?;
        Some((id.clone(), source.name.clone()))
    };
    shown.iter().filter_map(named).collect()
}

/// The names of all other sources.
pub fn without_button(state: &State, shown: &[SourceId]) -> Names {
    let hidden = state.sources.iter().filter(|s| !shown.contains(&s.id));
    hidden.map(|s| (s.id.clone(), s.name.clone())).collect()
}

fn tile(state: &State, source: &Source) -> Tile {
    let fades_away = state.transition.active && state.transition.from.as_ref() == Some(&source.id);
    let look = if source.id == state.program || fades_away {
        Look::Program
    } else if source.id == state.preview {
        Look::Preview
    } else {
        Look::Plain
    };
    Tile {
        id: source.id.clone(),
        name: source.name.clone(),
        look,
        trouble: vs_words::trouble(source.signal),
    }
}

/// Where a button goes when the order is changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Before,
    After,
    Away,
    /// It gets a button, the last one.
    Here,
}

/// The new order. `None` when nothing changes, and when no button would be left: an empty order means
/// the usual one.
pub fn moved(shown: &[SourceId], id: &SourceId, how: Move) -> Option<Vec<SourceId>> {
    let mut new = shown.to_vec();
    let at = shown.iter().position(|other| other == id);
    match (how, at) {
        (Move::Before, Some(at)) if at > 0 => new.swap(at - 1, at),
        (Move::After, Some(at)) if at + 1 < shown.len() => new.swap(at, at + 1),
        (Move::Away, Some(at)) if shown.len() > 1 => drop(new.remove(at)),
        (Move::Here, None) => new.push(id.clone()),
        _ => return None,
    }
    Some(new)
}

/// The button of a source of CG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CgButton {
    pub id: SourceId,
    pub name: String,
    pub note: &'static str,
    pub is_on: bool,
}

/// The one that lies above comes first.
pub fn cg(state: &State) -> Vec<CgButton> {
    let items = state.scenes.get(&SourceId::new(SourceId::CG));
    let button = |item: &SceneItem| {
        let id = item.source.clone();
        let phase = state.cg.get(&id)?.state;
        Some(CgButton {
            name: format!("CG {}", vs_words::picture(state, &id)),
            id,
            note: vs_words::cg(phase),
            is_on: phase.is_on(),
        })
    };
    let from_above = items.into_iter().flatten().rev();
    from_above.filter_map(button).collect()
}

/// One of a few that can be chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub id: SourceId,
    pub name: String,
    pub is_chosen: bool,
}

fn cameras(state: &State, is_chosen: impl Fn(&SourceId) -> bool) -> Vec<Choice> {
    let cameras = state
        .sources
        .iter()
        .filter(|s| s.kind == SourceKind::Camera);
    let choice = |s: &Source| Choice {
        id: s.id.clone(),
        name: s.name.clone(),
        is_chosen: is_chosen(&s.id),
    };
    cameras.map(choice).collect()
}

/// The cameras for Moderatori.
pub fn moderatori(state: &State) -> Vec<Choice> {
    cameras(state, |id| *id == state.moderatori.camera)
}

/// What shading can look at.
pub fn grading(state: &State) -> Vec<Choice> {
    let mut all = cameras(state, |id| *id == state.grading.source);
    let program = SourceId::new(SourceId::PROGRAM);
    all.push(Choice {
        name: "Program".into(),
        is_chosen: state.grading.source == program,
        id: program,
    });
    all
}

/// The cameras that can be recorded alone. Those that are, are chosen.
pub fn recorded(state: &State) -> Vec<Choice> {
    cameras(state, |id| {
        state.camera_recordings.get(id).is_some_and(|r| r.active)
    })
}

/// The cameras that begin with the recording of the program, as long as it does not run. One that is recorded already does
/// not begin.
pub fn begins(state: &State) -> String {
    let is_waiting = |id: &SourceId| {
        let is_recorded = state.camera_recordings.get(id).is_some_and(|r| r.active);
        !is_recorded && state.recorder.with_program.contains(id)
    };
    let all = match state.recording.active {
        true => Vec::new(),
        false => cameras(state, is_waiting),
    };
    let names = names(&all);
    match names.len() {
        0 => String::new(),
        1 => format!("začne s programom: {}", names[0]),
        _ => format!("začnú s programom: {}", names.join(", ")),
    }
}

fn names(choices: &[Choice]) -> Vec<&str> {
    let chosen = choices.iter().filter(|choice| choice.is_chosen);
    chosen.map(|choice| choice.name.as_str()).collect()
}

/// What stands in the row of a choice: those that are chosen, and what is to come.
pub fn says(choices: &[Choice], later: &str) -> String {
    let mut all = names(choices);
    if !later.is_empty() {
        all.push(later);
    }
    match all.is_empty() {
        true => "žiadnu".into(),
        false => all.join(", "),
    }
}

/// What the button of the recording says of the program, and beside it as long as there is no file to count the time of.
pub fn recording(state: &State) -> (&'static str, &'static str) {
    match state.recording.active {
        false => ("Nahrávať program", "nie"),
        true if vs_words::is_not_recorded(state, None) => ("Program sa nenahráva", "chyba"),
        true => ("Program sa nahráva", "začína"),
    }
}

/// The names of those that are recorded alone now, after what is said of the program. One that was asked for and has no
/// file is not recorded.
pub fn recorded_too(state: &State) -> String {
    let all = cameras(state, |id| {
        let recording = state.camera_recordings.get(id);
        recording.is_some_and(|recording| recording.file.is_some())
    });
    let all = all.into_iter().filter(|camera| camera.is_chosen);
    all.map(|camera| format!(" + {}", camera.name)).collect()
}
