//! Draws the page.

mod control;
mod layouts;
mod luts;
mod multiview;
mod parts;
mod scenes;
mod settings;
mod status;

use leptos::ev::KeyboardEvent;
use leptos::prelude::*;
use leptos::wasm_bindgen::JsCast;
use web_sys::HtmlButtonElement;

use crate::away;
use crate::remote::Remote;
use crate::version::is_old;

use control::Control;
use layouts::Layouts;
use scenes::ScenesAndSources;
use settings::Settings;
use status::Status;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Control,
    Status,
    Settings,
    Scenes,
    Layouts,
}

impl Screen {
    /// Those without a label are opened from the settings.
    const ALL: [(Self, &str, &str); 5] = [
        (Self::Control, "ovladanie", "Ovládanie"),
        (Self::Status, "stav", "Stav"),
        (Self::Settings, "nastavenia", "Nastavenia"),
        (Self::Scenes, "sceny", ""),
        (Self::Layouts, "rozlozenie", ""),
    ];

    /// The one that the address of the page asks for, so that it stays after the page is loaded again.
    fn asked() -> Self {
        let hash = window().location().hash().unwrap_or_default();
        let asked = |(_, name, _): &&(Self, &str, &str)| hash.strip_prefix('#') == Some(name);
        Self::ALL
            .iter()
            .find(asked)
            .map_or(Self::Control, |it| it.0)
    }

    /// Where it is in the menu.
    fn menu(self) -> Self {
        match self {
            Self::Scenes | Self::Layouts => Self::Settings,
            other => other,
        }
    }
}

#[component]
pub fn App() -> impl IntoView {
    let remote = Remote::start();
    provide_context(remote);
    let screen = RwSignal::new(Screen::asked());
    window_event_listener(leptos::ev::hashchange, move |_| screen.set(Screen::asked()));
    window_event_listener(leptos::ev::keydown, press_once);
    load_new_version(remote);

    let box_name = remote.show(|state| state.box_name.clone());
    let server = remote.server;
    let has_state = remote.show(|_| ());
    let in_menu = Screen::ALL.into_iter().filter(|it| !it.2.is_empty());
    let links = in_menu.map(|(one, name, label)| {
        let current = move || (screen.get().menu() == one).then_some("page");
        view! { <a href=format!("#{name}") aria-current=current>{label}</a> }
    });
    view! {
        <div
            class="page"
            class:cuts=move || screen.get() == Screen::Control
            class:away=move || remote.is_away.get()
        >
            <header>
                <nav>{links.collect_view()}</nav>
                <p class="who">
                    <b>{move || box_name.get().or_else(|| server.get().map(|it| it.box_name))}</b>
                    <span id="version">{move || server.get().map(|it| format!("v{}", it.version))}</span>
                </p>
                // Over the menu, which is always at the top: nothing under it changes the program.
                <p class="notice" role="status">{move || remote.notice.get()}</p>
            </header>
            <Show when=move || !(screen.get() == Screen::Control && has_state.get().is_some())>
                <News/>
            </Show>
            <Show
                when=move || has_state.get().is_some()
                fallback=move || view! { <p class="wait">{move || away::waiting(remote.is_off.get())}</p> }
            >
                <main>
                    {move || match screen.get() {
                        Screen::Control => view! { <Control/> }.into_any(),
                        Screen::Status => view! { <Status/> }.into_any(),
                        Screen::Settings => view! { <Settings/> }.into_any(),
                        Screen::Scenes => view! { <ScenesAndSources/> }.into_any(),
                        Screen::Layouts => view! { <Layouts/> }.into_any(),
                    }}
                </main>
            </Show>
        </div>
    }
}

/// A browser presses a button again and again while Enter is held. Here every press can change the program.
fn press_once(event: KeyboardEvent) {
    let target = event.target();
    let is_button = target.is_some_and(|it| it.has_type::<HtmlButtonElement>());
    if event.repeat() && is_button {
        event.prevent_default();
    }
}

/// What is wrong now.
#[component]
fn News() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let alerts = remote.show(|state| {
        let texts = state.alerts.iter().map(|alert| alert.text.clone());
        texts.collect::<Vec<_>>()
    });
    let away = move || {
        let is_lost = remote.is_away.get() && remote.state.with(Option::is_some);
        is_lost.then(|| view! { <li>{away::lost(remote.is_off.get())}</li> })
    };
    // Where only the first one has room, as in the operator's window.
    let others = move || {
        let is_lost = remote.is_away.get() && remote.state.with(Option::is_some);
        let all = usize::from(is_lost) + alerts.with(|all| all.as_ref().map_or(0, Vec::len));
        (all > 1).then(|| view! { <li class="others">{format!("+{}", all - 1)}</li> })
    };
    let alerts = move || {
        let one = |text| view! { <li>{text}</li> };
        alerts
            .get()
            .unwrap_or_default()
            .into_iter()
            .map(one)
            .collect_view()
    };
    view! {
        <ul class="alerts" role="alert">{away} {alerts} {others}</ul>
    }
}

/// After an update of the server the page is an old one, and loads itself again.
fn load_new_version(remote: Remote) {
    const TRIED: &str = "vswitcher-version";
    Effect::new(move |_| {
        let Some(server) = remote.server.get() else {
            return;
        };
        let Ok(Some(memory)) = window().session_storage() else {
            return;
        };
        let tried = memory.get_item(TRIED).ok().flatten();
        let version = server.version;
        if is_old(env!("CARGO_PKG_VERSION"), &version, tried.as_deref())
            && memory.set_item(TRIED, &version).is_ok()
        {
            let _ = window().location().reload();
        }
    });
}
