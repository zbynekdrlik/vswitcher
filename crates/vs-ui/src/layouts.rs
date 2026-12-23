//! The layouts of the views: what each field shows.

use vs_api::*;

/// The most columns and rows of an area.
pub const MOST: u32 = 8;

/// Divides an area again. A field stays in its column and its row as long as there is one.
pub fn divide(area: &Area, cols: u32, rows: u32) -> Area {
    let field = |row: u32, col: u32| {
        let old = area.fields.get((row * area.cols + col) as usize);
        old.filter(|_| col < area.cols).cloned().unwrap_or_default()
    };
    let places = (0..rows).flat_map(|row| (0..cols).map(move |col| (row, col)));
    Area {
        cols,
        rows,
        fields: places.map(|(row, col)| field(row, col)).collect(),
        ..area.clone()
    }
}

/// The same layout with another field.
pub fn with_field(layout: &Layout, area: usize, field: usize, new: Field) -> Layout {
    let mut layout = layout.clone();
    let place = layout
        .areas
        .get_mut(area)
        .and_then(|a| a.fields.get_mut(field));
    if let Some(place) = place {
        *place = new;
    }
    layout
}

/// The same layout with another area.
pub fn with_area(layout: &Layout, number: usize, new: Area) -> Layout {
    let mut layout = layout.clone();
    if let Some(area) = layout.areas.get_mut(number) {
        *area = new;
    }
    layout
}

/// The number of a field after its area is divided another way. `None` when it is cut off.
pub fn after_divide(area: &Area, field: usize, cols: u32, rows: u32) -> Option<usize> {
    let before = area.cols.max(1) as usize;
    let (col, row) = (field % before, field / before);
    let is_there = col < cols as usize && row < rows as usize;
    is_there.then_some(row * cols as usize + col)
}

/// Where an area is, in percent of the picture: from the left and the top, and how wide and high it is.
pub fn place(layout: &Layout, area: &Area) -> [f64; 4] {
    let part = |length: u32, whole: u32| f64::from(length) * 100.0 / f64::from(whole.max(1));
    [
        part(area.x, layout.width),
        part(area.y, layout.height),
        part(area.width, layout.width),
        part(area.height, layout.height),
    ]
}

/// What a field can show, with its name: what vswitcher makes, and then the sources.
pub fn pictures(state: &State) -> Vec<(SourceId, String)> {
    let own = ["preview", "program", "grading", "cg"].map(SourceId::from);
    let sources = state.sources.iter().map(|s| s.id.clone());
    let all = own.into_iter().chain(sources);
    all.map(|id| (id.clone(), vs_words::picture(state, &id)))
        .collect()
}

/// What an output over NDI can show, with its name.
pub fn outputs(state: &State) -> Vec<(SourceId, String)> {
    let views = ViewId::ALL.map(|view| SourceId::from(view.as_str()));
    let mut all = pictures(state);
    all.extend(views.map(|id| (id.clone(), vs_words::picture(state, &id))));
    all
}
