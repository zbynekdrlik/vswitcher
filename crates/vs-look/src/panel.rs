//! The panel that says whether vswitcher keeps up, as approved with `docs/mockups/operator-status-v1.html`, A. How it
//! tells a loss of a camera is from `docs/mockups/camera-losses-v1.html`.

use vs_api::{
    AlertCode, CameraReserve, Loss, LossKind, NoSignal, Performance, Second, Signal, Source,
    SourceKind, State,
};

use crate::colour::{FREE, LIGHT, MUTED, PANEL, PREVIEW, PROGRAM, WARNING};
use crate::painter::pixels;
use crate::{Canvas, Colour, Pen, Plate, Rect, Spot};

/// A picture that took this part of its time is near the limit: 25 of 33 ms.
const NEAR_TIME: f64 = 0.75;
/// A camera with less in hand is near it, in ms.
const NEAR_RESERVE: i64 = 5;
/// What a camera lost has a colour for so many seconds. After that it is only told.
const NEW: u64 = 600;
/// From this on the day belongs to the time, in seconds.
const LONG: u64 = 12 * 3600;
/// Less room than for so many minutes of recording is little.
const LITTLE_ROOM: u32 = 60;
/// So are the card and the processor from this on, in percent.
const NEAR_FULL: u32 = 85;
/// And hot is either of them from this on, in °C, as in streamer.
const HOT: u32 = 90;

/// Lengths in hundredths of the width of the view, like those of the names and the frames.
const LEAST: (f32, f32) = (60.0, 7.0);
/// In pixels. In a smaller view nobody could read it.
const LEAST_UNIT: f32 = 6.0;
const GAP: f32 = 0.35;
const RADIUS: f32 = 0.3;
const PADDING: (f32, f32) = (0.7, 0.45);
const TITLE: f32 = 1.2;
/// The sizes of the letters.
const HEADING: f32 = 0.9;
const TEXT: f32 = 1.0;
const SMALL: f32 = 0.85;
const NUMBER: f32 = 2.3;
const NAME: f32 = 1.35;
const DOT: f32 = 0.62;
/// The line of the limit in the graph, and its parts.
const LIMIT: f32 = 0.05;
const DASH: f32 = 0.16;
/// How wide the four parts are to each other, and the words before the cameras to one camera.
const PARTS: [f32; 4] = [1.25, 1.75, 1.0, 1.0];
const WORDS: f32 = 1.6;
/// How high the lines of a camera are to each other: its name, the dot and the two numbers.
const LINES: [f32; 4] = [1.6, 0.9, 1.4, 1.4];
/// The graph is so many times higher than the limit.
const ABOVE: f64 = 1.32;
const SECONDS: usize = 60;

const SECTION: Colour = [0x12, 0x12, 0x1c, 255];
const CALM: Colour = [0x2c, 0x8f, 0x58, 255];
const ASLEEP: Colour = [0x3a, 0x3a, 0x52, 255];
const NONE: &str = "–";

/// How something goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    Good,
    /// Near a limit, or something was lost.
    Near,
    Bad,
    /// It is off, or nobody knows. Never green.
    Unknown,
}

impl Tone {
    fn near(is_near: bool) -> Self {
        if is_near { Self::Near } else { Self::Good }
    }

    fn text(self) -> Colour {
        match self {
            Self::Good => LIGHT,
            Self::Near => WARNING,
            Self::Bad => PROGRAM,
            Self::Unknown => MUTED,
        }
    }

    fn dot(self) -> Colour {
        match self {
            Self::Good => PREVIEW,
            Self::Unknown => ASLEEP,
            _ => self.text(),
        }
    }

    fn bar(self) -> Colour {
        match self {
            Self::Good => CALM,
            _ => self.text(),
        }
    }
}

/// What it says. Two equal ones look the same.
#[derive(Clone, Debug, PartialEq)]
pub struct Panel {
    time: Said,
    limit: String,
    /// The part of its time that the longest picture of each second took.
    bars: Vec<(f64, Tone)>,
    missed: Said,
    cameras: Vec<Camera>,
    /// What is most to be known of them.
    news: Said,
    out: [Line; 4],
    computer: [Line; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Said {
    text: String,
    tone: Tone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Line {
    name: &'static str,
    value: Said,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Camera {
    name: String,
    tone: Tone,
    lost: Said,
    /// It has a colour of its own, because a camera with a lower one still comes whole.
    quality: Said,
}

fn said(text: impl Into<String>, tone: Tone) -> Said {
    Said {
        text: text.into(),
        tone,
    }
}

impl Panel {
    pub fn of(state: &State, performance: &Performance) -> Self {
        let Performance {
            slot_ms, seconds, ..
        } = performance;
        let tone = |second: &Second| {
            if second.missed > 0 {
                Tone::Bad
            } else {
                Tone::near(second.longest_ms >= slot_ms * NEAR_TIME)
            }
        };
        let bar = |second: &Second| (second.longest_ms / slot_ms, tone(second));
        let last = seconds.last();
        let line = |name, value| Line { name, value };
        let computer = performance.computer;
        let cameras: Vec<_> = (state.sources.iter())
            .filter(|source| source.kind == SourceKind::Camera)
            .map(|source| {
                let same = |camera: &&CameraReserve| camera.camera == source.id;
                (source, performance.cameras.iter().find(same))
            })
            .collect();
        let has_alert = |code| state.alerts.iter().any(|alert| alert.code == code);
        Self {
            time: last.map_or(said(NONE, Tone::Unknown), |second| {
                said(format!("{:.0}", second.longest_ms), tone(second))
            }),
            limit: format!("z {slot_ms:.0} ms"),
            bars: seconds.iter().map(bar).collect(),
            missed: missed(performance),
            cameras: (cameras.iter())
                .map(|(source, counted)| camera(source, *counted))
                .collect(),
            news: news(&cameras),
            out: [
                line("Stream", {
                    let quality = performance.stream.as_ref().and_then(|it| it.quality);
                    match (has_alert(AlertCode::ProgramUnheard), quality) {
                        (true, _) => said("nejde", Tone::Bad),
                        (false, None) => said("ide", Tone::Good),
                        (false, Some(it)) => {
                            let text = format!("kvalita {}", it.bits_per_pixel);
                            said(text, Tone::near(it.is_lower()))
                        }
                    }
                }),
                line("NDI výstupy", outputs(state)),
                line("Nahrávka", recording(state)),
                line("Zvuk z pultu", sound(state)),
            ],
            computer: [
                line("Hodiny", {
                    match computer.clock_locked {
                        Some(true) => said("v takte", Tone::Good),
                        Some(false) => said("mimo taktu", Tone::Near),
                        None => said(NONE, Tone::Unknown),
                    }
                }),
                line("Karta", {
                    match has_alert(AlertCode::CardFailed) {
                        false => load(computer.card_percent, computer.card_celsius),
                        true => said("nejde", Tone::Bad),
                    }
                }),
                line(
                    "Procesor",
                    load(computer.processor_percent, computer.processor_celsius),
                ),
                line("Disk", {
                    let disk = state.recorder.disk;
                    disk.map_or(said(NONE, Tone::Unknown), |disk| {
                        let minutes = disk.minutes_left;
                        let text = match minutes / 60 {
                            0 => format!("{minutes} min"),
                            hours => format!("{hours} h {} min", minutes % 60),
                        };
                        said(text, Tone::near(minutes < LITTLE_ROOM))
                    })
                }),
            ],
        }
    }

    /// Paints it for its field in a view that is so wide. `None` when there is no room for it.
    pub fn paint(&self, view_width: u32, field: &Spot) -> Option<Plate> {
        let unit = view_width as f32 / 100.0;
        let Spot { width, height, .. } = *field;
        let has_room = width as f32 >= LEAST.0 * unit && height as f32 >= LEAST.1 * unit;
        if unit < LEAST_UNIT || !has_room {
            return None;
        }
        let whole = Rect {
            x: 0,
            y: 0,
            width,
            height,
        };
        let mut page = Page {
            canvas: Canvas::new(width, height),
            unit,
        };
        page.canvas.fill(whole, FREE);
        let gap = page.pixels(GAP);
        let inner = shrunk(whole, gap, gap);
        let [picture, cameras, out, computer] = columns(inner, gap, &PARTS)[..] else {
            unreachable!("there are four parts");
        };
        self.picture(&mut page, picture);
        self.cameras(&mut page, cameras);
        lines(&mut page, out, "Von zo strihu", &self.out);
        lines(&mut page, computer, "Počítač", &self.computer);
        Some(Plate {
            x: field.x,
            y: field.y,
            width,
            height,
            pixels: page.canvas.into_pixels(),
        })
    }

    fn picture(&self, page: &mut Page, section: Rect) {
        let inside = page.section(section, "Čas výroby obrazu");
        page.span(section, "posledná minúta");
        let small = page.pen(SMALL);
        let number = page.pixels(NUMBER);
        let row = Rect {
            height: number,
            ..inside
        };
        let big = Pen::tag(NUMBER * page.unit);
        let mut x = inside.x as f32;
        for (pen, text, colour) in [
            (big, self.time.text.as_str(), self.time.tone.text()),
            (page.pen(TEXT), " ms ", LIGHT),
            (small, &self.limit, MUTED),
        ] {
            page.canvas.write(&pen, x, row, text, colour);
            x += pen.width(text);
        }

        let foot = page.foot(inside, &self.missed);
        let space = page.pixels(GAP / 2.0);
        let graph = Rect {
            y: row.y + number + space,
            height: foot.y.saturating_sub(row.y + number + 2 * space),
            ..inside
        };
        self.graph(page, graph);
    }

    /// A bar for every second, the newest one at the right edge.
    fn graph(&self, page: &mut Page, graph: Rect) {
        let high = |share: f64| {
            let height = (share / ABOVE).min(1.0) * f64::from(graph.height);
            height.round() as u32
        };
        let edge = |number: usize| graph.x + graph.width * number as u32 / SECONDS as u32;
        let from = SECONDS.saturating_sub(self.bars.len());
        for (number, (share, tone)) in (from..SECONDS).zip(&self.bars) {
            let (left, right) = (edge(number), edge(number + 1));
            let height = high(*share);
            let bar = Rect {
                x: left,
                y: graph.y + graph.height - height,
                width: (right - left) * 3 / 4,
                height,
            };
            page.canvas.fill(bar, tone.bar());
        }
        let thick = page.pixels(LIMIT);
        let line = Rect {
            y: graph.y + graph.height - high(1.0),
            height: thick,
            ..graph
        };
        let dash = page.pixels(DASH);
        page.canvas
            .fill_with(line, |x, _| match (x - line.x) / dash % 2 {
                0 => MUTED,
                _ => [0; 4],
            });
    }

    fn cameras(&self, page: &mut Page, section: Rect) {
        let inside = page.section(section, "Kamery");
        page.span(section, "posledná hodina");
        let foot = page.foot(inside, &self.news);
        let inside = Rect {
            height: foot.y.saturating_sub(inside.y + page.pixels(GAP / 2.0)),
            ..inside
        };
        let mut parts = vec![WORDS];
        parts.resize(self.cameras.len() + 1, 1.0);
        let columns = columns(inside, page.pixels(GAP / 2.0), &parts);
        let words = rows(columns[0], &LINES);
        for (row, text) in words.iter().zip(["Kamera", "", "stratené", "kvalita"]) {
            page.left(&page.pen(SMALL), *row, text, MUTED);
        }
        for (column, camera) in columns[1..].iter().zip(&self.cameras) {
            let radius = page.pixels(RADIUS);
            page.canvas.fill_round(*column, radius, PANEL);
            let rows = rows(*column, &LINES);
            let is_asleep = camera.tone == Tone::Unknown;
            let name = if is_asleep { MUTED } else { LIGHT };
            page.middle(&Pen::tag(NAME * page.unit), rows[0], &camera.name, name);
            let dot = page.pixels(DOT);
            page.dot(rows[1].x + (rows[1].width - dot) / 2, rows[1], camera.tone);
            for (row, number) in rows[2..].iter().zip([&camera.lost, &camera.quality]) {
                page.middle(&page.pen(TEXT), *row, &number.text, number.tone.text());
            }
        }
    }
}

/// How busy and how hot a part of the computer is.
fn load(percent: Option<u32>, celsius: Option<u32>) -> Said {
    let is_near = percent >= Some(NEAR_FULL) || celsius >= Some(HOT);
    let percent = percent.map(|percent| format!("{percent} %"));
    let celsius = celsius.map(|celsius| format!("{celsius} °C"));
    let known: Vec<_> = percent.into_iter().chain(celsius).collect();
    match known.is_empty() {
        true => said(NONE, Tone::Unknown),
        false => said(known.join(" · "), Tone::near(is_near)),
    }
}

fn missed(performance: &Performance) -> Said {
    // While vswitcher is only being set up there is no program that could miss one.
    let count = (performance.missed).saturating_sub(performance.missed_at_start.unwrap_or(0));
    if count == 0 {
        let since = performance.ready_at.as_deref().and_then(day_and_clock);
        let since = since.map(|since| format!("Od {since} nechýba ani jeden obraz"));
        return said(since.unwrap_or("vswitcher sa rozbieha".into()), Tone::Good);
    }
    let is_new = performance.seconds.iter().any(|second| second.missed > 0);
    let tone = if is_new { Tone::Bad } else { Tone::Good };
    let pictures = in_words(count, PICTURES);
    // There is no room for the program beside a large number.
    let what = match count {
        1..=4 => format!("Program vynechal {pictures}"),
        _ => format!("Vynechaných {pictures}"),
    };
    let last = if count == 1 { " o" } else { ", naposledy o" };
    let at = performance.missed_at.as_deref().and_then(clock);
    said(
        at.map_or(what.clone(), |at| format!("{what}{last} {at}")),
        tone,
    )
}

/// Of `2026-12-04T07:55:10+01:00` it is `4. 12. 7:55`.
fn day_and_clock(at: &str) -> Option<String> {
    let number = |range: std::ops::Range<usize>| at.get(range)?.parse::<u32>().ok();
    let (day, month, hour) = (number(8..10)?, number(5..7)?, number(11..13)?);
    Some(format!("{day}. {month}. {hour}:{}", at.get(14..16)?))
}

/// Of `2026-12-24T09:48:10+01:00` it is `9:48:10`.
fn clock(at: &str) -> Option<&str> {
    let clock = at.get(11..19)?;
    Some(clock.strip_prefix('0').unwrap_or(clock))
}

/// The one thing that is most to be known of all cameras.
fn news(cameras: &[(&Source, Option<&CameraReserve>)]) -> Said {
    let seen = || {
        let is_there = |source: &Source| !matches!(source.signal, Signal::Off | Signal::Unknown);
        cameras.iter().filter(move |(source, _)| is_there(source))
    };
    if seen().next().is_none() {
        return said("Nejde žiadna kamera", Tone::Unknown);
    }
    if let Some((source, _)) = seen().find(|(source, _)| source.signal == Signal::Lost) {
        return said(format!("{} neprichádza", source.name), Tone::Bad);
    }
    let dark = without_signal(seen().map(|(source, counted)| (*source, *counted)));
    if let Some((text, true)) = dark {
        return said(text, Tone::Near);
    }
    let losses = seen()
        .filter_map(|(source, counted)| Some((source, counted.as_ref()?.last_loss.as_ref()?)));
    let last = losses.min_by_key(|(_, loss)| loss.seconds_ago);
    let told = |(source, loss): (&&Source, &Loss)| {
        let at = clock(&loss.at).unwrap_or(&loss.at);
        format!("{}: {} o {at}", source.name, what_happened(loss))
    };
    if let Some((source, loss)) = last.filter(|(_, loss)| loss.seconds_ago < NEW) {
        return said(told((source, loss)), Tone::Near);
    }
    let reserves =
        seen().filter_map(|(source, counted)| Some((source, counted.as_ref()?.reserve_ms?)));
    if let Some((source, reserve)) = reserves.min_by_key(|(_, reserve)| *reserve)
        && reserve < NEAR_RESERVE
    {
        let name = &source.name;
        let text = match reserve {
            0.. => format!("{name} stíha len tesne, rezerva {reserve} ms"),
            _ => format!("{name} mešká o {} ms", -reserve),
        };
        return said(text, Tone::Near);
    }
    if let Some((text, _)) = dark {
        return said(text, Tone::Near);
    }
    if let Some(last) = last {
        return said(told(last), Tone::Good);
    }
    // What the camera did itself is no fault here. It is told so that people know of it.
    let dark = seen().filter_map(|(source, counted)| {
        let dark = counted.as_ref()?.no_signal.as_ref()?;
        Some((source, &dark.since, dark.until.as_ref()?))
    });
    if let Some((source, since, until)) = dark.max_by_key(|(.., until)| *until) {
        let [since, until] = [since, until].map(|at| clock(at).unwrap_or(at));
        let text = format!("{}: bez signálu {since} – {until}", source.name);
        return said(text, Tone::Unknown);
    }
    let left_out = seen()
        .filter_map(|(source, counted)| Some((source, counted.as_ref()?.last_left_out.as_ref()?)));
    if let Some((source, last)) = left_out.min_by_key(|(_, last)| last.seconds_ago) {
        let at = clock(&last.at).unwrap_or(&last.at);
        let pictures = in_words(last.pictures, PICTURES);
        let text = format!("{}: kamera neposlala {pictures} o {at}", source.name);
        return said(text, Tone::Unknown);
    }
    said("Nestratil sa ani jeden obraz", Tone::Good)
}

/// The cameras whose boxes get no picture from them now, and whether that is new.
fn without_signal<'a>(
    cameras: impl Iterator<Item = (&'a Source, Option<&'a CameraReserve>)>,
) -> Option<(String, bool)> {
    let mut all = 0;
    let mut dark = Vec::new();
    for (source, counted) in cameras {
        all += 1;
        dark.extend(no_signal(counted).map(|dark| (source.name.as_str(), dark)));
    }
    let is_new = dark.iter().any(|(_, dark)| dark.seconds < NEW);
    let text = match dark[..] {
        [] => return None,
        [(name, dark)] => {
            let since = if dark.seconds < LONG {
                clock(&dark.since).map(str::to_owned)
            } else {
                day_and_clock(&dark.since)
            };
            let since = since.unwrap_or_else(|| dark.since.clone());
            format!("{name} nedáva signál od {since}")
        }
        _ if dark.len() == all => "Žiadna kamera nedáva signál".into(),
        _ => {
            let names: Vec<_> = dark.iter().map(|(name, _)| *name).collect();
            format!("{} nedávajú signál", names.join(", "))
        }
    };
    Some((text, is_new))
}

/// While the box of the camera gets no picture from it.
fn no_signal(counted: Option<&CameraReserve>) -> Option<&NoSignal> {
    let dark = counted.and_then(|counted| counted.no_signal.as_ref());
    dark.filter(|dark| dark.until.is_none())
}

const PICTURES: [&str; 3] = ["obraz", "obrazy", "obrazov"];

/// The number with its word: for one, for two to four, and for more.
fn in_words(number: u64, words: [&str; 3]) -> String {
    let word = match number {
        1 => words[0],
        2..=4 => words[1],
        _ => words[2],
    };
    format!("{number} {word}")
}

fn what_happened(loss: &Loss) -> String {
    let words = match loss.kind {
        LossKind::Unknown => ["obraz chýba", "obrazy chýbajú", "obrazov chýba"],
        LossKind::Late => ["obraz meškal", "obrazy meškali", "obrazov meškalo"],
        LossKind::Damaged => [
            "obraz prišiel poškodený",
            "obrazy prišli poškodené",
            "obrazov prišlo poškodených",
        ],
        LossKind::Lost => [
            "obraz sa stratil",
            "obrazy sa stratili",
            "obrazov sa stratilo",
        ],
    };
    in_words(loss.pictures, words)
}

fn camera(source: &Source, counted: Option<&CameraReserve>) -> Camera {
    let reserve = counted.and_then(|counted| counted.reserve_ms);
    // What the camera did not send is no loss on the way.
    let unsent = counted.and_then(|counted| counted.left_out_in_hour);
    let lost = counted.map_or(0, |counted| counted.lost_in_hour);
    let lost = lost.saturating_sub(unsent.unwrap_or(0));
    let loss = counted.and_then(|counted| counted.last_loss.as_ref());
    let has_just_lost = loss.is_some_and(|loss| loss.seconds_ago < NEW);
    let tone = match source.signal {
        Signal::Ok | Signal::Late => {
            let is_near = reserve.is_some_and(|reserve| reserve < NEAR_RESERVE);
            let is_late = source.signal == Signal::Late;
            Tone::near(is_near || has_just_lost || is_late || no_signal(counted).is_some())
        }
        Signal::Lost => Tone::Bad,
        Signal::Off | Signal::Unknown => Tone::Unknown,
    };
    // Above the word it stands beside, so the number alone is enough.
    let name = source.name.strip_prefix("Cam ").unwrap_or(&source.name);
    Camera {
        name: name.into(),
        tone,
        lost: match tone {
            Tone::Unknown => said(NONE, tone),
            _ => said(lost.to_string(), Tone::near(has_just_lost)),
        },
        quality: match counted.and_then(|counted| counted.quality) {
            Some(it) => said(it.bits_per_pixel.to_string(), Tone::near(it.is_lower())),
            None => said(NONE, Tone::Unknown),
        },
    }
}

fn outputs(state: &State) -> Said {
    let on = || state.ndi.values().filter(|output| output.on);
    let (all, good) = (
        on().count(),
        on().filter(|output| output.signal == Signal::Ok).count(),
    );
    match all {
        0 => said("vypnuté", Tone::Unknown),
        _ if good == all => said(format!("{good} z {all}"), Tone::Good),
        _ => said(format!("{good} z {all}"), Tone::Bad),
    }
}

fn recording(state: &State) -> Said {
    let recording = &state.recording;
    let of_program =
        |alert: &vs_api::Alert| alert.code == AlertCode::NotRecording && alert.source.is_none();
    match (&recording.file, recording.repeated) {
        (Some(_), 0) => said("bez diery", Tone::Good),
        (Some(_), repeated) => said(format!("chýba {repeated}"), Tone::Near),
        _ if state.alerts.iter().any(of_program) => said("nejde", Tone::Bad),
        _ if recording.active => said("začína sa", Tone::Near),
        _ => said("vypnutá", Tone::Unknown),
    }
}

fn sound(state: &State) -> Said {
    match state.sound.signal {
        Signal::Ok => said("ide", Tone::Good),
        // The part that takes the sound is there and says so. Without it the sound is lost too.
        Signal::Off if state.recorder.disk.is_some() => said("vypnutý", Tone::Unknown),
        _ => said("nejde", Tone::Bad),
    }
}

fn lines(page: &mut Page, section: Rect, title: &str, lines: &[Line; 4]) {
    let inside = page.section(section, title);
    for (row, Line { name, value }) in rows(inside, &[1.0; 4]).into_iter().zip(lines) {
        page.dot(row.x, row, value.tone);
        let pen = page.pen(TEXT);
        let aside = page.pixels(DOT * 1.8);
        let beside = Rect {
            x: row.x + aside,
            width: row.width - aside,
            ..row
        };
        let name = beside_value(&pen, name, &value.text, beside.width as f32);
        page.left(&pen, beside, &name, LIGHT);
        page.right(&pen, beside, &value.text, value.tone.text());
    }
}

/// As much of the name as fits in a line with its value.
fn beside_value(pen: &Pen, name: &str, value: &str, width: f32) -> String {
    let free = width - pen.width(value) - pen.width(" ");
    pen.fit(name, free)
}

/// What it is painted on.
struct Page {
    canvas: Canvas,
    /// A hundredth of the width of the view, in pixels.
    unit: f32,
}

impl Page {
    fn pixels(&self, length: f32) -> u32 {
        pixels(length * self.unit)
    }

    fn pen(&self, size: f32) -> Pen {
        Pen::text(size * self.unit)
    }

    /// The ground of a part with its title. Gives what is left under that.
    fn section(&mut self, whole: Rect, title: &str) -> Rect {
        let radius = self.pixels(RADIUS);
        self.canvas.fill_round(whole, radius, SECTION);
        let inside = shrunk(whole, self.pixels(PADDING.0), self.pixels(PADDING.1));
        let height = self.pixels(TITLE);
        let head = Rect { height, ..inside };
        self.left(&self.pen(HEADING), head, title, MUTED);
        Rect {
            y: inside.y + height,
            height: inside.height.saturating_sub(height),
            ..inside
        }
    }

    /// Of what time a part tells, beside its title.
    fn span(&mut self, whole: Rect, text: &str) {
        let inside = shrunk(whole, self.pixels(PADDING.0), self.pixels(PADDING.1));
        let height = self.pixels(TITLE);
        self.right(&self.pen(SMALL), Rect { height, ..inside }, text, MUTED);
    }

    /// The last line of a part. Gives its place.
    fn foot(&mut self, inside: Rect, said: &Said) -> Rect {
        let height = self.pixels(TITLE);
        let foot = Rect {
            y: inside.y + inside.height.saturating_sub(height),
            height,
            ..inside
        };
        self.left(&self.pen(SMALL), foot, &said.text, said.tone.text());
        foot
    }

    /// In the middle of the height of `row`, from this place on.
    fn dot(&mut self, x: u32, row: Rect, tone: Tone) {
        let size = self.pixels(DOT);
        let dot = Rect {
            x,
            y: row.y + row.height.saturating_sub(size) / 2,
            width: size,
            height: size,
        };
        self.canvas.fill_round(dot, size, tone.dot());
    }

    fn left(&mut self, pen: &Pen, inside: Rect, text: &str, colour: Colour) {
        self.write(pen, inside, text, colour, 0.0);
    }

    fn middle(&mut self, pen: &Pen, inside: Rect, text: &str, colour: Colour) {
        self.write(pen, inside, text, colour, 0.5);
    }

    fn right(&mut self, pen: &Pen, inside: Rect, text: &str, colour: Colour) {
        self.write(pen, inside, text, colour, 1.0);
    }

    /// `part` of what the text leaves free is before it.
    fn write(&mut self, pen: &Pen, inside: Rect, text: &str, colour: Colour, part: f32) {
        let text = pen.fit(text, inside.width as f32);
        let free = inside.width as f32 - pen.width(&text);
        let x = inside.x as f32 + free * part;
        self.canvas.write(pen, x, inside, &text, colour);
    }
}

fn shrunk(rect: Rect, across: u32, down: u32) -> Rect {
    Rect {
        x: rect.x + across,
        y: rect.y + down,
        width: rect.width.saturating_sub(2 * across),
        height: rect.height.saturating_sub(2 * down),
    }
}

/// Divides a length with gaps between the parts. Gives where each part starts and how long it is.
fn divided(length: u32, gap: u32, parts: &[f32]) -> Vec<(u32, u32)> {
    let sum: f32 = parts.iter().sum();
    let free = length.saturating_sub(gap * (parts.len() as u32 - 1)) as f32;
    let mut before = 0.0;
    let mut part = |(n, part): (u32, &f32)| {
        let start = (free * before / sum).round() as u32;
        before += part;
        let end = (free * before / sum).round() as u32;
        (start + n * gap, end - start)
    };
    (0..).zip(parts).map(&mut part).collect()
}

fn columns(rect: Rect, gap: u32, parts: &[f32]) -> Vec<Rect> {
    let column = |(start, width)| Rect {
        x: rect.x + start,
        width,
        ..rect
    };
    let places = divided(rect.width, gap, parts);
    places.into_iter().map(column).collect()
}

fn rows(rect: Rect, parts: &[f32]) -> Vec<Rect> {
    let row = |(start, height)| Rect {
        y: rect.y + start,
        height,
        ..rect
    };
    let places = divided(rect.height, 0, parts);
    places.into_iter().map(row).collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use vs_api::{Alert, Computer, Disk, FalseColor, LeftOut, Quality, SourceId, Stream};
    use vs_core::Switcher;

    use super::*;

    /// A strih where all is well: three cameras, and all outputs over NDI are on.
    fn well() -> (State, Performance) {
        let mut switcher = Switcher::new(vs_desk::strih("strih-test", "1.2.3")).unwrap();
        for camera in ["cam2", "cam3", "cam5"] {
            switcher.set_signal(&camera.into(), Signal::Ok).unwrap();
        }
        let mut state = switcher.state();
        for output in state.ndi.values_mut() {
            output.on = true;
            output.signal = Signal::Ok;
        }
        state.sound.signal = Signal::Ok;
        state.recorder.disk = Some(Disk {
            free_gb: 333,
            may_go_gb: 0,
            minutes_left: 2000,
        });
        state.recording.active = true;
        state.recording.file = Some("2026-12-24 13-48-10.mkv".into());
        state.alerts.clear();
        let second = |n: u32| Second {
            longest_ms: 5.0 + f64::from(n * 7 % 5) * 0.4,
            missed: 0,
        };
        let camera = |(source, reserve): (&Source, Option<i64>)| CameraReserve {
            camera: source.id.clone(),
            reserve_ms: reserve,
            lost_in_hour: 0,
            last_loss: None,
            left_out_in_hour: Some(0),
            last_left_out: None,
            no_signal: None,
            quality: reserve.map(|_| quality(8)),
        };
        let reserves = [None, Some(19), Some(18), None, Some(5), None, None];
        let performance = Performance {
            slot_ms: 33.3,
            seconds: (0..60).map(second).collect(),
            missed: 2,
            missed_at: Some("2026-12-24T07:55:01+01:00".into()),
            missed_at_start: Some(2),
            ready_at: Some("2026-12-24T07:55:11+01:00".into()),
            cameras: state.sources.iter().zip(reserves).map(camera).collect(),
            stream: Some(Stream {
                address: "stream:7100".into(),
                quality: Some(quality(8)),
            }),
            computer: Computer {
                clock_locked: Some(true),
                card_percent: Some(84),
                card_celsius: Some(48),
                processor_percent: Some(24),
                processor_celsius: Some(57),
                ..Computer::default()
            },
        };
        (state, performance)
    }

    fn quality(bits_per_pixel: u32) -> Quality {
        Quality {
            bits_per_pixel,
            lowest_in_hour: 4,
        }
    }

    fn loss(kind: LossKind, pictures: u64, seconds_ago: u64) -> Loss {
        Loss {
            at: "2026-12-27T10:51:33+01:00".into(),
            seconds_ago,
            pictures,
            kind,
        }
    }

    /// The same strih when it does not keep up.
    fn badly() -> (State, Performance) {
        let (mut state, mut performance) = well();
        for (n, ms) in [(41, 24.9), (42, 25.0), (44, 28.0), (59, 27.2)] {
            performance.seconds[n].longest_ms = ms;
        }
        performance.seconds[43] = Second {
            longest_ms: 70.0,
            missed: 1,
        };
        performance.missed = 3;
        performance.missed_at = Some("2026-12-24T10:41:52+01:00".into());
        performance.cameras[2].reserve_ms = Some(4);
        performance.cameras[1].quality = None;
        performance.cameras[4].lost_in_hour = 12;
        performance.cameras[4].last_loss = Some(loss(LossKind::Lost, 12, 40));
        performance.cameras[4].quality = Some(quality(6));
        performance.computer.card_percent = Some(88);
        performance.computer.processor_celsius = Some(91);
        state.sources[1].signal = Signal::Lost;
        state.recorder.disk.as_mut().unwrap().minutes_left = 48;
        state.recording.repeated = 1;
        alert(&mut state, AlertCode::ProgramUnheard, None);
        (state, performance)
    }

    fn alert(state: &mut State, code: AlertCode, source: Option<SourceId>) {
        state.alerts.push(Alert {
            code,
            source,
            text: String::new(),
            reason: None,
        });
    }

    fn field(width: u32, height: u32) -> Spot {
        Spot {
            x: 427,
            y: 1200,
            width,
            height,
            source: Some(SourceId::STATUS.into()),
            false_color: FalseColor::Off,
            is_alone: false,
        }
    }

    /// Compares it with the picture that was looked at. What it is now is written beside the build.
    fn looks_like(name: &str, (state, performance): (State, Performance)) {
        let panel = Panel::of(&state, &performance);
        let plate = panel.paint(2560, &field(2133, 240)).unwrap();
        assert_eq!((plate.x, plate.y), (427, 1200));
        let now = image::RgbaImage::from_raw(plate.width, plate.height, plate.pixels).unwrap();
        let place = std::env::temp_dir().join(format!("vswitcher-{name}"));
        now.save(&place).unwrap();
        let known = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join(name);
        let known = image::open(&known).unwrap().into_rgba8();
        assert_eq!(now.dimensions(), known.dimensions());
        let other = now.enumerate_pixels().zip(known.pixels());
        let mut other = other.filter(|((.., now), known)| now != known);
        if let Some(((x, y, _), _)) = other.next() {
            panic!("it is another one from {x}, {y} on: {}", place.display());
        }
    }

    fn line(panel: &Panel, name: &str) -> (String, Tone) {
        let mut lines = panel.out.iter().chain(&panel.computer);
        let line = lines.find(|line| line.name == name).unwrap();
        (line.value.text.clone(), line.value.tone)
    }

    /// What a line says after a change of the strih where all is well.
    fn after(name: &str, change: impl FnOnce(&mut State, &mut Performance)) -> (String, Tone) {
        let (mut state, mut performance) = well();
        change(&mut state, &mut performance);
        line(&Panel::of(&state, &performance), name)
    }

    fn is(text: &str, tone: Tone) -> (String, Tone) {
        (text.into(), tone)
    }

    #[test]
    fn a_missed_picture_is_red_for_a_minute_and_its_time_stays() {
        let (_, mut performance) = well();
        assert_eq!(
            missed(&performance),
            said("Od 24. 12. 7:55 nechýba ani jeden obraz", Tone::Good),
            "two were missed at the start"
        );
        performance.missed_at = Some("2026-12-24T10:41:52+01:00".into());
        for (count, text) in [
            (1, "Program vynechal 1 obraz o 10:41:52"),
            (2, "Program vynechal 2 obrazy, naposledy o 10:41:52"),
            (4, "Program vynechal 4 obrazy, naposledy o 10:41:52"),
            (5, "Vynechaných 5 obrazov, naposledy o 10:41:52"),
        ] {
            performance.missed = 2 + count;
            assert_eq!(missed(&performance), said(text, Tone::Good));
        }
        performance.seconds[0].missed = 1;
        assert_eq!(missed(&performance).tone, Tone::Bad);
        performance.missed_at = None;
        assert_eq!(missed(&performance).text, "Vynechaných 5 obrazov");
        // It has just started, and the graph shows what was missed then.
        performance.missed = 2;
        assert_eq!(missed(&performance).tone, Tone::Good);
        performance.ready_at = None;
        assert_eq!(missed(&performance).text, "vswitcher sa rozbieha");
        assert_eq!(
            day_and_clock("2026-01-09T18:05"),
            Some("9. 1. 18:05".into())
        );
    }

    #[test]
    fn a_camera_has_the_colour_of_what_is_worst() {
        let (state, performance) = well();
        let one = |signal, reserve_ms, lost: Option<(u64, u64)>| {
            let source = Source {
                signal,
                ..state.sources[1].clone()
            };
            let counted = CameraReserve {
                reserve_ms,
                lost_in_hour: lost.map_or(0, |(pictures, _)| pictures),
                last_loss: lost.map(|(pictures, ago)| loss(LossKind::Late, pictures, ago)),
                left_out_in_hour: None,
                ..performance.cameras[1].clone()
            };
            let camera = camera(&source, Some(&counted));
            assert_eq!(camera.name, "2");
            (camera.lost, camera.tone)
        };
        let is = |lost: &str, colour, tone| (said(lost, colour), tone);
        let (good, near) = (Tone::Good, Tone::Near);
        assert_eq!(one(Signal::Ok, Some(5), None), is("0", good, good));
        assert_eq!(one(Signal::Ok, Some(4), None), is("0", good, near));
        assert_eq!(one(Signal::Ok, None, None), is("0", good, good));
        assert_eq!(one(Signal::Late, Some(9), None), is("0", good, near));
        let lost = |ago| one(Signal::Ok, Some(20), Some((7, ago)));
        assert_eq!(lost(599), is("7", near, near));
        assert_eq!(lost(600), is("7", good, good), "ten minutes ago");
        let gone = one(Signal::Lost, None, Some((7, 600)));
        assert_eq!(gone, is("7", good, Tone::Bad));
        let off = one(Signal::Off, Some(9), Some((7, 1)));
        assert_eq!(off, is("–", Tone::Unknown, Tone::Unknown));
        for (until, tone) in [(None, near), (Some("2026-12-27T09:04:00+01:00"), good)] {
            let counted = CameraReserve {
                no_signal: Some(dark(24, until)),
                ..performance.cameras[1].clone()
            };
            assert_eq!(camera(&state.sources[1], Some(&counted)).tone, tone);
        }
        let mut crane = state.sources[1].clone();
        crane.name = "Kran".into();
        let crane = camera(&crane, None);
        assert_eq!(
            (crane.name.as_str(), crane.lost.text.as_str()),
            ("Kran", "0")
        );
        assert_eq!(Panel::of(&state, &performance).cameras.len(), 7);
    }

    /// What is told of the cameras after a change of the strih where all is well.
    fn told(change: impl FnOnce(&mut State, &mut Performance)) -> (String, Tone) {
        let (mut state, mut performance) = well();
        change(&mut state, &mut performance);
        let news = Panel::of(&state, &performance).news;
        (news.text, news.tone)
    }

    #[test]
    fn one_line_says_what_is_most_to_be_known_of_the_cameras() {
        let nothing = is("Nestratil sa ani jeden obraz", Tone::Good);
        assert_eq!(told(|_, _| ()), nothing);
        let lost = |performance: &mut Performance, number: usize, ago| {
            performance.cameras[number].last_loss = Some(loss(LossKind::Late, 1, ago));
        };
        let late = "Cam 5: 1 obraz meškal o 10:51:33";
        assert_eq!(told(|_, now| lost(now, 4, 599)), is(late, Tone::Near));
        assert_eq!(told(|_, now| lost(now, 4, 600)), is(late, Tone::Good));
        let two = told(|_, now| {
            lost(now, 1, 20);
            lost(now, 4, 19);
        });
        assert_eq!(two, is(late, Tone::Near), "the newest one");

        let tight = "Cam 3 stíha len tesne, rezerva 4 ms";
        let reserve = |ago, reserve| {
            told(|_, now| {
                lost(now, 4, ago);
                now.cameras[2].reserve_ms = Some(reserve);
            })
        };
        assert_eq!(reserve(600, 4), is(tight, Tone::Near));
        assert_eq!(reserve(600, 5), is(late, Tone::Good));
        assert_eq!(reserve(599, 4), is(late, Tone::Near));
        assert_eq!(reserve(600, -3), is("Cam 3 mešká o 3 ms", Tone::Near));
        let nothing_left = "Cam 3 stíha len tesne, rezerva 0 ms";
        assert_eq!(reserve(600, 0), is(nothing_left, Tone::Near));

        let gone = told(|state, now| {
            lost(now, 4, 0);
            state.sources[1].signal = Signal::Lost;
        });
        assert_eq!(gone, is("Cam 2 neprichádza", Tone::Bad));
        // Nobody misses one that is off.
        let off = told(|state, now| {
            lost(now, 4, 0);
            state.sources[4].signal = Signal::Off;
        });
        assert_eq!(off, nothing);
        let none = told(|state, _| {
            for source in &mut state.sources {
                source.signal = Signal::Unknown;
            }
        });
        assert_eq!(none, is("Nejde žiadna kamera", Tone::Unknown));
    }

    fn dark(seconds: u64, until: Option<&str>) -> NoSignal {
        NoSignal {
            since: "2026-12-27T09:03:36+01:00".into(),
            until: until.map(Into::into),
            seconds,
        }
    }

    #[test]
    fn what_a_camera_did_not_send_is_not_among_its_losses() {
        let (state, performance) = well();
        let lost = |lost_in_hour, left_out_in_hour| {
            let counted = CameraReserve {
                lost_in_hour,
                left_out_in_hour,
                ..performance.cameras[1].clone()
            };
            camera(&state.sources[1], Some(&counted)).lost.text
        };
        assert_eq!(lost(14, Some(11)), "3");
        assert_eq!(lost(14, None), "14", "its box does not say it");
    }

    #[test]
    fn a_camera_without_a_signal_is_told_from_a_loss() {
        let ends = ["2026-12-27T09:04:00+01:00", "2026-12-27T09:34:50+01:00"];
        let dark = |performance: &mut Performance, number: usize, until: Option<&str>| {
            performance.cameras[number].no_signal = Some(dark(24, until));
        };
        let lasts = |performance: &mut Performance, number: usize, seconds| {
            performance.cameras[number].no_signal = Some(self::dark(seconds, None));
        };
        let new_loss = |performance: &mut Performance| {
            performance.cameras[4].last_loss = Some(loss(LossKind::Late, 1, 20));
        };
        let one = told(|_, now| {
            dark(now, 2, None);
            new_loss(now);
        });
        assert_eq!(one, is("Cam 3 nedáva signál od 9:03:36", Tone::Near));
        let two = told(|_, now| [1, 4].iter().for_each(|n| dark(now, *n, None)));
        assert_eq!(two, is("Cam 2, Cam 5 nedávajú signál", Tone::Near));
        let all = told(|_, now| (0..7).for_each(|n| dark(now, n, None)));
        assert_eq!(all, is("Žiadna kamera nedáva signál", Tone::Near));
        let off = told(|_, now| dark(now, 0, None));
        assert_eq!(off.0, "Nestratil sa ani jeden obraz", "that one is off");

        // After ten minutes something new is more to be known, and after half a day the clock alone says nothing.
        let long = |seconds| {
            told(|_, now| {
                lasts(now, 2, seconds);
                new_loss(now);
            })
        };
        assert_eq!(long(599).0, "Cam 3 nedáva signál od 9:03:36");
        assert_eq!(long(600).0, "Cam 5: 1 obraz meškal o 10:51:33");
        let long = |seconds| told(|_, now| lasts(now, 2, seconds)).0;
        assert_eq!(long(43_199), "Cam 3 nedáva signál od 9:03:36");
        assert_eq!(long(43_200), "Cam 3 nedáva signál od 27. 12. 9:03");
        let one_new = told(|_, now| {
            lasts(now, 1, 86_400);
            lasts(now, 2, 5);
            new_loss(now);
        });
        assert_eq!(one_new, is("Cam 2, Cam 3 nedávajú signál", Tone::Near));

        let over = told(|_, now| {
            dark(now, 1, Some(ends[0]));
            dark(now, 2, Some(ends[1]));
            dark(now, 4, Some(ends[0]));
        });
        let text = "Cam 3: bez signálu 9:03:36 – 9:34:50";
        assert_eq!(over, is(text, Tone::Unknown), "the newest one");
        let loss = told(|_, now| {
            dark(now, 2, Some(ends[0]));
            new_loss(now);
        });
        assert_eq!(loss.0, "Cam 5: 1 obraz meškal o 10:51:33");
    }

    #[test]
    fn what_a_camera_did_not_send_is_told() {
        let left_out = |pictures, seconds_ago| {
            Some(LeftOut {
                at: "2026-12-27T08:48:12+01:00".into(),
                seconds_ago,
                pictures,
            })
        };
        for (pictures, words) in [
            (1, "1 obraz"),
            (2, "2 obrazy"),
            (4, "4 obrazy"),
            (5, "5 obrazov"),
        ] {
            let text = format!("Cam 3: kamera neposlala {words} o 8:48:12");
            let one = told(|_, now| {
                now.cameras[1].last_left_out = left_out(9, 21);
                now.cameras[2].last_left_out = left_out(pictures, 20);
            });
            assert_eq!(one, is(&text, Tone::Unknown));
        }
        let changed = told(|_, now| {
            now.cameras[2].last_left_out = left_out(3, 1);
            let until = Some("2026-12-27T09:04:00+01:00");
            now.cameras[2].no_signal = Some(dark(24, until));
        });
        assert_eq!(changed.0, "Cam 3: bez signálu 9:03:36 – 9:04:00");
    }

    #[test]
    fn a_loss_is_told_in_words() {
        use LossKind::*;
        for (kind, pictures, text) in [
            (Late, 1, "1 obraz meškal"),
            (Late, 2, "2 obrazy meškali"),
            (Late, 5, "5 obrazov meškalo"),
            (Damaged, 1, "1 obraz prišiel poškodený"),
            (Damaged, 4, "4 obrazy prišli poškodené"),
            (Damaged, 11, "11 obrazov prišlo poškodených"),
            (Lost, 1, "1 obraz sa stratil"),
            (Lost, 3, "3 obrazy sa stratili"),
            (Lost, 73, "73 obrazov sa stratilo"),
            (Unknown, 2, "2 obrazy chýbajú"),
        ] {
            assert_eq!(what_happened(&loss(kind, pictures, 0)), text);
        }
    }

    /// In the field of the multiview, whose places are as wide as [`Panel::paint`] makes them.
    #[test]
    fn the_longest_sentences_have_room() {
        let unit = 25.6;
        let whole = Rect {
            x: 0,
            y: 0,
            width: 2133,
            height: 240,
        };
        let gap = pixels(GAP * unit);
        let parts = columns(shrunk(whole, gap, gap), gap, &PARTS);
        let has_room = |part: usize, text: &str| {
            let inside = shrunk(parts[part], pixels(PADDING.0 * unit), 0);
            let pen = Pen::text(SMALL * unit);
            assert_eq!(pen.fit(text, inside.width as f32), text);
        };
        let (_, mut performance) = well();
        performance.ready_at = Some("2026-12-24T17:55:11+01:00".into());
        has_room(0, &missed(&performance).text);
        performance.missed_at = Some("2026-12-24T20:48:58+01:00".into());
        for count in [4, 88_888] {
            performance.missed = 2 + count;
            has_room(0, &missed(&performance).text);
        }
        for text in [
            "Cam 6: 888 obrazov prišlo poškodených o 20:48:58",
            "Cam 6: kamera neposlala 888 obrazov o 20:48:58",
            "Cam 1, Cam 2, Cam 3, Cam 4, Cam 5, Cam 6 nedávajú signál",
        ] {
            has_room(1, text);
        }
    }

    #[test]
    fn a_camera_with_a_lower_quality_says_it_and_still_comes_whole() {
        let (state, performance) = well();
        let one = |quality| {
            let counted = CameraReserve {
                quality,
                ..performance.cameras[1].clone()
            };
            let camera = camera(&state.sources[1], Some(&counted));
            assert_eq!(camera.tone, Tone::Good);
            camera.quality
        };
        assert_eq!(one(Some(quality(8))), said("8", Tone::Good));
        assert_eq!(one(Some(quality(7))), said("7", Tone::Near));
        assert_eq!(one(Some(quality(4))), said("4", Tone::Near));
        assert_eq!(one(None), said("–", Tone::Unknown), "it comes over NDI");
        let nobody = camera(&state.sources[1], None);
        assert_eq!(nobody.quality, said("–", Tone::Unknown));
    }

    #[test]
    fn what_goes_out_is_told() {
        let stream = |code| after("Stream", |state, _| alert(state, code, None));
        assert_eq!(stream(AlertCode::ProgramUnheard), is("nejde", Tone::Bad));
        assert_eq!(stream(AlertCode::SourceLost), is("kvalita 8", Tone::Good));
        let quality = |bits: Option<u32>| {
            after("Stream", |_, told| {
                let stream = told.stream.as_mut().unwrap();
                stream.quality = bits.map(quality);
            })
        };
        assert_eq!(quality(Some(7)), is("kvalita 7", Tone::Near));
        assert_eq!(quality(None), is("ide", Tone::Good), "it has just begun");

        let ndi = |change: fn(usize, &mut vs_api::NdiOutput)| {
            after("NDI výstupy", |state, _| {
                let outputs = state.ndi.values_mut().enumerate();
                outputs.for_each(|(n, output)| change(n, output));
            })
        };
        assert_eq!(ndi(|_, _| {}), is("5 z 5", Tone::Good));
        assert_eq!(ndi(|n, output| output.on = n > 0), is("4 z 4", Tone::Good));
        let lost = ndi(|n, output| {
            if n == 0 {
                output.signal = Signal::Lost;
            }
        });
        assert_eq!(lost, is("4 z 5", Tone::Bad));
        assert_eq!(
            ndi(|_, output| output.on = false),
            is("vypnuté", Tone::Unknown)
        );

        let sound = |signal, runs: bool| {
            after("Zvuk z pultu", |state, _| {
                state.sound.signal = signal;
                state.recorder.disk = state.recorder.disk.filter(|_| runs);
            })
        };
        assert_eq!(sound(Signal::Lost, true), is("nejde", Tone::Bad));
        assert_eq!(sound(Signal::Off, true), is("vypnutý", Tone::Unknown));
        assert_eq!(sound(Signal::Off, false), is("nejde", Tone::Bad));
    }

    #[test]
    fn a_recording_is_whole_or_it_is_told() {
        let recording = |file: bool, active, alerted: Option<Option<&str>>| {
            after("Nahrávka", |state, _| {
                state.recording.active = active;
                state.recording.file.take_if(|_| !file);
                if let Some(source) = alerted {
                    alert(state, AlertCode::NotRecording, source.map(SourceId::from));
                }
            })
        };
        assert_eq!(recording(true, true, None), is("bez diery", Tone::Good));
        assert_eq!(
            recording(true, false, None).1,
            Tone::Good,
            "it is being closed"
        );
        assert_eq!(recording(false, false, None), is("vypnutá", Tone::Unknown));
        assert_eq!(recording(false, true, None), is("začína sa", Tone::Near));
        assert_eq!(recording(false, true, Some(None)), is("nejde", Tone::Bad));
        let of_camera = recording(false, true, Some(Some("cam2")));
        assert_eq!(of_camera, is("začína sa", Tone::Near));
        let holes = after("Nahrávka", |state, _| state.recording.repeated = 3);
        assert_eq!(holes, is("chýba 3", Tone::Near));
    }

    #[test]
    fn what_the_computer_does_not_say_is_never_green() {
        let nobody = |_: &mut State, told: &mut Performance| told.computer = Computer::default();
        for name in ["Hodiny", "Karta", "Procesor"] {
            assert_eq!(after(name, nobody), is("–", Tone::Unknown), "{name}");
        }
        let away = after("Disk", |state, _| state.recorder.disk = None);
        assert_eq!(away, is("–", Tone::Unknown));
        for (minutes, text, tone) in [
            (0, "0 min", Tone::Near),
            (59, "59 min", Tone::Near),
            (60, "1 h 0 min", Tone::Good),
            (2000, "33 h 20 min", Tone::Good),
        ] {
            let disk = after("Disk", |state, _| {
                state.recorder.disk.as_mut().unwrap().minutes_left = minutes;
            });
            assert_eq!(disk, is(text, tone));
        }
        let apart = after("Hodiny", |_, told| told.computer.clock_locked = Some(false));
        assert_eq!(apart, is("mimo taktu", Tone::Near));
        let failed = after("Karta", |state, _| {
            alert(state, AlertCode::CardFailed, None)
        });
        assert_eq!(failed, is("nejde", Tone::Bad));
        let (state, _) = well();
        let panel = Panel::of(&state, &Performance::default());
        assert_eq!((panel.time, panel.bars), (said("–", Tone::Unknown), vec![]));
    }

    #[test]
    fn beside_how_busy_a_part_is_stands_how_hot_it_is() {
        for (percent, celsius, text, tone) in [
            (Some(84), Some(89), "84 % · 89 °C", Tone::Good),
            (Some(85), Some(40), "85 % · 40 °C", Tone::Near),
            (Some(27), Some(90), "27 % · 90 °C", Tone::Near),
            (Some(27), None, "27 %", Tone::Good),
            (None, Some(57), "57 °C", Tone::Good),
            (None, None, "–", Tone::Unknown),
        ] {
            let processor = after("Procesor", |_, told| {
                told.computer.processor_percent = percent;
                told.computer.processor_celsius = celsius;
            });
            assert_eq!(processor, is(text, tone));
            let card = after("Karta", |_, told| {
                told.computer.card_percent = percent;
                told.computer.card_celsius = celsius;
            });
            assert_eq!(card, is(text, tone));
        }
    }

    #[test]
    fn a_name_leaves_room_for_its_value() {
        let letters = 25.6;
        let pen = Pen::text(TEXT * letters);
        let line = |panel: f32| {
            let part = (panel - 5.0 * GAP) / PARTS.iter().sum::<f32>();
            (part - 2.0 * PADDING.0 - DOT * 1.8) * letters
        };
        let name = |percent, celsius, width| {
            let value = load(Some(percent), Some(celsius)).text;
            let name = beside_value(&pen, "Procesor", &value, width);
            let long = pen.width(&name) + pen.width(" ") + pen.width(&value);
            assert!(long <= width, "{name} {value}: {long} of {width}");
            name
        };
        // In a panel over four of five columns, and in the narrowest one.
        assert_eq!(name(100, 100, line(80.0)), "Procesor");
        assert_eq!(name(27, 57, line(LEAST.0)), "Procesor");
        for celsius in [57, 100] {
            let cut = name(100, celsius, line(LEAST.0));
            assert!(cut.starts_with("Proc") && cut.ends_with('…'), "{cut}");
        }
    }

    #[test]
    fn it_needs_room() {
        let (state, performance) = well();
        let panel = Panel::of(&state, &performance);
        let paints = |view, width, height| {
            let plate = panel.paint(view, &field(width, height));
            plate.map(|plate| (plate.width, plate.height, plate.pixels.len()))
        };
        assert_eq!(paints(1000, 600, 70), Some((600, 70, 600 * 70 * 4)));
        assert_eq!(paints(1000, 599, 70), None);
        assert_eq!(paints(1000, 600, 69), None);
        assert_eq!(paints(600, 360, 42), Some((360, 42, 360 * 42 * 4)));
        assert_eq!(paints(599, 590, 400), None);
    }

    #[test]
    fn it_looks_as_it_was_approved() {
        looks_like("panel-well.png", well());
        looks_like("panel-badly.png", badly());
    }
}
