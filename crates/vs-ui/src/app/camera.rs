use leptos::prelude::*;
use vs_api::SourceId;

use super::live::{Live, Picture};
use crate::camera::{self, Camera};
use crate::remote::Remote;

/// Under this name the browser keeps which camera was shown last.
const LAST: &str = "vswitcher.camera";

/// One camera as large as the window allows, and a choice of the others. The choice is only of this window: it is in its
/// address.
#[component]
pub fn Large() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let hash = RwSignal::new(super::hash());
    let listener = window_event_listener(leptos::ev::hashchange, move |_| hash.set(super::hash()));
    on_cleanup(move || listener.remove());
    let last = StoredValue::new(storage().and_then(|it| it.get_item(LAST).ok().flatten()));
    let chosen = remote.show(move |state| {
        let hash = hash.get();
        last.with_value(|last| camera::chosen(state, camera::asked(&hash), last.as_deref()))
    });
    let chosen = Memo::new(move |_| chosen.get().flatten());
    Effect::new(move || {
        let Some(id) = chosen.get() else { return };
        if camera::is_any(&hash.read()) {
            // Another window of this browser can choose another camera, and this one keeps its own.
            super::put_hash(&camera::address(&id));
            hash.set(super::hash());
        }
        if let Some(storage) = storage() {
            // A browser that keeps nothing begins with the first camera again.
            let _ = storage.set_item(LAST, id.as_str());
        }
        last.set_value(Some(id.to_string()));
    });
    let cameras = remote.show(camera::cameras);
    let ids = Memo::new(move |_| {
        let cameras = cameras.get().unwrap_or_default();
        cameras.into_iter().map(|one| one.id).collect::<Vec<_>>()
    });
    view! {
        <nav class="cameras" aria-label="Kamery">
            <For each=move || ids.get() key=SourceId::clone let:id>
                <Link id chosen/>
            </For>
        </nav>
        <div class="stage">{move || chosen.get().map(|id| view! { <One id/> })}</div>
    }
}

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

fn known(remote: Remote, id: &SourceId) -> Memo<Option<Camera>> {
    let id = id.clone();
    let camera = remote.show(move |state| camera::of(state, &id));
    Memo::new(move |_| camera.get().flatten())
}

#[component]
fn Link(id: SourceId, chosen: Memo<Option<SourceId>>) -> impl IntoView {
    let camera = known(expect_context::<Remote>(), &id);
    let href = camera::address(&id);
    let current = move || (chosen.get().as_ref() == Some(&id)).then_some("true");
    let look = move || camera.get().map(|it| it.look).unwrap_or_default();
    let trouble = move || camera.get().and_then(|it| vs_words::trouble(it.signal));
    view! {
        <a
            href=href
            class=move || look().class()
            aria-current=current
            aria-description=move || look().words()
        >
            {move || camera.get().map(|it| it.name)}
            {move || trouble().map(|words| view! { <small>{words}</small> })}
        </a>
    }
}

/// The camera itself. Its frame says whether it is in the program or in the preview.
#[component]
fn One(id: SourceId) -> impl IntoView {
    let camera = known(expect_context::<Remote>(), &id);
    let live = Live::new();
    let lost = Memo::new(move |_| camera.get().as_ref().and_then(camera::nothing_comes));
    let without = live.without(camera::without_picture);
    let why = move || lost.get().or_else(|| without.get());
    let is_live = move || live.is_live.get() && lost.read().is_none();
    let look = move || camera.get().map(|it| it.look).unwrap_or_default();
    view! {
        <section
            class=move || format!("large {}", look().class())
            class:live=is_live
            aria-label=move || camera.get().map(|it| it.name)
            aria-description=move || look().words()
            data-delay-ms=move || live.delay.get()
        >
            <Picture address=camera::picture(&id) live/>
            {move || why().map(|why| view! { <p class="why" role="note">{why}</p> })}
        </section>
    }
}
