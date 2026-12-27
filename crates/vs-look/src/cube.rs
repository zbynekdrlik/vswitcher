//! A LUT from a `.cube` file, as DaVinci Resolve, Premiere and the makers of cameras give it: Adobe's Cube LUT
//! Specification 1.0. It has a colour for each colour (3D), or a curve for each of red, green and blue (1D).

use std::str::{FromStr, SplitWhitespace};

use thiserror::Error;

/// How many points a side of a cube can have.
const LONGEST_SIDE: usize = 65;
/// How many points a curve can have, as in the specification.
const LONGEST_CURVE: usize = 65536;

/// A LUT as its file says it. Colours go from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Cube {
    is_curve: bool,
    points: usize,
    /// The colours that the first and the last point are for.
    from: [f32; 3],
    to: [f32; 3],
    /// Red changes the fastest.
    colours: Vec<[f32; 3]>,
}

/// Why a file cannot be taken. Lines are counted from one.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CubeError {
    #[error("this is not a LUT: LUT_3D_SIZE or LUT_1D_SIZE is missing")]
    NotALut,
    #[error("line {0}: a second table begins, and only one can be read")]
    TwoTables(usize),
    #[error("line {line}: this table can have 2 to {most} points")]
    Size { line: usize, most: usize },
    #[error("line {0} is neither three numbers nor something that is known")]
    Line(usize),
    #[error("the file has {found} colours instead of {expected}")]
    Rows { expected: usize, found: usize },
    #[error("DOMAIN_MAX has to be more than DOMAIN_MIN")]
    Domain,
}

impl Cube {
    pub fn read(text: &str) -> Result<Self, CubeError> {
        let (is_curve, points) = size(text)?;
        let expected = if is_curve { points } else { points.pow(3) };
        let (mut from, mut to) = ([0.0; 3], [1.0; 3]);
        let mut colours = Vec::with_capacity(expected);
        let mut found = 0;
        for (number, mut words) in lines(text) {
            let whole = words.clone();
            let line = CubeError::Line(number);
            match words.next() {
                Some("LUT_1D_SIZE" | "LUT_3D_SIZE" | "TITLE") => {}
                Some("DOMAIN_MIN") => from = numbers(words).ok_or(line)?,
                Some("DOMAIN_MAX") => to = numbers(words).ok_or(line)?,
                // DaVinci Resolve's own way to say the domain.
                Some("LUT_1D_INPUT_RANGE" | "LUT_3D_INPUT_RANGE") => {
                    [from, to] = numbers(words).ok_or(line)?.map(|all: f32| [all; 3]);
                }
                _ => {
                    let colour = numbers(whole).ok_or(line)?;
                    found += 1;
                    if found <= expected {
                        colours.push(colour);
                    }
                }
            }
        }
        if found != expected {
            return Err(CubeError::Rows { expected, found });
        }
        if from.iter().zip(to).any(|(from, to)| *from >= to) {
            return Err(CubeError::Domain);
        }
        Ok(Self {
            is_curve,
            points,
            from,
            to,
            colours,
        })
    }

    /// How many points a side of it has, or the curve.
    pub fn points(&self) -> usize {
        self.points
    }

    /// What it makes of a colour.
    pub fn colour(&self, of: [f32; 3]) -> [f32; 3] {
        let at: [f32; 3] = std::array::from_fn(|n| {
            let part = (of[n] - self.from[n]) / (self.to[n] - self.from[n]);
            part.clamp(0.0, 1.0) * (self.points - 1) as f32
        });
        // The last point is the end of the last cell.
        let cell = at.map(|at| (at as usize).min(self.points - 2));
        let part: [f32; 3] = std::array::from_fn(|n| at[n] - cell[n] as f32);
        if self.is_curve {
            return std::array::from_fn(|n| {
                let [low, high] = [cell[n], cell[n] + 1].map(|at| self.colours[at][n]);
                low + part[n] * (high - low)
            });
        }
        // From the lowest corner of the cell to the highest, first along the axis on which the colour is the farthest: the
        // four corners on that way are those of the tetrahedron it lies in. Greys stay grey so.
        let step = [1, self.points, self.points.pow(2)];
        let mut axes = [0, 1, 2];
        axes.sort_by(|a, b| part[*b].total_cmp(&part[*a]));
        let mut corner = cell[0] * step[0] + cell[1] * step[1] + cell[2] * step[2];
        let mut colour = self.colours[corner];
        for axis in axes {
            let [low, high] = [corner, corner + step[axis]].map(|at| self.colours[at]);
            colour = std::array::from_fn(|n| colour[n] + part[axis] * (high[n] - low[n]));
            corner += step[axis];
        }
        colour
    }

    /// The same as a cube with so many points a side and for all colours from 0 to 1. Red changes the fastest.
    pub fn resized(&self, side: usize) -> Vec<[f32; 3]> {
        let at = |n| n as f32 / (side - 1) as f32;
        let colour = |n| self.colour([n % side, n / side % side, n / side.pow(2)].map(at));
        (0..side.pow(3)).map(colour).collect()
    }
}

/// Whether it is a curve, and how many points it has. It is looked for first, so that a file that is something else is
/// told as such and not by its first line.
fn size(text: &str) -> Result<(bool, usize), CubeError> {
    let mut size = None;
    for (line, mut words) in lines(text) {
        let (is_curve, most) = match words.next() {
            Some("LUT_1D_SIZE") => (true, LONGEST_CURVE),
            Some("LUT_3D_SIZE") => (false, LONGEST_SIDE),
            _ => continue,
        };
        if size.is_some() {
            return Err(CubeError::TwoTables(line));
        }
        let points = all(words).map(|[points]| points);
        let points = points.filter(|points| (2..=most).contains(points));
        size = Some((is_curve, points.ok_or(CubeError::Size { line, most })?));
    }
    size.ok_or(CubeError::NotALut)
}

/// The words of the lines that say something, with the number of the line. Some programs begin a file with the mark of
/// Unicode.
fn lines(text: &str) -> impl Iterator<Item = (usize, SplitWhitespace<'_>)> {
    let text = text.trim_start_matches('\u{feff}');
    let is_said = |line: &str| !line.is_empty() && !line.starts_with('#');
    (1..)
        .zip(text.lines().map(str::trim))
        .filter(move |(_, line)| is_said(line))
        .map(|(number, line)| (number, line.split_whitespace()))
}

/// These words as numbers, when there are just so many.
fn numbers<const N: usize>(words: SplitWhitespace<'_>) -> Option<[f32; N]> {
    all(words).filter(|all: &[f32; N]| all.iter().all(|one| one.is_finite()))
}

fn all<T: FromStr + Copy + Default, const N: usize>(
    mut words: SplitWhitespace<'_>,
) -> Option<[T; N]> {
    let mut all = [T::default(); N];
    for one in &mut all {
        *one = words.next()?.parse().ok()?;
    }
    words.next().is_none().then_some(all)
}
