use std::borrow::Cow;
use std::ops::RangeInclusive;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

use crate::{Lut, SourceId};

/// The pictures vswitcher puts together from fields.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum ViewId {
    /// The operator's screen.
    Multiview,
    /// The picture for the cameramen.
    Crew,
    /// The picture for the shading operator.
    Shading,
    /// One large picture for the shading operator, with nothing over it. It came in 1.13.0.
    #[serde(rename = "shading-big")]
    ShadingBig,
    /// Something a newer vswitcher knows and this version of the types does not.
    #[serde(other)]
    #[schemars(skip)]
    Unknown,
}

impl ViewId {
    /// Those that this version knows.
    pub const ALL: [Self; 4] = [Self::Multiview, Self::Crew, Self::Shading, Self::ShadingBig];

    /// Its name, as in the JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Multiview => "multiview",
            Self::Crew => "crew",
            Self::Shading => "shading",
            Self::ShadingBig => "shading-big",
            Self::Unknown => "unknown",
        }
    }

    /// The one with this name.
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|view| view.as_str() == name)
    }
}

/// How a view is put together.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub areas: Vec<Area>,
}

/// Into how many columns and into how many rows an area can be divided.
pub const AREA_SPLIT: RangeInclusive<u32> = 1..=8;

/// A rectangle of the picture, divided into `cols` x `rows` equal fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub cols: u32,
    pub rows: u32,
    /// Row by row from the top left, exactly `cols` x `rows` of them.
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    /// The id of a source, or one of `preview`, `program`, `grading` and `cg`. An empty field has
    /// none.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source: Option<SourceId>,
    #[serde(default)]
    pub false_color: FalseColor,
}

impl Area {
    /// Divides it into other columns and rows. A field stays in its column and its row as long as there is one.
    pub fn divide(&mut self, cols: u32, rows: u32) {
        let field = |(row, col): (u32, u32)| {
            let old = self.fields.get((row * self.cols + col) as usize);
            old.filter(|_| col < self.cols).cloned().unwrap_or_default()
        };
        let places = (0..rows).flat_map(|row| (0..cols).map(move |col| (row, col)));
        self.fields = places.map(field).collect();
        (self.cols, self.rows) = (cols, rows);
    }
}

impl Layout {
    /// A field of an area, both by their numbers.
    pub fn field_mut(&mut self, area: usize, field: usize) -> Option<&mut Field> {
        self.areas.get_mut(area)?.fields.get_mut(field)
    }
}

impl Field {
    pub fn of(source: &str) -> Self {
        Self {
            source: Some(source.into()),
            false_color: FalseColor::Off,
        }
    }
}

/// What a field makes of the colours of its picture. In the JSON it is one word, or `lut:<id>`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum FalseColor {
    #[default]
    Off,
    /// RED's Video mode, for the finished picture of a camera.
    RedVideo,
    /// The classic ARRI bands.
    Arri,
    /// A continuous scale from purple (black) to red (white).
    Spectrum,
    /// An own LUT, by its id. They came in 1.9.0.
    Lut(String),
    /// Something a newer vswitcher knows and this version of the types does not.
    Unknown,
}

impl FalseColor {
    /// Those that are always there, `off` first.
    pub const TYPES: [Self; 4] = [Self::Off, Self::RedVideo, Self::Arri, Self::Spectrum];
    /// What stands before the id of an own LUT.
    const LUT: &str = "lut:";

    /// Everything that a field can have, in the order for people.
    pub fn all(luts: &[Lut]) -> impl Iterator<Item = Self> {
        let luts = luts.iter().map(|lut| Self::Lut(lut.id.clone()));
        Self::TYPES.into_iter().chain(luts)
    }

    fn word(&self) -> Option<&'static str> {
        Some(match self {
            Self::Off => "off",
            Self::RedVideo => "red-video",
            Self::Arri => "arri",
            Self::Spectrum => "spectrum",
            Self::Lut(_) | Self::Unknown => return None,
        })
    }
}

impl From<String> for FalseColor {
    fn from(text: String) -> Self {
        if let Some(id) = text.strip_prefix(Self::LUT) {
            return Self::Lut(id.into());
        }
        let mut types = Self::TYPES.into_iter();
        let found = types.find(|one| one.word() == Some(&text));
        found.unwrap_or(Self::Unknown)
    }
}

impl From<FalseColor> for String {
    fn from(one: FalseColor) -> Self {
        match one {
            FalseColor::Lut(id) => format!("{}{id}", FalseColor::LUT),
            other => other.word().unwrap_or("unknown").into(),
        }
    }
}

impl JsonSchema for FalseColor {
    fn schema_name() -> Cow<'static, str> {
        "FalseColor".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "What a field makes of the colours of its picture: `red-video` is RED's Video mode, `arri` \
                has the classic ARRI bands, `spectrum` goes from purple (black) to red (white), and `lut:<id>` is an \
                own LUT.",
            "type": "string",
            "anyOf": [
                { "enum": Self::TYPES.map(String::from) },
                { "pattern": "^lut:[a-z0-9-]+$" },
            ],
        })
    }
}
