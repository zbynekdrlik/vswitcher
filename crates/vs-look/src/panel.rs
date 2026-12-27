//! The panel that says whether vswitcher keeps up, as approved with `docs/mockups/operator-status-v1.html`, A.

use vs_api::{AlertCode, CameraReserve, Performance, Second, Signal, Source, SourceKind, State};

use crate::colour::{FREE, LIGHT, MUTED, PANEL, PREVIEW, PROGRAM, WARNING};
use crate::painter::pixels;
use crate::{Canvas, Colour, Pen, Plate, Rect, Spot};

/// A picture that took this part of its time is near the limit: 25 of 33 ms.
const NEAR_TIME: f64 = 0.75;
/// A camera with less in hand is near it, in ms.
const NEAR_RESERVE: i64 = 5;
/// So are the card and the processor from this on, in percent.
const NEAR_FULL: u32 = 85;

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
/// How high the lines of a camera are to each other: its name, the dot and the three numbers.
const LINES: [f32; 5] = [1.6, 0.9, 1.4, 1.4, 1.4];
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
    reserve: String,
    lost: String,
    tone: Tone,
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
        let has_alert = |code| state.alerts.iter().any(|alert| alert.code == code);
        let busy = |percent: Option<u32>| match percent {
            Some(percent) => said(format!("{percent} %"), Tone::near(percent >= NEAR_FULL)),
            None => said(NONE, Tone::Unknown),
        };
        Self {
            time: last.map_or(said(NONE, Tone::Unknown), |second| {
                said(format!("{:.0}", second.longest_ms), tone(second))
            }),
            limit: format!("z {slot_ms:.0} ms"),
            bars: seconds.iter().map(bar).collect(),
            missed: missed(performance),
            cameras: (state.sources.iter())
                .filter(|source| source.kind == SourceKind::Camera)
                .map(|source| {
                    let same = |camera: &&CameraReserve| camera.camera == source.id;
                    camera(source, performance.cameras.iter().find(same))
                })
                .collect(),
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
                        false => busy(computer.card_percent),
                        true => said("nejde", Tone::Bad),
                    }
                }),
                line("Procesor", busy(computer.processor_percent)),
                line("Disk", {
                    let is_low = has_alert(AlertCode::DiskLow);
                    let disk = state.recorder.disk;
                    disk.map_or(said(NONE, Tone::Unknown), |disk| {
                        said(format!("{} GB", disk.free_gb), Tone::near(is_low))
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
        let inside = page.section(section, "Výroba obrazu");
        let title = Rect {
            height: page.pixels(TITLE),
            y: section.y + page.pixels(PADDING.1),
            ..inside
        };
        let small = page.pen(SMALL);
        page.right(&small, title, "posledná minúta", MUTED);

        let [number, below] = [NUMBER, TITLE].map(|height| page.pixels(height));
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

        let foot = Rect {
            y: inside.y + inside.height - below,
            height: below,
            ..inside
        };
        page.left(
            &page.pen(SMALL),
            foot,
            &self.missed.text,
            self.missed.tone.text(),
        );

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
        let mut parts = vec![WORDS];
        parts.resize(self.cameras.len() + 1, 1.0);
        let columns = columns(inside, page.pixels(GAP / 2.0), &parts);
        let words = rows(columns[0], &LINES);
        for (row, text) in words
            .iter()
            .zip(["Kamera", "", "rezerva ms", "stratené", "kvalita"])
        {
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
            let numbers = [&camera.reserve, &camera.lost].map(|text| (text, camera.tone));
            let quality = (&camera.quality.text, camera.quality.tone);
            for (row, (text, tone)) in rows[2..].iter().zip(numbers.into_iter().chain([quality])) {
                page.middle(&page.pen(TEXT), *row, text, tone.text());
            }
        }
    }
}

fn missed(performance: &Performance) -> Said {
    let count = performance.missed;
    let is_new = performance.seconds.iter().any(|second| second.missed > 0);
    let tone = if is_new { Tone::Bad } else { Tone::Good };
    let what = match count {
        0 => return said("Vynechané obrazy: 0", tone),
        1 => "Vynechaný 1 obraz".into(),
        2..=4 => format!("Vynechané {count} obrazy"),
        _ => format!("Vynechaných {count} obrazov"),
    };
    // Of `2026-12-24T13:48:10+01:00` only the time.
    let at = performance
        .missed_at
        .as_deref()
        .and_then(|at| at.get(11..19));
    said(
        at.map_or(what.clone(), |at| format!("{what}, naposledy {at}")),
        tone,
    )
}

fn camera(source: &Source, counted: Option<&CameraReserve>) -> Camera {
    let reserve = counted.and_then(|counted| counted.reserve_ms);
    let lost = counted.map_or(0, |counted| counted.lost_in_hour);
    let tone = match source.signal {
        Signal::Ok | Signal::Late => {
            let is_near = reserve.is_some_and(|reserve| reserve < NEAR_RESERVE);
            Tone::near(is_near || lost > 0 || source.signal == Signal::Late)
        }
        Signal::Lost => Tone::Bad,
        Signal::Off | Signal::Unknown => Tone::Unknown,
    };
    let number = |number: Option<String>| match tone {
        Tone::Unknown => NONE.into(),
        _ => number.unwrap_or(NONE.into()),
    };
    // Above the word it stands beside, so the number alone is enough.
    let name = source.name.strip_prefix("Cam ").unwrap_or(&source.name);
    Camera {
        name: name.into(),
        reserve: number(reserve.map(|reserve| reserve.to_string())),
        lost: number(Some(lost.to_string())),
        tone,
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
        page.left(&pen, beside, name, LIGHT);
        page.right(&pen, beside, &value.text, value.tone.text());
    }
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

    use vs_api::{Alert, Computer, Disk, FalseColor, Quality, SourceId, Stream};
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
            quality: reserve.map(|_| quality(8)),
        };
        let reserves = [None, Some(19), Some(18), None, Some(5), None, None];
        let performance = Performance {
            slot_ms: 33.3,
            seconds: (0..60).map(second).collect(),
            missed: 0,
            missed_at: None,
            cameras: state.sources.iter().zip(reserves).map(camera).collect(),
            stream: Some(Stream {
                address: "stream:7100".into(),
                quality: Some(quality(8)),
            }),
            computer: Computer {
                clock_locked: Some(true),
                card_percent: Some(84),
                processor_percent: Some(24),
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
        performance.missed = 1;
        performance.missed_at = Some("2026-12-24T10:41:52+01:00".into());
        performance.cameras[2].reserve_ms = Some(4);
        performance.cameras[1].quality = None;
        performance.cameras[4].lost_in_hour = 12;
        performance.cameras[4].quality = Some(quality(6));
        performance.computer.card_percent = Some(88);
        state.sources[1].signal = Signal::Lost;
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
            said("Vynechané obrazy: 0", Tone::Good)
        );
        performance.missed_at = Some("2026-12-24T10:41:52+01:00".into());
        for (count, text) in [
            (1, "Vynechaný 1 obraz, naposledy 10:41:52"),
            (2, "Vynechané 2 obrazy, naposledy 10:41:52"),
            (4, "Vynechané 4 obrazy, naposledy 10:41:52"),
            (5, "Vynechaných 5 obrazov, naposledy 10:41:52"),
        ] {
            performance.missed = count;
            assert_eq!(missed(&performance), said(text, Tone::Good));
        }
        performance.seconds[0].missed = 1;
        assert_eq!(missed(&performance).tone, Tone::Bad);
        performance.missed_at = None;
        assert_eq!(missed(&performance).text, "Vynechaných 5 obrazov");
    }

    #[test]
    fn a_camera_has_the_colour_of_what_is_worst() {
        let (state, performance) = well();
        let one = |signal, reserve_ms, lost_in_hour| {
            let source = Source {
                signal,
                ..state.sources[1].clone()
            };
            let counted = CameraReserve {
                reserve_ms,
                lost_in_hour,
                ..performance.cameras[1].clone()
            };
            let camera = camera(&source, Some(&counted));
            assert_eq!(camera.name, "2");
            (camera.reserve, camera.lost, camera.tone)
        };
        let is = |reserve: &str, lost: &str, tone| (reserve.into(), lost.into(), tone);
        assert_eq!(one(Signal::Ok, Some(5), 0), is("5", "0", Tone::Good));
        assert_eq!(one(Signal::Ok, Some(4), 0), is("4", "0", Tone::Near));
        assert_eq!(one(Signal::Ok, Some(20), 1), is("20", "1", Tone::Near));
        assert_eq!(one(Signal::Ok, None, 0), is("–", "0", Tone::Good));
        assert_eq!(one(Signal::Late, Some(-3), 0), is("-3", "0", Tone::Near));
        assert_eq!(one(Signal::Late, Some(9), 0).2, Tone::Near);
        assert_eq!(one(Signal::Lost, None, 7), is("–", "7", Tone::Bad));
        assert_eq!(one(Signal::Off, Some(9), 7), is("–", "–", Tone::Unknown));
        let mut crane = state.sources[1].clone();
        crane.name = "Kran".into();
        let crane = camera(&crane, None);
        assert_eq!((crane.name.as_str(), crane.lost.as_str()), ("Kran", "0"));
        assert_eq!(Panel::of(&state, &performance).cameras.len(), 7);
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
        let low = after("Disk", |state, _| alert(state, AlertCode::DiskLow, None));
        assert_eq!(low, is("333 GB", Tone::Near));
        let apart = after("Hodiny", |_, told| told.computer.clock_locked = Some(false));
        assert_eq!(apart, is("mimo taktu", Tone::Near));
        let busy = after("Procesor", |_, told| {
            told.computer.processor_percent = Some(85)
        });
        assert_eq!(busy, is("85 %", Tone::Near));
        let failed = after("Karta", |state, _| {
            alert(state, AlertCode::CardFailed, None)
        });
        assert_eq!(failed, is("nejde", Tone::Bad));
        let (state, _) = well();
        let panel = Panel::of(&state, &Performance::default());
        assert_eq!((panel.time, panel.bars), (said("–", Tone::Unknown), vec![]));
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
