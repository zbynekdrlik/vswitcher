//! The pictures that go out over NDI.

use std::collections::BTreeMap;

use vs_api::{Alert, AlertCode, NdiOutput, NdiSetting, NdiTold, Signal, SourceId};

use crate::{CommandError, layouts};

const MAX_TEXT: usize = 64;
/// They are a part of the state that goes to every client.
const MAX_OUTPUTS: usize = 32;
/// What can go out besides a source and what a field of a view can show.
const VIEWS: [&str; 3] = ["multiview", "crew", "shading"];

pub(crate) type Told = BTreeMap<String, NdiTold>;

/// The outputs by their ids.
#[derive(Default)]
pub(crate) struct Outputs(BTreeMap<String, NdiSetting>);

impl Outputs {
    /// Whether these can be set together.
    pub fn check(
        all: &[NdiSetting],
        known: impl Fn(&SourceId) -> bool,
    ) -> Result<(), CommandError> {
        let wrong = |text: String| Err(CommandError::BadValue(text));
        if all.len() > MAX_OUTPUTS {
            return wrong(format!("more than {MAX_OUTPUTS} outputs over NDI"));
        }
        for (n, NdiSetting { id, name, show, .. }) in all.iter().enumerate() {
            let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
            if !(1..=MAX_TEXT).contains(&id.len()) || !id.chars().all(is_plain) {
                return wrong(format!("'{id}' is no id for an output over NDI"));
            }
            let length = 1..=MAX_TEXT;
            if !length.contains(&name.chars().count()) || name.chars().any(char::is_control) {
                return wrong(format!("'{id}' has no name of 1 to {MAX_TEXT} letters"));
            }
            if all[..n]
                .iter()
                .any(|other| other.id == *id || other.name == *name)
            {
                return wrong(format!("two outputs over NDI are '{id}' or '{name}'"));
            }
            let is_view = VIEWS.contains(&show.as_str());
            if !is_view && !layouts::SPECIAL.contains(&show.as_str()) && !known(show) {
                return Err(CommandError::UnknownSource(show.clone()));
            }
        }
        Ok(())
    }

    /// Takes over what was checked.
    pub fn set(&mut self, all: Vec<NdiSetting>) {
        self.0 = all.into_iter().map(|one| (one.id.clone(), one)).collect();
    }

    pub fn get(&mut self, id: &str) -> Option<&mut NdiSetting> {
        self.0.get_mut(id)
    }

    pub fn settings(&self) -> Vec<NdiSetting> {
        self.0.values().cloned().collect()
    }

    /// `told` is what is known of them.
    pub fn state(&self, told: Option<&Told>) -> BTreeMap<String, NdiOutput> {
        let one = |(id, setting): (&String, &NdiSetting)| {
            let told = told.and_then(|told| told.get(id)).filter(|_| setting.on);
            let output = NdiOutput {
                name: setting.name.clone(),
                show: setting.show.clone(),
                on: setting.on,
                signal: told.map_or(Signal::Off, |told| told.signal),
                receivers: told.map_or(0, |told| told.receivers),
            };
            (id.clone(), output)
        };
        self.0.iter().map(one).collect()
    }

    /// `is_silent` when nothing was heard of them for too long.
    pub fn alerts(&self, told: Option<&Told>, is_silent: bool) -> Vec<Alert> {
        let alert = |text| Alert {
            code: AlertCode::NdiLost,
            source: None,
            text,
        };
        if is_silent {
            let is_on = self.0.values().any(|setting| setting.on);
            let text = || alert("NDI výstupy nejdú, ich program nebeží".into());
            return is_on.then(text).into_iter().collect();
        }
        let state = self.state(told).into_values();
        let lost = state.filter(|output| output.signal == Signal::Lost);
        lost.map(|output| alert(format!("NDI výstup {} nejde", output.name)))
            .collect()
    }
}
