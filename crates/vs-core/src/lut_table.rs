use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// The tables of the own LUTs, by their ids.
pub type LutTables = BTreeMap<String, LutTable>;

/// The colours of an own LUT as the graphics card takes them: for [`SIDE`](Self::SIDE) points of red, green and blue
/// each, where red changes the fastest. A copy shares them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<u32>", into = "Vec<u32>")]
pub struct LutTable(Arc<[u32]>);

impl LutTable {
    /// How many points a side every table has, whatever the file had. The usual ones have 17, 33 or 65, and all of their
    /// points are among these.
    pub const SIDE: usize = 65;
    /// White, in quarters of a step of 8 bits. Red, green and blue have 10 bits each, red the lowest.
    const WHITE: u32 = 4 * 255;

    /// Of what `colour` makes of each colour. They go from 0 to 1.
    pub fn of(colour: impl Fn([f32; 3]) -> [f32; 3]) -> Self {
        let at = |n: usize| (n % Self::SIDE) as f32 / (Self::SIDE - 1) as f32;
        let whole = |one: f32| (one.clamp(0.0, 1.0) * Self::WHITE as f32).round() as u32;
        let colours = (0..Self::SIDE.pow(3)).map(|n| {
            let point = [n, n / Self::SIDE, n / Self::SIDE.pow(2)].map(at);
            let [red, green, blue] = colour(point).map(whole);
            red + (green << 10) + (blue << 20)
        });
        Self(colours.collect())
    }

    pub fn colours(&self) -> &Arc<[u32]> {
        &self.0
    }
}

impl TryFrom<Vec<u32>> for LutTable {
    type Error = &'static str;

    fn try_from(colours: Vec<u32>) -> Result<Self, Self::Error> {
        // More than white would run over into the next colour on the card.
        let is_colour = |one: &u32| {
            [one & 1023, one >> 10 & 1023, one >> 20]
                .iter()
                .all(|c| *c <= Self::WHITE)
        };
        if colours.len() != Self::SIDE.pow(3) || !colours.iter().all(is_colour) {
            return Err("it is not the table of a LUT");
        }
        Ok(Self(colours.into()))
    }
}

impl From<LutTable> for Vec<u32> {
    fn from(table: LutTable) -> Self {
        table.0.to_vec()
    }
}

/// Thousands of numbers help nobody in a log.
impl fmt::Debug for LutTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LutTable")
    }
}
