use std::collections::BTreeMap;

use vs_api::{AREA_SPLIT, Area, FalseColor, Field, Layout, Lut, SourceId, ViewId};

use crate::CommandError;

/// The pictures that vswitcher makes itself. A field can show each of them, and [`SourceId::STATUS`].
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
                    "presenter", //
                    "sp-program",
                    SourceId::STATUS,
                    SourceId::STATUS,
                    SourceId::STATUS,
                    SourceId::STATUS,
                    SourceId::STATUS,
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
    let full_hd = (1920, 1080);
    let shading_big = Layout {
        width: full_hd.0,
        height: full_hd.1,
        areas: vec![area(0, 0, full_hd, (1, 1), &["grading"])],
    };
    BTreeMap::from([
        (ViewId::Multiview, multiview),
        (ViewId::Crew, crew),
        (ViewId::Shading, shading),
        (ViewId::ShadingBig, shading_big),
    ])
}

/// The size of a camera in the picture with all of them, wide enough to find a face in it, and how many are beside
/// each other.
const SMALL: (u32, u32) = (960, 540);
const IN_A_ROW: u32 = 4;

/// All cameras small in one picture, in their order. `None` when there are none.
pub(crate) fn previews(cameras: &[&str]) -> Option<Layout> {
    let rows = u32::try_from(cameras.len()).ok()?.div_ceil(IN_A_ROW);
    let (width, height) = (IN_A_ROW * SMALL.0, rows * SMALL.1);
    (rows > 0).then(|| Layout {
        width,
        height,
        areas: vec![area(0, 0, (width, height), (IN_A_ROW, rows), cameras)],
    })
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
    let field = layout.field_mut(area, field);
    field.ok_or(CommandError::NotFound("field in this view"))
}

pub(crate) fn check_split(area: usize, cols: u32, rows: u32) -> Result<(), LayoutError> {
    if [cols, rows].iter().all(|n| AREA_SPLIT.contains(n)) {
        return Ok(());
    }
    let most = AREA_SPLIT.end();
    let text = format!("area {area} is not split into 1 to {most}");
    Err(LayoutError::Wrong(text))
}

/// Whether it is a LUT that is not there.
pub(crate) fn is_lost(of: &FalseColor, luts: &[Lut]) -> bool {
    matches!(of, FalseColor::Lut(id) if !luts.iter().any(|lut| lut.id == *id))
}

pub(crate) fn check_false_color(of: &FalseColor, luts: &[Lut]) -> Result<(), LayoutError> {
    match of {
        FalseColor::Unknown => Err(LayoutError::Wrong("an unknown type of false colour".into())),
        FalseColor::Lut(id) if is_lost(of, luts) => {
            Err(LayoutError::Wrong(format!("there is no LUT '{id}'")))
        }
        _ => Ok(()),
    }
}

/// `known` says whether there is such a source.
pub(crate) fn check_field(
    field: &Field,
    luts: &[Lut],
    known: impl Fn(&SourceId) -> bool,
) -> Result<(), LayoutError> {
    check_false_color(&field.false_color, luts)?;
    let is_own = |source: &str| SPECIAL.contains(&source) || source == SourceId::STATUS;
    let is_strange = |source: &&SourceId| !is_own(source.as_str()) && !known(source);
    match field.source.as_ref().filter(is_strange) {
        Some(source) => Err(LayoutError::UnknownSource(source.clone())),
        None => Ok(()),
    }
}

/// The same `known` as in [`check_field`].
pub(crate) fn check(
    layout: &Layout,
    luts: &[Lut],
    known: impl Fn(&SourceId) -> bool,
) -> Result<(), LayoutError> {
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
        for field in &a.fields {
            check_field(field, luts, &known).map_err(|e| match e {
                LayoutError::Wrong(text) => LayoutError::Wrong(format!("area {n}: {text}")),
                other => other,
            })?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_small_cameras_have_as_many_rows_as_they_need() {
        assert_eq!(previews(&[]), None);
        let size = |cameras: usize| {
            let layout = previews(&vec!["cam"; cameras]).unwrap();
            let area = &layout.areas[0];
            assert_eq!((area.width, area.height), (layout.width, layout.height));
            assert_eq!(area.fields.len(), (area.cols * area.rows) as usize);
            (layout.width, layout.height, area.cols, area.rows)
        };
        assert_eq!(size(1), (3840, 540, 4, 1));
        assert_eq!(size(4), (3840, 540, 4, 1));
        assert_eq!(size(5), (3840, 1080, 4, 2));
    }
}
