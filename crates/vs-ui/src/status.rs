//! The status screen: how it goes with everything, line by line.

use vs_api::*;
use vs_words::is_not_recorded;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Good,
    Bad,
    /// Neither good nor bad.
    Plain,
}

impl Mood {
    /// The class in the style sheet.
    pub fn class(self) -> &'static str {
        match self {
            Self::Good => "good",
            Self::Bad => "bad",
            Self::Plain => "plain",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub label: String,
    pub value: String,
    pub mood: Mood,
}

impl Line {
    fn new(label: impl Into<String>, value: impl Into<String>, mood: Mood) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            mood,
        }
    }
}

/// The program, the cameras, the sound, the recordings, the disk and the version. `server` is the version of the server.
pub fn whole(state: &State, server: Option<&str>) -> Vec<Line> {
    vec![
        program(state),
        missed(state.health),
        cameras(state),
        sound(state.sound.signal),
        recording(state),
        camera_recordings(state),
        disk(state.recorder.disk),
        version(&state.version, server),
    ]
}

/// The server and what makes the pictures are installed together, so two versions mean that one of them was not
/// started again.
fn version(engine: &str, server: Option<&str>) -> Line {
    let (value, mood) = match server {
        Some(server) if server != engine => (format!("strih {engine}, server {server}"), Mood::Bad),
        _ => (engine.into(), Mood::Plain),
    };
    Line::new("Verzia", value, mood)
}

fn program(state: &State) -> Line {
    let has = |code| state.alerts.iter().any(|a| a.code == code);
    let (value, mood) = if has(AlertCode::CardFailed) {
        ("ide bez grafickej karty", Mood::Bad)
    } else if has(AlertCode::ProgramUnheard) {
        ("nikto ho neprijíma", Mood::Bad)
    } else {
        ("v poriadku", Mood::Good)
    };
    Line::new("Program do streamu", value, mood)
}

/// While vswitcher is only being set up there is no program that could miss one.
fn missed(health: Health) -> Line {
    let missed = health
        .missed
        .saturating_sub(health.missed_at_start.unwrap_or(0));
    Line::new("Vynechané snímky", missed.to_string(), Mood::Plain)
}

fn cameras(state: &State) -> Line {
    let cameras = || {
        state
            .sources
            .iter()
            .filter(|s| s.kind == SourceKind::Camera)
    };
    let names: Vec<&str> = cameras()
        .filter(|s| vs_words::trouble(s.signal).is_some())
        .map(|s| s.name.as_str())
        .collect();
    let all = cameras().count();
    let come = all - names.len();
    if names.is_empty() {
        Line::new("Kamery", format!("všetkých {all}"), Mood::Good)
    } else {
        let value = format!("{come} zo {all}, chýba {}", names.join(", "));
        // One that has not come since the start may have been left at home.
        let is_lost = cameras().any(|s| matches!(s.signal, Signal::Lost | Signal::Late));
        let mood = if is_lost { Mood::Bad } else { Mood::Plain };
        Line::new("Kamery", value, mood)
    }
}

fn sound(signal: Signal) -> Line {
    let (value, mood) = match signal {
        Signal::Ok => ("v poriadku", Mood::Good),
        Signal::Late => ("mešká", Mood::Bad),
        Signal::Lost => ("neprichádza", Mood::Bad),
        Signal::Off | Signal::Unknown => ("nepoužíva sa", Mood::Plain),
    };
    Line::new("Zvuk z pultu", value, mood)
}

fn recording(state: &State) -> Line {
    let recording = &state.recording;
    let (value, mood) = match (recording.active, begun(recording)) {
        (false, _) => ("nenahráva sa".into(), Mood::Plain),
        (true, None) if is_not_recorded(state, None) => ("nenahráva sa".into(), Mood::Bad),
        (true, None) => ("začína sa".into(), Mood::Plain),
        (true, Some(time)) => (format!("od {time}"), Mood::Good),
    };
    Line::new("Nahrávanie programu", value, mood)
}

fn camera_recordings(state: &State) -> Line {
    let label = "Nahrávanie kamier";
    let recorded = |source: &Source| {
        let recording = state.camera_recordings.get(&source.id)?;
        let time = match begun(recording) {
            Some(time) => format!("od {time}"),
            None if is_not_recorded(state, Some(&source.id)) => "sa nenahráva".into(),
            None => "sa začína".into(),
        };
        Some(format!("{} {time}", source.name))
    };
    let all: Vec<String> = state.sources.iter().filter_map(recorded).collect();
    if all.is_empty() {
        Line::new(label, "nenahráva sa žiadna", Mood::Plain)
    } else {
        let is_bad = |id| is_not_recorded(state, Some(id));
        let mood = match state.camera_recordings.keys().any(is_bad) {
            true => Mood::Bad,
            false => Mood::Good,
        };
        Line::new(label, all.join(", "), mood)
    }
}

/// The hour and the minute at the strih, which are written in the time itself.
fn begun(recording: &Recording) -> Option<&str> {
    recording.since.as_ref()?.get(11..16)
}

fn disk(disk: Option<Disk>) -> Line {
    let label = "Miesto na nahrávky";
    let Some(disk) = disk else {
        return Line::new(label, "nahrávanie nebeží", Mood::Plain);
    };
    let (hours, minutes) = (disk.minutes_left / 60, disk.minutes_left % 60);
    let mood = if disk.minutes_left < 60 {
        Mood::Bad
    } else {
        Mood::Good
    };
    let old = match disk.may_go_gb {
        0 => String::new(),
        gb => format!(" a {gb} GB zo starých"),
    };
    let value = format!("{} GB{old}, na {hours} h {minutes} min", disk.free_gb);
    Line::new(label, value, mood)
}

/// A page or an NDI source that vswitcher uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Guest {
    pub id: SourceId,
    pub line: Line,
    /// It can be loaded again.
    pub is_page: bool,
}

pub fn guests(state: &State) -> Vec<Guest> {
    let used = state.sources.iter().filter(|s| s.address.is_some());
    let guest = |s: &Source| {
        let is_good = s.signal == Signal::Ok;
        let mood = if is_good { Mood::Good } else { Mood::Bad };
        Guest {
            id: s.id.clone(),
            line: Line::new(s.name.clone(), vs_words::signal(s.signal), mood),
            is_page: s.kind == SourceKind::Page,
        }
    };
    used.map(guest).collect()
}

/// An output over NDI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sender {
    pub id: String,
    pub line: Line,
    pub is_on: bool,
}

pub fn senders(state: &State) -> Vec<Sender> {
    let sender = |(id, output): (&String, &NdiOutput)| {
        let (value, mood) = match (output.on, output.signal) {
            // Its switch says it.
            (false, _) => (String::new(), Mood::Plain),
            (true, Signal::Ok) => (receivers(output.receivers), Mood::Good),
            (true, Signal::Lost | Signal::Late) => ("nejde von".to_owned(), Mood::Bad),
            (true, Signal::Off | Signal::Unknown) => ("ešte sa nehlási".to_owned(), Mood::Plain),
        };
        Sender {
            id: id.clone(),
            line: Line::new(output.name.clone(), value, mood),
            is_on: output.on,
        }
    };
    state.ndi.iter().map(sender).collect()
}

fn receivers(count: u32) -> String {
    match count {
        0 => "nikto ho neberie".into(),
        1 => "berie ho 1 zariadenie".into(),
        2..=4 => format!("berú ho {count} zariadenia"),
        _ => format!("berie ho {count} zariadení"),
    }
}

/// An output to a screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub name: String,
    pub show: Show,
}

pub fn screens(state: &State) -> Vec<Screen> {
    let screen = |(name, output): (&String, &Output)| Screen {
        name: name.clone(),
        show: output.show,
    };
    state.outputs.iter().map(screen).collect()
}
