//! The way from the server to the owner of vswitcher.
//!
//! In one process a [`Link`] is a channel. Between two, one side listens at a unix socket ([`bind`], [`serve`])
//! and the other has a link that leads there (`Link::to`). All of that is `wstack-state`; what is asked for beside the
//! state and the commands is vswitcher's own ([`Ask`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vs_api::*;
use vs_core::LutTable;

pub use wstack_state::{Reply, bind, serve_socket as serve};

/// The server's end of the way.
pub type Link = wstack_state::Link<Vswitcher<Ask>>;
/// What comes at the end of the owner.
pub type Request = wstack_state::Request<Vswitcher<Ask>>;
/// The state and every change after it.
pub type Watch = wstack_state::Watch<Vswitcher<Ask>>;

/// Where `vswitcher-live` gives the server the live picture of a camera: beside the socket of the multiview.
pub fn camera_socket(multiview: &Path, camera: &SourceId) -> PathBuf {
    multiview.with_file_name(format!("camera-{camera}.sock"))
}

/// What the server asks for beside the state and the commands. [`Questions`] has what comes back.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Ask {
    SetView {
        view: ViewId,
        layout: Layout,
    },
    /// Adds an own LUT or changes it. `table` was made of its file before, so that nobody who makes pictures has to
    /// read it.
    SetLut {
        lut: Lut,
        table: LutTable,
        /// Only when there is none with this id yet.
        new: bool,
    },
    Settings,
    /// All of the commands, or none, while everything is as it was read.
    Replace {
        read: Box<Kept>,
        commands: Vec<Command>,
    },
    Cameras,
    Performance,
    Sound,
}

/// What another service keeps of vswitcher and can put back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub settings: Settings,
    /// What is in every scene, as the state has it.
    pub scenes: BTreeMap<SourceId, Vec<SceneItem>>,
}

/// Each [`Ask`] with the type of its answer.
pub trait Questions {
    fn set_settings(&self, settings: Settings) -> impl Future<Output = Outcome> + Send;

    fn set_view(&self, view: ViewId, layout: Layout) -> impl Future<Output = Outcome> + Send;

    fn set_lut(&self, lut: Lut, table: LutTable, new: bool)
    -> impl Future<Output = Outcome> + Send;

    fn settings(&self) -> impl Future<Output = Result<Settings, Failed>> + Send;

    /// Does all of the commands in one step, or none. `None` when somebody has changed what was read meanwhile.
    fn replace(
        &self,
        read: Kept,
        commands: Vec<Command>,
    ) -> impl Future<Output = Option<Outcome>> + Send;

    /// How the pictures of the cameras come.
    fn cameras(&self) -> impl Future<Output = Result<Vec<Reception>, Failed>> + Send;

    /// Whether vswitcher keeps up.
    fn performance(&self) -> impl Future<Output = Result<Performance, Failed>> + Send;

    /// The sound of the program and what came of it.
    fn sound(&self) -> impl Future<Output = Result<CountedSound, Failed>> + Send;
}

impl Questions for Link {
    async fn set_settings(&self, settings: Settings) -> Outcome {
        self.command(Command::Settings(Box::new(settings))).await
    }

    async fn set_view(&self, view: ViewId, layout: Layout) -> Outcome {
        let asked = self.ask(Ask::SetView { view, layout }).await;
        asked.unwrap_or_else(Outcome::Failed)
    }

    async fn set_lut(&self, lut: Lut, table: LutTable, new: bool) -> Outcome {
        let asked = self.ask(Ask::SetLut { lut, table, new }).await;
        asked.unwrap_or_else(Outcome::Failed)
    }

    async fn settings(&self) -> Result<Settings, Failed> {
        self.ask(Ask::Settings).await
    }

    async fn replace(&self, read: Kept, commands: Vec<Command>) -> Option<Outcome> {
        let read = Box::new(read);
        let asked = self.ask(Ask::Replace { read, commands }).await;
        asked.unwrap_or_else(|failed| Some(Outcome::Failed(failed)))
    }

    async fn cameras(&self) -> Result<Vec<Reception>, Failed> {
        self.ask(Ask::Cameras).await
    }

    async fn performance(&self) -> Result<Performance, Failed> {
        self.ask(Ask::Performance).await
    }

    async fn sound(&self) -> Result<CountedSound, Failed> {
        self.ask(Ask::Sound).await
    }
}
