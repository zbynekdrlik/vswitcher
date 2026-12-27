use jiff::{Timestamp, ZonedDateTime};
use vs_api::{CgPhase, SceneItem, Source, SourceId, SourceKind, State, TransitionKind};
use vs_hand::Action;
use vs_look::colour::{
    ACCENT, BAR, BUTTON, DARK, LIGHT, MUTED, PANEL, PREVIEW, PROGRAM, WARNING, WHITE,
};
use vs_look::{Canvas, Colour, Pen, Rect};

/// Lengths in hundredths of the width of the bar.
const GAP: f32 = 0.6;
const INSIDE: f32 = 0.8;
const EDGE: f32 = 0.5;
const ROUND: f32 = 0.4;
const TEXT: f32 = 1.05;
const SMALL: f32 = 0.95;
const NOTE: f32 = 0.85;
const BIG: f32 = 1.25;
/// The parts of the width that the four plates have.
const PLATES: [f32; 4] = [1.55, 1.3, 1.4, 1.5];

/// What the bar is made from.
pub struct Shown<'a> {
    /// `None` without a connection.
    pub state: Option<&'a State>,
    /// Whether the window has the multiview of vswitcher.
    pub has_view: bool,
    /// The next camera is for Moderatori.
    pub is_choosing: bool,
    /// The answer to what the operator did last. It goes before the alerts.
    pub notice: Option<&'a str>,
    pub now: &'a ZonedDateTime,
}

/// The control bar: what it shows and where. Two equal bars look the same.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub width: u32,
    pub height: u32,
    plates: Vec<Rect>,
    pub buttons: Vec<Button>,
    pub texts: Vec<Text>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub place: Rect,
    pub label: String,
    /// A smaller line under the label.
    pub note: Option<String>,
    pub look: Look,
    pub action: Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Plain,
    /// What it stands for is on.
    On,
    /// It changes the program at once.
    Take,
}

/// One line.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub place: Rect,
    pub words: String,
    pub size: f32,
    pub colour: Colour,
}

impl Bar {
    pub fn new(width: u32, height: u32, shown: &Shown) -> Self {
        let mut bar = Self {
            width,
            height,
            plates: Vec::new(),
            buttons: Vec::new(),
            texts: Vec::new(),
        };
        let unit = width as f32 / 100.0;
        let free = 100.0 - GAP * (PLATES.len() + 1) as f32;
        let sum: f32 = PLATES.iter().sum();
        let mut left = GAP;
        let mut plate = |part: f32| {
            let wide = free * part / sum;
            let plate = Plate {
                unit,
                left: (left + INSIDE) * unit,
                right: (left + wide - INSIDE) * unit,
                top: (GAP + EDGE) * unit,
                bottom: height as f32 - (GAP + EDGE) * unit,
            };
            let whole = rect(
                left * unit,
                GAP * unit,
                (left + wide) * unit,
                height as f32 - GAP * unit,
            );
            left += wide + GAP;
            bar.plates.push(whole);
            plate
        };
        let [cg, take, moderatori, news] = PLATES.map(&mut plate);
        if let Some(state) = shown.state {
            bar.cg(cg, state);
            bar.take(take, state);
            bar.moderatori(moderatori, state, shown.is_choosing);
        }
        bar.news(news, shown);
        bar
    }

    /// What the buttons and texts lie on.
    pub fn plates(&self) -> &[Rect] {
        &self.plates
    }

    /// The places of the buttons, and then those of the texts.
    pub fn places(&self) -> impl Iterator<Item = &Rect> {
        let buttons = self.buttons.iter().map(|b| &b.place);
        buttons.chain(self.texts.iter().map(|t| &t.place))
    }

    /// What the button at this place does.
    pub fn action_at(&self, x: u32, y: u32) -> Option<Action> {
        let button = self.buttons.iter().find(|b| {
            let Rect {
                x: left,
                y: top,
                width,
                height,
            } = b.place;
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        });
        Some(button?.action.clone())
    }

    fn cg(&mut self, mut plate: Plate, state: &State) {
        let sources = state.scenes.get(&SourceId::new(SourceId::CG));
        let sources = sources.map_or(&[][..], Vec::as_slice);
        // More than two are in two rows, so that their names can be read. There their colour alone says it.
        let rows = if sources.len() > 2 { 2 } else { 1 };
        let columns = sources.len().div_ceil(rows).max(1);
        // So many beside each other leave room for the text.
        let widest = (plate.right - plate.left) * 0.8 / columns as f32 - plate.gap();
        // As wide for every note, so that nothing moves under the mouse.
        let notes = [
            CgPhase::On,
            CgPhase::FadingIn,
            CgPhase::FadingOut,
            CgPhase::Off,
        ]
        .map(vs_words::cg);
        let notes = if rows == 1 { &notes[..] } else { &[] };
        for some in sources.chunks(rows) {
            let label = |item: &SceneItem| {
                let pen = Pen::text(TEXT * plate.unit);
                pen.fit(&name(&item.source, state), widest - plate.padding())
            };
            let labels: Vec<_> = some.iter().map(label).collect();
            let widths = labels.iter().map(|label| plate.width_of(label, notes));
            let column = plate.cut_right(widths.fold(0.0, f32::max));
            for ((item, label), place) in some.iter().zip(labels).zip(column.rows(rows)) {
                let Some(cg) = state.cg.get(&item.source) else {
                    continue;
                };
                self.buttons.push(Button {
                    place: place.rect(),
                    label,
                    note: (rows == 1).then(|| vs_words::cg(cg.state).into()),
                    look: if cg.state.is_on() {
                        Look::On
                    } else {
                        Look::Plain
                    },
                    action: Action::Cg(item.source.clone()),
                });
            }
        }
        self.pair(
            &plate,
            Line::big("CG", LIGHT),
            Line::small(format!("fade {}", seconds(state.fades.cg_ms)), MUTED),
        );
    }

    fn take(&mut self, mut plate: Plate, state: &State) {
        let is_fading = state.transition.active && state.transition.kind == TransitionKind::Fade;
        let fade = if is_fading { Look::On } else { Look::Plain };
        for (label, look, kind) in [
            ("Strih", Look::Take, TransitionKind::Cut),
            ("Prelínačka", fade, TransitionKind::Fade),
        ] {
            let place = plate.button_left(label);
            self.buttons.push(Button {
                place,
                label: label.into(),
                note: None,
                look,
                action: Action::Take(kind),
            });
        }
        let length = if is_fading {
            state.transition.duration_ms
        } else {
            state.fades.sources_ms
        };
        self.pair(
            &plate,
            Line::small("Dĺžka", MUTED),
            Line::big(seconds(length), LIGHT),
        );
    }

    fn moderatori(&mut self, mut plate: Plate, state: &State, is_choosing: bool) {
        let (now, other) = ("Zmeniť kameru", "Vyber kameru");
        let place = plate.button_right("", &[now, other]);
        self.buttons.push(Button {
            place,
            label: if is_choosing { other } else { now }.into(),
            note: None,
            look: if is_choosing { Look::On } else { Look::Plain },
            action: Action::ChooseModeratori,
        });
        let camera = name(&state.moderatori.camera, state);
        self.pair(
            &plate,
            Line::small("Moderatori", MUTED),
            Line::big(camera + over(state), LIGHT),
        );
    }

    fn news(&mut self, mut plate: Plate, shown: &Shown) {
        let clock = shown.now.strftime("%H:%M:%S").to_string();
        let version = shown.state.map_or("?", |state| &state.version);
        let width = Pen::text(BIG * plate.unit).width("00:00:00");
        let right = plate.cut_right(width);
        self.pair(
            &right,
            Line::small(format!("v{version}"), MUTED),
            Line::big(clock, LIGHT),
        );
        let Some(state) = shown.state else {
            self.pair(
                &plate,
                Line::small("Bez spojenia", MUTED),
                Line::big("vswitcher neodpovedá", WARNING),
            );
            return;
        };
        let since = (state.recording.since.as_ref()).and_then(|since| since.parse().ok());
        // One that was asked for and has no file is not recorded.
        let recorded = |source: &&Source| {
            let recording = state.camera_recordings.get(&source.id);
            recording.is_some_and(|recording| recording.file.is_some())
        };
        let cameras = state.sources.iter().filter(recorded);
        let cameras: Vec<&str> = cameras.map(|source| source.name.as_str()).collect();
        let cameras = cameras.join(", ");
        let program = match since {
            None if vs_words::is_not_recorded(state, None) => "Program sa nenahráva".into(),
            None => "Nahrávanie sa začína".into(),
            Some(since) => format!("Nahráva sa {}", elapsed(since, shown.now.timestamp())),
        };
        let recording = match (state.recording.active, cameras.as_str()) {
            (false, "") => "Nenahráva sa".into(),
            (false, cameras) => format!("Nahráva sa iba {cameras}"),
            (true, "") => program,
            (true, cameras) => format!("{program} + {cameras}"),
        };
        let no_view = (!shown.has_view).then_some("Multiview sa nedá zobraziť");
        let texts = state.alerts.iter().map(|alert| alert.text.as_str());
        let mut alerts = texts.chain(no_view);
        let news = match (shown.notice, alerts.next()) {
            (Some(notice), _) => Line::big(notice, WARNING),
            (None, None) => Line::big("V poriadku", PREVIEW),
            (None, Some(first)) => match alerts.count() {
                0 => Line::big(first, WARNING),
                more => Line::big(format!("{first} (+{more})"), WARNING),
            },
        };
        self.pair(&plate, Line::small(recording, MUTED), news);
    }

    /// Two lines, one above the other, in what is left of a plate.
    fn pair(&mut self, plate: &Plate, above: Line, below: Line) {
        let middle = (plate.top + plate.bottom) / 2.0;
        // The smaller line takes less of the height.
        let share = (above.size - below.size) / 2.0 * 1.25 * plate.unit;
        let half = 1.1 * 1.25 * plate.unit;
        let places = [
            (middle + share - half, middle + share),
            (middle + share, middle + share + half),
        ];
        for (line, (top, bottom)) in [above, below].into_iter().zip(places) {
            let size = line.size * plate.unit;
            let words = Pen::text(size).fit(&line.words, plate.right - plate.left);
            self.texts.push(Text {
                place: rect(plate.left, top, plate.right, bottom),
                words,
                size,
                colour: line.colour,
            });
        }
    }

    /// Red, green, blue and how much it covers, row by row. The bar covers all of its place.
    pub fn paint(&self) -> Vec<u8> {
        let unit = self.width as f32 / 100.0;
        let mut canvas = Canvas::new(self.width, self.height);
        let all = Rect {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height,
        };
        canvas.fill(all, BAR);
        let round = (ROUND * unit).round() as u32;
        for plate in &self.plates {
            canvas.fill_round(*plate, round, PANEL);
        }
        for button in &self.buttons {
            let (under, letters) = match button.look {
                Look::Plain => (BUTTON, LIGHT),
                Look::On => (ACCENT, DARK),
                Look::Take => (PROGRAM, WHITE),
            };
            canvas.fill_round(button.place, round, under);
            let place = button.place;
            let mut line = |inside: Rect, size: f32, words: &str, colour| {
                let pen = Pen::text(size * unit);
                let left = inside.x as f32 + (inside.width as f32 - pen.width(words)) / 2.0;
                canvas.write(&pen, left, inside, words, colour);
            };
            match &button.note {
                None => line(place, TEXT, &button.label, letters),
                Some(note) => {
                    let part = |from: f32, to: f32| {
                        let height = place.height as f32;
                        let top = place.y as f32;
                        let (left, right) = (place.x as f32, (place.x + place.width) as f32);
                        rect(left, top + from * height, right, top + to * height)
                    };
                    line(part(0.08, 0.56), TEXT, &button.label, letters);
                    let quiet = if button.look == Look::On { DARK } else { MUTED };
                    line(part(0.52, 0.94), NOTE, note, quiet);
                }
            }
        }
        for text in &self.texts {
            let left = text.place.x as f32;
            canvas.write(
                &Pen::text(text.size),
                left,
                text.place,
                &text.words,
                text.colour,
            );
        }
        canvas.into_pixels()
    }
}

struct Line {
    words: String,
    size: f32,
    colour: Colour,
}

impl Line {
    fn big(words: impl Into<String>, colour: Colour) -> Self {
        Self {
            words: words.into(),
            size: BIG,
            colour,
        }
    }

    fn small(words: impl Into<String>, colour: Colour) -> Self {
        Self {
            words: words.into(),
            size: SMALL,
            colour,
        }
    }
}

/// What is still free inside a plate, in pixels.
#[derive(Clone, Copy)]
struct Plate {
    unit: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
}

impl Plate {
    /// Between two things on it.
    fn gap(&self) -> f32 {
        INSIDE * self.unit
    }

    /// On both sides of the words on a button together.
    fn padding(&self) -> f32 {
        2.0 * self.unit
    }

    fn cut_right(&mut self, width: f32) -> Self {
        let part = Self {
            left: self.right - width,
            ..*self
        };
        self.right = part.left - self.gap();
        part
    }

    fn cut_left(&mut self, width: f32) -> Self {
        let part = Self {
            right: self.left + width,
            ..*self
        };
        self.left = part.right + self.gap();
        part
    }

    /// A place wide enough for the label and any of the notes.
    fn button_right(&mut self, label: &str, notes: &[&str]) -> Rect {
        let width = self.width_of(label, notes);
        self.cut_right(width).rect()
    }

    /// So many places over each other.
    fn rows(self, count: usize) -> impl Iterator<Item = Self> {
        let height = (self.bottom - self.top + self.gap()) / count as f32;
        (0..count).map(move |n| {
            let top = self.top + n as f32 * height;
            Self {
                top,
                bottom: top + height - self.gap(),
                ..self
            }
        })
    }

    fn button_left(&mut self, label: &str) -> Rect {
        let width = self.width_of(label, &[]);
        self.cut_left(width).rect()
    }

    fn width_of(&self, label: &str, notes: &[&str]) -> f32 {
        let label = Pen::text(TEXT * self.unit).width(label);
        let notes = notes.iter().map(|n| Pen::text(TEXT * self.unit).width(n));
        notes.fold(label, f32::max) + self.padding()
    }

    fn rect(&self) -> Rect {
        rect(self.left, self.top, self.right, self.bottom)
    }
}

fn rect(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
    let [left, top, right, bottom] = [left, top, right, bottom].map(|at| at.round() as u32);
    Rect {
        x: left,
        y: top,
        width: right.saturating_sub(left),
        height: bottom.saturating_sub(top),
    }
}

fn name(source: &SourceId, state: &State) -> String {
    let known = state.sources.iter().find(|s| s.id == *source);
    known.map_or_else(|| source.to_string(), |s| s.name.clone())
}

/// What lies over the camera of Moderatori.
fn over(state: &State) -> &'static str {
    let over = state.moderatori.over.as_ref();
    let known = over.and_then(|id| state.sources.iter().find(|s| s.id == *id));
    match known.map(|source| source.kind) {
        Some(SourceKind::Page) => " + stránka",
        Some(SourceKind::Ndi) => " + NDI",
        _ => "",
    }
}

/// As people here write it: `0,5 s`.
fn seconds(ms: u32) -> String {
    let text = format!("{:.2}", f64::from(ms) / 1000.0);
    let text = text.strip_suffix('0').unwrap_or(&text);
    format!("{} s", text.replace('.', ","))
}

fn elapsed(since: Timestamp, now: Timestamp) -> String {
    let seconds = now.duration_since(since).as_secs();
    vs_words::clock(seconds.try_into().unwrap_or_default())
}
