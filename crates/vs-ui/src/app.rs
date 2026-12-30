//! Draws the page.

mod camera;
mod control;
mod layouts;
mod live;
mod luts;
mod multiview;
mod parts;
mod scenes;
mod settings;
mod status;

use leptos::ev::KeyboardEvent;
use leptos::prelude::*;
use leptos::wasm_bindgen::{JsCast, JsValue};
use web_sys::HtmlButtonElement;

use crate::away;
use crate::camera::SCREEN as CAMERA;
use crate::changes::Changes;
use crate::remote::{self, Remote};

use camera::Large;
use control::Control;
use layouts::Layouts;
use scenes::ScenesAndSources;
use settings::Settings;
use status::Status;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Control,
    Camera,
    Status,
    Settings,
    Scenes,
    Layouts,
}

impl Screen {
    /// Those without a label are opened from the settings.
    const ALL: [(Self, &str, &str); 6] = [
        (Self::Control, "ovladanie", "Ovládanie"),
        (Self::Camera, CAMERA, "Kamera"),
        (Self::Status, "stav", "Stav"),
        (Self::Settings, "nastavenia", "Nastavenia"),
        (Self::Scenes, "sceny", ""),
        (Self::Layouts, "rozlozenie", ""),
    ];

    /// The one that the address of the page asks for, so that it stays after the page is loaded again.
    fn asked() -> Self {
        let hash = hash();
        // What follows is for the screen itself.
        let name = hash.trim_start_matches('#').split('/').next();
        let asked = |screen: &&(Self, &str, &str)| name == Some(screen.1);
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

/// The part of the address of the page that says what it shows.
fn hash() -> String {
    window().location().hash().unwrap_or_default()
}

/// Says it more exactly there, without a step for the button that goes back.
fn put_hash(hash: &str) {
    let history = window().history();
    // The page does without it.
    let _ = history.and_then(|it| it.replace_state_with_url(&JsValue::NULL, "", Some(hash)));
}

#[component]
pub fn App() -> impl IntoView {
    let remote = remote::start();
    provide_context(remote);
    provide_context(Changes::new(remote));
    let screen = RwSignal::new(Screen::asked());
    window_event_listener(leptos::ev::hashchange, move |_| screen.set(Screen::asked()));
    window_event_listener(leptos::ev::keydown, press_once);

    let box_name = remote.show(|state| state.box_name.clone());
    let server = remote.server;
    // The page came with the server's version. The engine can have another one.
    let known_box = move || Some(server.get()?.more.get("box")?.as_str()?.to_owned());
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
            class:looks=move || screen.get() == Screen::Camera
            class:away=move || remote.is_away.get()
        >
            <header>
                <nav>{links.collect_view()}</nav>
                <p class="who">
                    <b>{move || box_name.get().or_else(known_box)}</b>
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
                        Screen::Camera => view! { <Large/> }.into_any(),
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
