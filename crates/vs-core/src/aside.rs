//! What a smaller grid has no place for. It is there again when the area gets its larger grid back.

use std::mem::take;

use serde::{Deserialize, Serialize};
use vs_api::{AREA_SPLIT, Area, Field, ViewId};

/// A field that no grid shows now, and where it was.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutAside {
    pub view: ViewId,
    /// The number of the area in the view.
    pub area: usize,
    pub row: u32,
    pub col: u32,
    pub field: Field,
}

impl PutAside {
    fn is_in(&self, cols: u32, rows: u32) -> bool {
        self.col < cols && self.row < rows
    }

    /// Whether a larger grid of this area could have it.
    pub(crate) fn fits(&self, area: &Area) -> bool {
        self.is_in(*AREA_SPLIT.end(), *AREA_SPLIT.end()) && !self.is_in(area.cols, area.rows)
    }
}

/// Divides an area and leaves in `aside` what has no place in it any more. What was left there before and has a place
/// now comes back.
pub(crate) fn divide(
    aside: &mut Vec<PutAside>,
    (view, number): (ViewId, usize),
    area: &mut Area,
    (cols, rows): (u32, u32),
) {
    let places = (0..area.rows).flat_map(|row| (0..area.cols).map(move |col| (row, col)));
    let before: Vec<_> = places
        .zip(&area.fields)
        .filter(|(_, field)| **field != Field::default())
        .map(|((row, col), field)| PutAside {
            view,
            area: number,
            row,
            col,
            field: field.clone(),
        })
        .collect();
    area.divide(cols, rows);
    let is_here = |one: &PutAside| (one.view, one.area) == (view, number) && one.is_in(cols, rows);
    let (back, mut rest): (Vec<_>, Vec<_>) = take(aside).into_iter().partition(is_here);
    for one in back {
        area.fields[(one.row * cols + one.col) as usize] = one.field;
    }
    rest.extend(before.into_iter().filter(|one| !one.is_in(cols, rows)));
    *aside = rest;
}
