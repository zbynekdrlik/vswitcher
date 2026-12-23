//! What more screens have.

use leptos::prelude::*;
use vs_api::SourceId;

use crate::status::{Line, Mood};

/// What people choose from: ids with their names.
pub type Options = Vec<(SourceId, String)>;

/// A choice of one of more.
#[component]
pub fn Select(
    #[prop(into)] label: String,
    #[prop(into)] options: Signal<Options>,
    #[prop(into)] chosen: Signal<Option<SourceId>>,
    /// The first of the options, which stands for nothing.
    #[prop(optional)]
    nothing: Option<&'static str>,
    #[prop(into)] choose: Callback<Option<SourceId>>,
) -> impl IntoView {
    let empty = nothing.map(|name| {
        view! { <option value="" selected=move || chosen.get().is_none()>{name}</option> }
    });
    let one = move |(id, name): (SourceId, String)| {
        let value = id.to_string();
        let is_chosen = move || chosen.get().as_ref() == Some(&id);
        view! { <option value=value selected=is_chosen>{name}</option> }
    };
    let changed = move |event| {
        let value = event_target_value(&event);
        choose.run((!value.is_empty()).then(|| SourceId::new(value)));
    };
    view! {
        <select aria-label=label on:change=changed>
            {empty}
            {move || options.get().into_iter().map(one).collect_view()}
        </select>
    }
}

/// On or off.
#[component]
pub fn Turn(
    #[prop(into)] label: String,
    #[prop(into)] is_on: Signal<bool>,
    #[prop(into)] turn: Callback<bool>,
) -> impl IntoView {
    view! {
        <button
            class="turn"
            role="switch"
            aria-label=label
            aria-checked=move || is_on.get().to_string()
            on:click=move |_| turn.run(!is_on.get_untracked())
        >
            {move || if is_on.get() { "zapnuté" } else { "vypnuté" }}
        </button>
    }
}

/// The name of a line and how it goes with it.
#[component]
pub fn Says(#[prop(into)] line: Signal<Option<Line>>) -> impl IntoView {
    let mood = move || line.with(|line| line.as_ref().map_or(Mood::Plain, |l| l.mood).class());
    view! {
        <span class="label">{move || line.get().map(|line| line.label)}</span>
        <span class=mood>{move || line.get().map(|line| line.value)}</span>
    }
}
