use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::is_false;

/// How many own LUTs there can be. The graphics card has room for so many.
pub const MAX_LUTS: usize = 16;

/// A LUT that somebody has given to vswitcher. A field of a view has it with the false colour `lut:<id>`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Lut {
    pub id: String,
    /// The name shown to people.
    pub name: String,
    /// How many points a side of the cube in the file had, or its curve.
    pub points: u32,
}

/// The body of `PUT /luts/{id}`, where the id is in the address.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LutBody {
    pub name: String,
    /// What is in the `.cube` file.
    pub text: String,
    /// Only when there is no such LUT yet, so that two who add one at once do not overwrite each other.
    #[serde(skip_serializing_if = "is_false", default)]
    pub new: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeleteLutArgs {
    pub lut: String,
}
