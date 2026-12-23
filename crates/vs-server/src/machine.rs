//! Which machine of the rig this is. dcontroller puts the services of one machine together by it.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use anyhow::{Context, ensure};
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
        let read = || {
            let mut machine: Self = serde_json::from_slice(&std::fs::read(file)?)?;
            ensure!(!machine.name.trim().is_empty(), "the machine has no name");
            // Nobody finds the machine by the others.
            machine
                .addresses
                .retain(|it| !(it.is_loopback() || it.is_link_local() || it.is_unspecified()));
            Ok(machine)
        };
        read().with_context(|| file.display().to_string())
    }
}

/// How the server knows on which machine it runs.
#[derive(Clone, Debug)]
pub enum Identity {
    Known(Machine),
    /// It is written in this file, and read for each status: a machine can get its addresses later.
    In(PathBuf),
}

impl Identity {
    pub(crate) fn machine(&self) -> anyhow::Result<Machine> {
        match self {
            Self::Known(machine) => Ok(machine.clone()),
            Self::In(file) => Machine::read(file),
        }
    }
}
