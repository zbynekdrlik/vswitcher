//! The own LUTs, which people give as files.

use vs_api::*;
use vs_look::{Cube, CubeError};

/// The longest file, in bytes. vswitcher takes a little more. The biggest LUT has 8 million, unless its numbers are
/// longer than anybody needs.
const LONGEST_FILE: f64 = 12e6;

/// Before the file is read, because it can be anything.
pub fn check_length(bytes: f64) -> Result<(), String> {
    if bytes > LONGEST_FILE {
        return Err("Súbor má viac ako 12 MB, taký veľký sa prečítať nedá.".into());
    }
    Ok(())
}

/// What is sent for a file: the id of the new LUT and what is said of it. An error is for the operator.
pub fn new(state: &State, file: &str, text: String) -> Result<(String, LutBody), String> {
    Cube::read(&text).map_err(why)?;
    let lut = LutBody {
        name: name(state, file),
        text,
        new: true,
    };
    Ok((free_id(state), lut))
}

/// Why a file cannot be taken.
fn why(e: CubeError) -> String {
    match e {
        CubeError::NotALut => {
            "Toto nie je LUT: v súbore chýba LUT_3D_SIZE alebo LUT_1D_SIZE.".into()
        }
        CubeError::TwoTables(line) => {
            format!("Riadok {line}: začína sa druhá tabuľka, prečítať sa dá len jedna.")
        }
        CubeError::Size { line, most } => {
            format!("Riadok {line}: táto tabuľka môže mať 2 až {most} bodov.")
        }
        CubeError::Line(line) => {
            format!("Riadok {line}: namiesto troch čísel je tam niečo iné.")
        }
        CubeError::Rows { expected, found } => {
            format!(
                "Súbor nie je v poriadku: počet farieb má byť {expected}, je ich v ňom {found}."
            )
        }
        CubeError::Domain => "DOMAIN_MAX musí byť viac ako DOMAIN_MIN.".into(),
    }
}

/// The file's own without its ending, and with a number when another LUT has it.
fn name(state: &State, file: &str) -> String {
    /// So many letters stay free for a space and the number.
    const NUMBER: usize = 3;
    let file = match file.char_indices().rev().nth(4) {
        Some((at, _)) if file[at..].eq_ignore_ascii_case(".cube") => &file[..at],
        _ => file,
    };
    let is_seen = |letter: &char| !letter.is_control();
    let name: String = file.chars().filter(is_seen).collect();
    let name: String = name.trim().chars().take(LONGEST_NAME - NUMBER).collect();
    let name = if name.is_empty() {
        "LUT"
    } else {
        name.trim_end()
    };
    let others = (2..).map(|n: usize| format!("{name} {n}"));
    let is_free = |name: &String| state.luts.iter().all(|lut| lut.name != *name);
    let mut all = std::iter::once(name.to_owned()).chain(others);
    all.find(is_free).unwrap_or_default()
}

/// The first of `lut-1`, `lut-2` and so on that no LUT has.
fn free_id(state: &State) -> String {
    let is_free = |id: &String| state.luts.iter().all(|lut| lut.id != *id);
    let mut all = (1..).map(|n: usize| format!("lut-{n}"));
    all.find(is_free).unwrap_or_default()
}

pub fn is_full(state: &State) -> bool {
    state.luts.len() >= MAX_LUTS
}

/// The small line under the name of a LUT.
pub fn about(lut: &Lut) -> String {
    let words = if lut.points < 5 { "body" } else { "bodov" };
    format!("{} {words}", lut.points)
}
