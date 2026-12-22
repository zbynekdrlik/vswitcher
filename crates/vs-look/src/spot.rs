use vs_api::{Area, FalseColor, Layout, SourceId};

/// A field with its place in the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// As in the layout: a source, or one of `preview`, `program`, `grading` and `cg`.
    pub source: Option<SourceId>,
    pub false_color: FalseColor,
}

/// The fields of a layout, area by area and row by row. They leave no gap in their area: when it cannot be
/// divided into equal parts, some fields are a pixel bigger.
pub fn spots(layout: &Layout) -> Vec<Spot> {
    layout.areas.iter().flat_map(of_area).collect()
}

fn of_area(area: &Area) -> impl Iterator<Item = Spot> {
    let places = (0..area.rows).flat_map(|row| (0..area.cols).map(move |column| (column, row)));
    places.zip(&area.fields).map(|((column, row), field)| {
        let (x, width) = part(area.width, column, area.cols);
        let (y, height) = part(area.height, row, area.rows);
        Spot {
            x: area.x + x,
            y: area.y + y,
            width,
            height,
            source: field.source.clone(),
            false_color: field.false_color,
        }
    })
}

/// Where a part of a length starts, and how long it is.
fn part(length: u32, number: u32, parts: u32) -> (u32, u32) {
    let start = length * number / parts;
    (start, length * (number + 1) / parts - start)
}
