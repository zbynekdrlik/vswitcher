use vs_api::{Area, FalseColor, Layout, SourceId, State, ViewId};

/// A field with its place in the view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// As in the layout: a source, or one of `preview`, `program`, `grading`, `cg` and `status`.
    pub source: Option<SourceId>,
    pub false_color: FalseColor,
    /// Whether it is the only one of its area. Such a field is big.
    pub is_alone: bool,
}

impl Spot {
    /// Whether it says how vswitcher keeps up.
    pub fn shows_status(&self) -> bool {
        let shown = self.source.as_ref().map(SourceId::as_str);
        shown == Some(SourceId::STATUS)
    }
}

/// The fields of a layout, area by area and row by row. They leave no gap in their area: when it cannot be
/// divided into equal parts, some fields are a pixel bigger. Those with `status` beside each other are one.
pub fn spots(layout: &Layout) -> Vec<Spot> {
    layout.areas.iter().flat_map(of_area).collect()
}

/// The fields of a view as they are now: camera 4 can lie over Ableset in the picture for the cameramen.
pub fn spots_now(view: ViewId, state: &State) -> Vec<Spot> {
    let mut spots = state.views.get(&view).map(spots).unwrap_or_default();
    if view == ViewId::Crew && state.crew.cam4 {
        let sources = spots.iter_mut().filter_map(|spot| spot.source.as_mut());
        for source in sources.filter(|source| source.as_str() == "ableset") {
            *source = "cam4".into();
        }
    }
    spots
}

fn of_area(area: &Area) -> Vec<Spot> {
    let mut spots: Vec<Spot> = Vec::with_capacity(area.fields.len());
    for spot in fields(area) {
        match spots.last_mut() {
            Some(before) if before.shows_status() && spot.shows_status() && before.y == spot.y => {
                before.width += spot.width;
            }
            _ => spots.push(spot),
        }
    }
    spots
}

fn fields(area: &Area) -> impl Iterator<Item = Spot> {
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
            false_color: field.false_color.clone(),
            is_alone: area.fields.len() == 1,
        }
    })
}

/// Where a part of a length starts, and how long it is.
fn part(length: u32, number: u32, parts: u32) -> (u32, u32) {
    let start = length * number / parts;
    (start, length * (number + 1) / parts - start)
}
