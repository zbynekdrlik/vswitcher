//! What more screens have.

use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::prelude::*;
use leptos::task::spawn_local;
use vs_api::SourceId;
use web_sys::HtmlSelectElement;

use crate::status::{Line, Mood};

/// How long the question before something is deleted stays.
const SURE: Duration = Duration::from_secs(5);

/// What people choose from: ids with their names.
pub type Options = Vec<(SourceId, String)>;

/// A choice of one of more. It always shows what is `chosen`, so a choice that was refused is not left there.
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
        view! { <option value="" prop:selected=move || chosen.get().is_none()>{name}</option> }
    });
    let one = move |(id, name): (SourceId, String)| {
        let value = id.to_string();
        let is_chosen = move || chosen.get().as_ref() == Some(&id);
        view! { <option value=value prop:selected=is_chosen>{name}</option> }
    };
    let changed = move |event| {
        let select: HtmlSelectElement = event_target(&event);
        let value = select.value();
        choose.run((!value.is_empty()).then(|| SourceId::new(value)));
        let chosen = chosen.get_untracked();
        select.set_value(chosen.as_ref().map_or("", SourceId::as_str));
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
    #[prop(into)] label: Signal<String>,
    #[prop(into)] is_on: Signal<bool>,
    #[prop(into)] turn: Callback<bool>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="turn"
            role="switch"
            aria-label=move || label.get()
            aria-checked=move || is_on.get().to_string()
            on:click=move |_| turn.run(!is_on.get_untracked())
        >
            {move || if is_on.get() { "zapnuté" } else { "vypnuté" }}
        </button>
    }
}

/// It asks once more before it deletes.
#[component]
pub fn Delete(
    label: &'static str,
    /// What is read out, when it is not clear from the label.
    #[prop(optional, into)]
    name: Option<Signal<String>>,
    #[prop(into)] is_possible: Signal<bool>,
    #[prop(into)] delete: Callback<()>,
) -> impl IntoView {
    let is_asked = RwSignal::new(false);
    let press = move |_| {
        if is_asked.get_untracked() {
            is_asked.set(false);
            delete.run(());
            return;
        }
        is_asked.set(true);
        spawn_local(async move {
            sleep(SURE).await;
            is_asked.try_set(false);
        });
    };
    let words = move || {
        if is_asked.get() {
            "Naozaj zmazať?"
        } else {
            label
        }
    };
    view! {
        <button
            class:sure=is_asked
            aria-label=move || name.map(|name| format!("{}: {}", name.get(), words()))
            disabled=move || !is_possible.get()
            on:click=press
        >
            {words}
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
