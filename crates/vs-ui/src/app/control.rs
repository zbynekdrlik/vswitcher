use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use vs_api::*;

use crate::control::{self, Choice, Look, Move, Tile};
use crate::remote::Remote;
use crate::settings::of_buttons;

#[component]
pub fn Control() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let is_arranging = RwSignal::new(false);
    let ids = remote.show(control::shown);
    let take = move |kind| {
        remote.send(Command::Take(TakeArgs {
            kind,
            duration_ms: None,
        }))
    };
    view! {
        <OnAir/>
        <section class="tiles" aria-label="Zdroje">
            <For each=move || ids.get().unwrap_or_default() key=SourceId::clone let:id>
                <Source id/>
            </For>
        </section>
        <section class="pair">
            <button class="big take" on:click=move |_| take(TransitionKind::Cut)>"Strih"</button>
            <button class="big" on:click=move |_| take(TransitionKind::Fade)>"Prelínačka"</button>
            <Cg/>
        </section>
        <section class="more">
            <Choose
                label="Kamera Moderatori"
                choices=remote.show(control::moderatori)
                choose=move |choice: Choice| {
                    remote.send(Command::Moderatori(ModeratoriArgs { camera: choice.id }))
                }
            />
            <Choose
                label="Obraz pre shading"
                choices=remote.show(control::grading)
                choose=move |choice: Choice| {
                    remote.send(Command::Grading(GradingArgs { source: choice.id }))
                }
            />
            <Crew/>
            <Record/>
            <Choose
                label="Nahrávať samotnú kameru"
                many=true
                choices=remote.show(control::recorded)
                choose=move |choice: Choice| {
                    remote.send(Command::CameraRecording(CameraRecordingArgs {
                        source: choice.id,
                        active: !choice.is_chosen,
                    }))
                }
            />
            <button
                class="row"
                aria-expanded=move || is_arranging.get().to_string()
                on:click=move |_| is_arranging.update(|is| *is = !*is)
            >
                "Upraviť tlačidlá"
            </button>
            <Show when=move || is_arranging.get()>
                <Arrange/>
            </Show>
        </section>
    }
}

/// What is in program and in preview.
#[component]
fn OnAir() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let name = |state: &State, id: &SourceId| vs_words::picture(state, id);
    let program = remote.show(move |state| name(state, &state.program));
    let preview = remote.show(move |state| name(state, &state.preview));
    let fades = remote.show(|state| state.transition.active);
    view! {
        <section class="onair">
            <p class="preview" aria-label="Náhľad"><small>"NÁHĽAD"</small> {move || preview.get()}</p>
            <p
                class="program"
                aria-label="Program"
                class:fades=move || fades.get() == Some(true)
            >
                <small>"PROGRAM"</small>
                {move || program.get()}
            </p>
        </section>
    }
}

/// The button of a source puts it in preview.
#[component]
fn Source(id: SourceId) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let wanted = id.clone();
    let tile = remote.show(move |state| {
        let mut tiles = control::tiles(state).into_iter();
        tiles.find(|tile| tile.id == wanted)
    });
    let of = move |part: fn(Tile) -> String| tile.get().flatten().map(part);
    let look = move || of(|tile| tile.look.class().into());
    view! {
        <button
            class=move || format!("tile {}", look().unwrap_or_default())
            on:click=move |_| remote.send(Command::Preview(PreviewArgs { source: id.clone() }))
        >
            {move || of(|tile| tile.name)}
            <small>{move || tile.get().flatten().and_then(|tile| tile.trouble)}</small>
        </button>
    }
}

#[component]
fn Cg() -> impl IntoView {
    let remote = expect_context::<Remote>();
    [CgLayer::Presenter, CgLayer::SpProgram]
        .map(|layer| {
            let button = remote.show(move |state| {
                let mut all = control::cg(state).into_iter();
                all.find(|button| button.layer == layer)
            });
            let get = move || button.get().flatten();
            let is_on = move || get().is_some_and(|button| button.is_on);
            let turn = move |_| {
                remote.send(Command::Cg(CgArgs {
                    layer,
                    on: Switch::Set(!is_on()),
                    fade_ms: None,
                }))
            };
            let class = move || {
                let look = if is_on() { Look::On } else { Look::Plain };
                format!("big {}", look.class())
            };
            view! {
                <button class=class aria-pressed=move || is_on().to_string() on:click=turn>
                    {move || get().map(|button| button.name)}
                    <small>{move || get().map(|button| button.note)}</small>
                </button>
            }
        })
        .collect_view()
}

/// A line that opens a few choices.
#[component]
fn Choose(
    label: &'static str,
    /// More of them can be chosen together.
    #[prop(optional)]
    many: bool,
    choices: Memo<Option<Vec<Choice>>>,
    #[prop(into)] choose: Callback<Choice>,
) -> impl IntoView {
    let is_open = RwSignal::new(false);
    let chosen = move || {
        let all = choices.get().unwrap_or_default();
        let names = all.into_iter().filter(|c| c.is_chosen).map(|c| c.name);
        let names = names.collect::<Vec<_>>();
        if names.is_empty() {
            "žiadnu".into()
        } else {
            names.join(", ")
        }
    };
    let one = move |choice: Choice| {
        let class = if choice.is_chosen { "tile on" } else { "tile" };
        let pressed = choice.is_chosen.to_string();
        let name = choice.name.clone();
        let click = move |_| {
            choose.run(choice.clone());
            is_open.set(many);
        };
        view! { <button class=class aria-pressed=pressed on:click=click>{name}</button> }
    };
    view! {
        <button
            class="row"
            aria-expanded=move || is_open.get().to_string()
            on:click=move |_| is_open.update(|is| *is = !*is)
        >
            <span>{label}</span>
            <b>{chosen}</b>
        </button>
        <Show when=move || is_open.get()>
            <div class="tiles" role="group" aria-label=label>
                {move || choices.get().unwrap_or_default().into_iter().map(one).collect_view()}
            </div>
        </Show>
    }
}

/// Camera 4 in the picture for the cameramen.
#[component]
fn Crew() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let cam4 = remote.show(|state| state.crew.cam4);
    let is_on = move || cam4.get() == Some(true);
    view! {
        <button
            class="row"
            aria-pressed=move || is_on().to_string()
            on:click=move |_| remote.send(Command::Crew(CrewArgs { cam4: !is_on() }))
        >
            <span>"Kameramani vidia kameru 4"</span>
            <b>{move || if is_on() { "áno" } else { "nie, Ableset" }}</b>
        </button>
    }
}

/// How long the second press that stops a recording is waited for.
const SURE: Duration = Duration::from_secs(4);

/// The recording of the program. Nobody stops it by one wrong press.
#[component]
fn Record() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let recording = remote.show(|state| state.recording.clone());
    let asks = RwSignal::new(false);
    let now = RwSignal::new(js_sys::Date::now());
    let ticking = set_interval_with_handle(
        move || now.set(js_sys::Date::now()),
        Duration::from_millis(500),
    );
    on_cleanup(move || ticking.into_iter().for_each(|handle| handle.clear()));
    let is_active = move || recording.get().is_some_and(|it| it.active);
    let press = move |_| {
        if is_active() && !asks.get_untracked() {
            asks.set(true);
            set_timeout(move || asks.set(false), SURE);
            return;
        }
        asks.set(false);
        remote.send(Command::Recording(RecordingArgs {
            active: !is_active(),
        }));
    };
    let words = move || match (is_active(), asks.get()) {
        (false, _) => "Nahrávať program",
        (true, false) => "Program sa nahráva",
        (true, true) => "Naozaj zastaviť nahrávanie?",
    };
    let clock = move || {
        let since = recording.get()?.since?;
        let passed = (now.get() - js_sys::Date::parse(&since)) / 1000.0;
        Some(control::clock(passed.max(0.0) as u64))
    };
    view! {
        <button
            class="row"
            class:records=is_active
            aria-pressed=move || is_active().to_string()
            on:click=press
        >
            <span>{words}</span>
            <b>{move || clock().unwrap_or_else(|| if is_active() { "začína" } else { "nie" }.into())}</b>
        </button>
    }
}

/// Which sources have a button, and in what order. It is the same on every phone.
#[component]
fn Arrange() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let shown = remote.show(control::tiles);
    let hidden = remote.show(control::hidden);
    let change = move |id: SourceId, how: Move| {
        let new = remote.state.with_untracked(|state| {
            let state = state.as_deref()?;
            let new = control::moved(&control::shown(state), &id, how)?;
            Some(of_buttons(state, new))
        });
        if let Some(new) = new {
            spawn_local(async move {
                remote.set_settings(&new).await;
            });
        }
    };
    let button = move |tile: &Tile, how: Move, sign: &'static str, does: &str| {
        let (id, label) = (tile.id.clone(), format!("{}: {does}", tile.name));
        view! {
            <button class="small" aria-label=label on:click=move |_| change(id.clone(), how)>
                {sign}
            </button>
        }
    };
    let with = move |tile: Tile| {
        view! {
            <li>
                <span>{tile.name.clone()}</span>
                {button(&tile, Move::Before, "↑", "skôr")}
                {button(&tile, Move::After, "↓", "neskôr")}
                {button(&tile, Move::Away, "×", "skryť")}
            </li>
        }
    };
    let without = move |tile: Tile| {
        view! {
            <li class="muted">
                <span>{tile.name.clone()}</span>
                {button(&tile, Move::Here, "+", "ukázať")}
            </li>
        }
    };
    view! {
        <ul class="arrange">
            {move || shown.get().unwrap_or_default().into_iter().map(with).collect_view()}
            {move || hidden.get().unwrap_or_default().into_iter().map(without).collect_view()}
        </ul>
    }
}
