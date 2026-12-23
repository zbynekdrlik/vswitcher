//! Which machine of the rig this is. dcontroller puts the services of one machine together by it.

use std::net::Ipv4Addr;
use std::path::Path;

use anyhow::Context;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Machine {
    /// Its name on the rig, for example `strih-snv`.
    pub name: String,
    /// Its addresses in the networks of the rig.
    pub addresses: Vec<Ipv4Addr>,
}

impl Machine {
    /// From the file that mediabox writes on the boxes it sets up, `/etc/mediabox/machine.json`.
    pub fn read(file: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read(file).with_context(|| file.display().to_string())?;
        serde_json::from_slice(&text).with_context(|| file.display().to_string())
    }
}
