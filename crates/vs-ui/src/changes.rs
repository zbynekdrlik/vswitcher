//! What was changed on the page and vswitcher does not have yet.

use std::collections::BTreeMap;

use leptos::prelude::*;
use leptos::task::spawn_local;
use vs_api::{Command, Layout, Outcome, SourceId, ViewId};

use crate::layouts;
use crate::remote::Remote;
use crate::scenes::{self, Scenes};
use crate::settings::of_buttons;

#[derive(Clone, Copy)]
pub struct Changes {
    remote: Remote,
    pub buttons: Made<Vec<SourceId>>,
    pub views: Made<BTreeMap<ViewId, Layout>>,
    pub scenes: Made<Scenes>,
}

impl Changes {
    pub fn new(remote: Remote) -> Self {
        Self {
            remote,
            buttons: Made::nothing(),
            views: Made::nothing(),
            scenes: Made::nothing(),
        }
    }

    /// Asks for a change of a layout.
    pub fn layout(self, command: Command) {
        let views = self.views.now.get_untracked().or_else(|| {
            let state = self.remote.state.get_untracked();
            state.map(|state| state.views.clone())
        });
        let Some(mut views) = views else { return };
        layouts::change(&mut views, &command);
        self.views.keep(views, self.remote.ask(command));
    }

    /// Asks for a change of a scene.
    pub fn scene(self, command: Command) {
        let all = self.scenes.now.get_untracked().or_else(|| {
            let state = self.remote.state.get_untracked();
            state.map(|state| state.scenes.clone())
        });
        let Some(mut all) = all else { return };
        scenes::change(&mut all, &command);
        self.scenes.keep(all, self.remote.ask(command));
    }

    /// Asks for these sources with a button, in this order.
    pub fn buttons(self, new: Vec<SourceId>) {
        let settings = self
            .remote
            .state
            .with_untracked(|state| state.as_deref().map(|state| of_buttons(state, new.clone())));
        let Some(settings) = settings else { return };
        let answer = self.remote.ask(Command::Settings(Box::new(settings)));
        self.buttons.keep(new, answer);
    }
}

/// The operator sees it at once, and the next change is made to it, so quick presses on a slow line are all kept.
pub struct Made<T: Send + Sync + 'static> {
    pub now: RwSignal<Option<T>>,
    /// How many times it was made.
    times: StoredValue<u32>,
}

impl<T: Send + Sync> Copy for Made<T> {}

impl<T: Send + Sync> Clone for Made<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync> Made<T> {
    fn nothing() -> Self {
        Self {
            now: RwSignal::new(None),
            times: StoredValue::new(0),
        }
    }

    /// Until vswitcher has answered. Then the state shows what came of it.
    fn keep(self, new: T, answer: impl Future<Output = Outcome> + 'static) {
        self.now.set(Some(new));
        self.times.update_value(|n| *n += 1);
        let number = self.times.get_value();
        spawn_local(async move {
            answer.await;
            // A newer one was made from this one, and has an answer of its own.
            if self.times.get_value() == number {
                self.now.set(None);
            }
        });
    }
}
