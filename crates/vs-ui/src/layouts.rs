//! The layouts of the views: what each field shows.

use std::collections::BTreeMap;

use vs_api::*;

/// The field that is picked. It stays the same one when its area is divided again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picked {
    pub area: usize,
    pub col: u32,
    pub row: u32,
}

impl Picked {
    pub fn new(area: usize, field: usize, cols: u32) -> Self {
        let cols = cols.max(1) as usize;
        Self {
            area,
            col: (field % cols) as u32,
            row: (field / cols) as u32,
        }
    }

    /// Its area with the number of the field in it. `None` when there is no such field now.
    pub fn find(self, layout: &Layout) -> Option<(&Area, usize)> {
        let area = layout.areas.get(self.area)?;
        let is_there = self.col < area.cols && self.row < area.rows;
        is_there.then_some((area, (self.row * area.cols + self.col) as usize))
    }
}

/// Does to the layouts what vswitcher is asked for. The next press is made to that, because that is what the operator
/// sees.
pub fn change(views: &mut BTreeMap<ViewId, Layout>, command: &Command) {
    let mut change = |view: ViewId, act: &dyn Fn(&mut Layout) -> Option<()>| {
        views.get_mut(&view).and_then(act);
    };
    match command {
        Command::Divide(it) => change(it.view, &|layout| {
            layout.areas.get_mut(it.area)?.divide(it.cols, it.rows);
            Some(())
        }),
        Command::Field(it) => change(it.view, &|layout| {
            layout.field_mut(it.area, it.field)?.source = it.source.clone();
            Some(())
        }),
        Command::FalseColor(it) => change(it.view, &|layout| {
            if let FalseColorWish::Set(one) = it.false_color {
                layout.field_mut(it.area, it.field)?.false_color = one;
            }
            Some(())
        }),
        _ => {}
    }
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
