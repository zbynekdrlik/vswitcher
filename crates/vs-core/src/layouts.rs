use std::collections::BTreeMap;

use vs_api::{AREA_SPLIT, Area, FalseColor, Field, Layout, SourceId, ViewId};

use crate::CommandError;

/// What a field can show besides a source.
pub(crate) const SPECIAL: [&str; 4] = ["preview", "program", "grading", "cg"];
const MAX_SIDE: u32 = 7680;
/// In a whole layout. The layouts are a part of the state that goes to every client.
const MAX_FIELDS: usize = 256;

fn area(x: u32, y: u32, size: (u32, u32), split: (u32, u32), fields: &[&str]) -> Area {
    let mut fields: Vec<Field> = fields.iter().map(|s| Field::of(s)).collect();
    fields.resize((split.0 * split.1) as usize, Field::default());
    Area {
        x,
        y,
        width: size.0,
        height: size.1,
        cols: split.0,
        rows: split.1,
        fields,
    }
}

/// The layouts agreed with the owner on 22.12.2026 (`docs/mockups`).
pub(crate) fn defaults() -> BTreeMap<ViewId, Layout> {
    let big = (1280, 720);
    let half = (960, 540);
    let multiview = Layout {
        width: 2560,
        height: 1440,
        areas: vec![
            area(0, 0, big, (1, 1), &["preview"]),
            area(1280, 0, big, (1, 1), &["program"]),
            area(
                0,
                720,
                (2560, 720),
                (6, 3),
                &[
                    "cam1",
                    "cam2",
                    "cam3",
                    "cam4",
                    "camera-info",
                    "bible", //
                    "cam5",
                    "cam6",
                    "cam7",
                    "moderatori",
                    "ableset",
                    "cg", //
                    "grading",
                ],
            ),
        ],
    };
    let crew = Layout {
        width: 1920,
        height: 1080,
        areas: vec![
            area(0, 0, half, (1, 1), &["preview"]),
            area(960, 0, half, (1, 1), &["program"]),
            area(0, 540, half, (1, 1), &["camera-info"]),
            area(960, 540, half, (1, 1), &["ableset"]),
        ],
    };
    let mut with_false_color = area(1280, 0, big, (1, 1), &["grading"]);
    with_false_color.fields[0].false_color = FalseColor::RedVideo;
    let shading = Layout {
        width: 2560,
        height: 1440,
        areas: vec![
            area(0, 0, big, (1, 1), &["grading"]),
            with_false_color,
            area(0, 720, big, (2, 2), &["cam1", "cam2", "cam3", "program"]),
            area(
                1280,
                720,
                big,
                (3, 3),
                &[
                    "cam1", "cam2", "cam3", "cam4", "cam5", "cam6", "cam7", "program", "grading",
                ],
            ),
        ],
    };
    BTreeMap::from([
        (ViewId::Multiview, multiview),
        (ViewId::Crew, crew),
        (ViewId::Shading, shading),
    ])
}

pub(crate) enum LayoutError {
    Wrong(String),
    UnknownSource(SourceId),
}

impl From<LayoutError> for CommandError {
    fn from(e: LayoutError) -> Self {
        match e {
            LayoutError::Wrong(text) => Self::BadValue(text),
            LayoutError::UnknownSource(id) => Self::UnknownSource(id),
        }
    }
}

pub(crate) fn field(
    layout: &mut Layout,
    area: usize,
    field: usize,
) -> Result<&mut Field, CommandError> {
    let area = layout.areas.get_mut(area);
    let field = area.and_then(|area| area.fields.get_mut(field));
    field.ok_or(CommandError::NotFound("field in this view"))
}

fn check_split(area: usize, cols: u32, rows: u32) -> Result<(), LayoutError> {
    if [cols, rows].iter().all(|n| AREA_SPLIT.contains(n)) {
        return Ok(());
    }
    let most = AREA_SPLIT.end();
    let text = format!("area {area} is not split into 1 to {most}");
    Err(LayoutError::Wrong(text))
}

/// Divides an area again. A field stays in its column and its row as long as there is one.
pub(crate) fn divide(
    number: usize,
    area: &mut Area,
    cols: u32,
    rows: u32,
) -> Result<(), LayoutError> {
    check_split(number, cols, rows)?;
    let field = |(row, col): (u32, u32)| {
        let old = area.fields.get((row * area.cols + col) as usize);
        old.filter(|_| col < area.cols).cloned().unwrap_or_default()
    };
    let places = (0..rows).flat_map(|row| (0..cols).map(move |col| (row, col)));
    area.fields = places.map(field).collect();
    (area.cols, area.rows) = (cols, rows);
    Ok(())
}

pub(crate) fn check(layout: &Layout, known: impl Fn(&SourceId) -> bool) -> Result<(), LayoutError> {
    let wrong = |text: String| Err(LayoutError::Wrong(text));
    let side = 1..=MAX_SIDE;
    if !side.contains(&layout.width) || !side.contains(&layout.height) {
        return wrong(format!("a side of the picture is not 1 to {MAX_SIDE}"));
    }
    // NDI and every encoder take two pixels together.
    if !layout.width.is_multiple_of(2) || !layout.height.is_multiple_of(2) {
        return wrong("a side of the picture is odd".into());
    }
    let fields: usize = layout.areas.iter().map(|a| a.fields.len()).sum();
    if fields.max(layout.areas.len()) > MAX_FIELDS {
        return wrong(format!("{fields} fields are more than {MAX_FIELDS}"));
    }
    for (n, a) in layout.areas.iter().enumerate() {
        let inside = |start: u32, length: u32, whole: u32| {
            length > 0 && start.checked_add(length).is_some_and(|end| end <= whole)
        };
        if !inside(a.x, a.width, layout.width) || !inside(a.y, a.height, layout.height) {
            return wrong(format!("area {n} is empty or reaches out of the picture"));
        }
        check_split(n, a.cols, a.rows)?;
        if a.fields.len() != (a.cols * a.rows) as usize {
            return wrong(format!(
                "area {n} has {} fields, {} x {} needs {}",
                a.fields.len(),
                a.cols,
                a.rows,
                a.cols * a.rows
            ));
        }
        if a.fields
            .iter()
            .any(|f| f.false_color == FalseColor::Unknown)
        {
            return wrong(format!("area {n} has an unknown type of false colour"));
        }
        for source in a.fields.iter().filter_map(|f| f.source.as_ref()) {
            if !SPECIAL.contains(&source.as_str()) && !known(source) {
                return Err(LayoutError::UnknownSource(source.clone()));
            }
        }
    }
    Ok(())
}
