use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use vs_api::{Command, DeleteLutArgs, ErrorCode, Lut};
use web_sys::{File, HtmlInputElement};
use wstack_state::page::put;

use super::parts::Delete;
use crate::luts;
use crate::remote::Remote;

/// A LUT can have eight megabytes, and a phone sends them slowly.
const UPLOAD: Duration = Duration::from_secs(40);

/// The own LUTs: adding one from a file, and deleting. Every change is in use at once.
#[component]
pub fn Luts() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let all = remote.show(|state| state.luts.clone());
    let is_full = remote.show(luts::is_full);
    let is_full = move || is_full.get() == Some(true);
    let is_busy = RwSignal::new(false);
    let why = RwSignal::new(None::<String>);
    let chosen = move |event| {
        let input: HtmlInputElement = event_target(&event);
        let Some(file) = input.files().and_then(|files| files.get(0)) else {
            return;
        };
        is_busy.set(true);
        why.set(None);
        spawn_local(async move {
            let given = give(remote, file).await;
            // So that the same file can be chosen again when somebody has repaired it.
            input.set_value("");
            // The screen may be gone by now.
            why.try_set(given.err());
            is_busy.try_set(false);
        });
    };
    let words = move || match is_busy.get() {
        true => "Nahrávam…",
        false => "Pridať LUT zo súboru",
    };
    view! {
        <details class="luts">
            <summary>"Vlastné LUT"</summary>
            <p class="hint">
                "LUT zo súboru .cube sa v rozložení obrazov dá zvoliť pre každé pole, tam, kde je false color. "
                "Program a nahrávky ostávajú, ako sú. Pole so zmazanou LUT ukáže obraz bez nej."
            </p>
            <ul class="scene">
                <For
                    each=move || all.get().unwrap_or_default()
                    key=|lut| (lut.id.clone(), lut.name.clone(), lut.points)
                    children=|lut| view! { <One lut/> }
                />
            </ul>
            // Without `accept`: a phone does not know this ending and would let nobody choose such a file.
            <label class="file">
                <input type="file" disabled=move || is_busy.get() || is_full() on:change=chosen/>
                {words}
            </label>
            <Show when=is_full>
                <p class="hint">"Viac sa ich nezmestí, najprv nejakú zmaž."</p>
            </Show>
            <p class="bad" role="alert">{why}</p>
        </details>
    }
}

#[component]
fn One(lut: Lut) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let about = luts::about(&lut);
    let Lut { id, name, .. } = lut;
    let delete = move |()| {
        remote.send(Command::DeleteLut(DeleteLutArgs { lut: id.clone() }));
    };
    let read_out = Signal::stored(name.clone());
    view! {
        <li class="line of-source">
            <span class="name"><b>{name}</b> <small>{about}</small></span>
            <Delete label="Zmazať" name=read_out is_possible=true delete/>
        </li>
    }
}

/// An error is for the operator. What vswitcher does not want is told as with a command, and so is that it is away.
async fn give(remote: Remote, file: File) -> Result<(), String> {
    luts::check_length(file.size())?;
    let text = file.text().await.ok().and_then(|text| text.as_string());
    let text = text.ok_or("Súbor sa nepodarilo prečítať.")?;
    let state = remote.state.get_untracked();
    let state = state.ok_or_else(|| vs_words::refused(ErrorCode::Unavailable))?;
    let (id, lut) = luts::new(&state, &file.name(), text)?;
    // It has a connection of its own, so it does not matter that nothing was heard while a big file was read.
    match put(&format!("/api/v1/luts/{id}"), &lut, UPLOAD).await {
        Some(answer) => remote.answered(&answer),
        None => remote.tell(vs_words::refused(ErrorCode::Unavailable)),
    }
    Ok(())
}
