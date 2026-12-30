use std::mem::replace;
use std::time::Duration;

use leptos::html::Button;
use leptos::prelude::*;
use leptos::wasm_bindgen::JsCast;
use vs_api::*;
use web_sys::HtmlElement;

use super::News;
use super::multiview::Multiview;
use crate::changes::Changes;
use crate::control::{self, Choice, Look, Move, Names, Tile};
use crate::multiview::shows_on_air;
use crate::remote::Remote;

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
    let is_said = remote.show(shows_on_air);
    view! {
        <Multiview/>
        <OnAir is_said=move || is_said.get() == Some(true)/>
        <section class="tiles sources" aria-label="Zdroje">
            <For each=move || ids.get().unwrap_or_default() key=SourceId::clone let:id>
                <Source id/>
            </For>
        </section>
        // Under the multiview of a wide screen, it is the bar of the operator's window.
        <div class="bar">
            <section class="pair">
                <button class="big take" on:click=move |_| take(TransitionKind::Cut)>"Strih"</button>
                <button class="big" on:click=move |_| take(TransitionKind::Fade)>"Prelínačka"</button>
                <Cg/>
            </section>
            <section class="more quick">
                <Choose
                    label="Kamera Moderatori"
                    choices=remote.show(control::moderatori)
                    choose=move |choice: Choice| {
                        remote.send(Command::Moderatori(ModeratoriArgs { camera: choice.id }))
                    }
                />
                <Record/>
            </section>
        </div>
        // Under what changes the program, so that nothing of that moves under the finger when one comes or goes.
        <News/>
        <section class="more">
            <Choose
                label="Obraz pre shading"
                choices=remote.show(control::grading)
                choose=move |choice: Choice| {
                    remote.send(Command::Grading(GradingArgs { source: choice.id }))
                }
            />
            <Crew/>
            <Choose
                label="Nahrávať samotnú kameru"
                many=true
                choices=remote.show(control::recorded)
                later=remote.show(control::begins)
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

/// What is in program and in preview. On a wide screen it is not there when the multiview above it says the same.
#[component]
fn OnAir(is_said: impl Fn() -> bool + Send + 'static) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let name = |state: &State, id: &SourceId| vs_words::picture(state, id);
    let program = remote.show(move |state| name(state, &state.program));
    let preview = remote.show(move |state| name(state, &state.preview));
    let fades = remote.show(|state| state.transition.active);
    view! {
        <section class="onair" class:said=is_said>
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
    let look = move || {
        tile.get()
            .flatten()
            .map(|tile| tile.look)
            .unwrap_or_default()
    };
    view! {
        <button
            class=move || format!("tile {}", look().class())
            aria-description=move || look().words()
            on:click=move |_| remote.send(Command::Preview(PreviewArgs { source: id.clone() }))
        >
            <span>{move || of(|tile| tile.name)}</span>
            <small>{move || tile.get().flatten().and_then(|tile| tile.trouble)}</small>
        </button>
    }
}

#[component]
fn Cg() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let buttons = remote.show(control::cg);
    let ids = Memo::new(move |_| {
        let buttons = buttons.get().unwrap_or_default().into_iter();
        buttons.map(|button| button.id).collect::<Vec<_>>()
    });
    let one = move |id: SourceId| {
        let button = {
            let id = id.clone();
            Memo::new(move |_| {
                let mut all = buttons.get().unwrap_or_default().into_iter();
                all.find(|button| button.id == id)
            })
        };
        let is_on = move || button.get().is_some_and(|button| button.is_on);
        let turn = move |_| {
            remote.send(Command::Cg(CgArgs {
                layer: id.clone(),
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
                {move || button.get().map(|button| button.name)}
                <small>{move || button.get().map(|button| button.note)}</small>
            </button>
        }
    };
    view! { <For each=move || ids.get() key=Clone::clone children=one/> }
}

/// The next of quick taps comes sooner. It belongs to the one before: it is not the answer to a question, and not for
/// what has come under the finger since.
const TAP: Duration = Duration::from_millis(600);

/// Something that only a second press does.
#[derive(Clone, Copy)]
struct Twice {
    /// When it was pressed the last time, while the second press is waited for.
    pressed: RwSignal<Option<f64>>,
    wait: StoredValue<Option<TimeoutHandle>>,
}

impl Twice {
    /// How long the second press is waited for.
    const LONG: Duration = Duration::from_secs(4);
    fn new() -> Self {
        Self {
            pressed: RwSignal::new(None),
            wait: StoredValue::new(None),
        }
    }

    fn asks(self) -> bool {
        self.pressed.with(Option::is_some)
    }

    /// Whether this is the second press.
    fn press(self) -> bool {
        let now = js_sys::Date::now();
        let last = self.pressed.get_untracked();
        let is_second = last.is_some_and(|last| now - last >= TAP.as_secs_f64() * 1000.0);
        self.pressed.set((!is_second).then_some(now));
        let forget = move || {
            // The button may be gone by now.
            let _ = self.pressed.try_set(None);
        };
        let wait = set_timeout_with_handle(forget, Self::LONG).ok();
        let old = self.wait.try_update_value(|own| replace(own, wait));
        if let Some(old) = old.flatten() {
            old.clear();
        }
        is_second
    }
}

/// A line that opens a few choices.
#[component]
fn Choose(
    label: &'static str,
    /// More of them can be chosen together, and one is taken back only by a second press.
    #[prop(optional)]
    many: bool,
    choices: Memo<Option<Vec<Choice>>>,
    /// What is to come, said after those that are chosen.
    #[prop(optional)]
    later: Option<Memo<Option<String>>>,
    #[prop(into)] choose: Callback<Choice>,
) -> impl IntoView {
    let is_open = RwSignal::new(false);
    let closing = StoredValue::new(None::<TimeoutHandle>);
    let stay = move || {
        if let Some(closing) = closing.try_update_value(Option::take).flatten() {
            closing.clear();
        }
    };
    on_cleanup(stay);
    let row = NodeRef::<Button>::new();
    let chosen = move || {
        let later = later.and_then(|later| later.get()).unwrap_or_default();
        control::says(&choices.get().unwrap_or_default(), &later)
    };
    let one = move |choice: Choice| {
        let class = if choice.is_chosen { "tile on" } else { "tile" };
        let pressed = choice.is_chosen.to_string();
        let name = choice.name.clone();
        let back = Twice::new();
        let click = move |_| {
            if many && choice.is_chosen && !back.press() {
                return;
            }
            choose.run(choice.clone());
            if many {
                return;
            }
            stay();
            let close = move || {
                let _ = is_open.try_set(false);
            };
            closing.set_value(set_timeout_with_handle(close, TAP).ok());
            if let Some(row) = row.get_untracked() {
                // This button goes, and the next Enter would be for another one.
                let _ = row.focus();
            }
        };
        view! {
            <button class=class aria-pressed=pressed on:click=click>
                <span>{name}</span>
                <small>{move || back.asks().then_some("naozaj zastaviť?")}</small>
            </button>
        }
    };
    view! {
        <button
            class="row"
            node_ref=row
            aria-expanded=move || is_open.get().to_string()
            on:click=move |_| {
                stay();
                is_open.update(|is| *is = !*is);
            }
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

/// The recording of the program. Nobody stops it by one wrong press.
#[component]
fn Record() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let recording = remote.show(|state| state.recording.clone());
    let cameras = remote.show(control::recorded_too);
    let program = remote.show(control::recording);
    let program = move || program.get().unwrap_or(("Nahrávať program", "nie"));
    let stop = Twice::new();
    let now = RwSignal::new(js_sys::Date::now());
    let ticking = set_interval_with_handle(
        move || now.set(js_sys::Date::now()),
        Duration::from_millis(500),
    );
    on_cleanup(move || ticking.into_iter().for_each(|handle| handle.clear()));
    let is_active = move || recording.get().is_some_and(|it| it.active);
    let press = move |_| {
        if is_active() && !stop.press() {
            return;
        }
        remote.send(Command::Recording(RecordingArgs {
            active: !is_active(),
        }));
    };
    let words = move || match is_active() && stop.asks() {
        true => "Naozaj zastaviť nahrávanie?",
        false => program().0,
    };
    let clock = move || {
        let since = recording.get()?.since?;
        let there = now.get() - remote.ahead.get();
        let passed = (there - js_sys::Date::parse(&since)) / 1000.0;
        Some(vs_words::clock(passed.max(0.0) as u64))
    };
    view! {
        <button
            class="row"
            class:records=is_active
            aria-pressed=move || is_active().to_string()
            on:click=press
        >
            <span>{words}</span>
            <b>
                {move || clock().unwrap_or_else(|| program().1.into())}
                {move || cameras.get().filter(|_| is_active())}
            </b>
        </button>
    }
}

/// Which sources have a button, and in what order. It is the same on every phone.
#[component]
fn Arrange() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let changes = expect_context::<Changes>();
    let shown = Memo::new(move |_| {
        let usual = || Some(control::shown(remote.state.read().as_deref()?));
        changes.buttons.now.get().or_else(usual).unwrap_or_default()
    });
    let names = move |of: fn(&State, &[SourceId]) -> Names| {
        let state = remote.state.read();
        let named = state.as_deref().map(|state| of(state, &shown.read()));
        named.unwrap_or_default()
    };
    let button =
        move |(id, name): &(SourceId, String), how: Move, sign: &'static str, does: &str| {
            let (id, label) = (id.clone(), format!("{name}: {does}"));
            let value = id.to_string();
            let press = move |event: leptos::ev::MouseEvent| {
                let Some(new) = control::moved(&shown.get_untracked(), &id, how) else {
                    return;
                };
                changes.buttons(new);
                let button: HtmlElement = event_target(&event);
                let same = format!(".arrange [value='{id}']");
                request_animation_frame(move || {
                    // A button that was moved in the page has no focus any more, and the next Enter would be for
                    // another one. One that is gone has left the source in the other half of the list.
                    let there = document().query_selector(&same).ok().flatten();
                    let there = there.and_then(|there| there.dyn_into().ok());
                    let next = Some(button).filter(|it| it.is_connected()).or(there);
                    if let Some(next) = next {
                        let _ = next.focus();
                    }
                });
            };
            view! {
                <button class="small" value=value aria-label=label on:click=press>{sign}</button>
            }
        };
    let with = move |tile: (SourceId, String)| {
        view! {
            <li>
                <span>{tile.1.clone()}</span>
                {button(&tile, Move::Before, "↑", "skôr")}
                {button(&tile, Move::After, "↓", "neskôr")}
                {button(&tile, Move::Away, "×", "skryť")}
            </li>
        }
    };
    let without = move |tile: (SourceId, String)| {
        view! {
            <li class="muted">
                <span>{tile.1.clone()}</span>
                {button(&tile, Move::Here, "+", "ukázať")}
            </li>
        }
    };
    view! {
        <ul class="arrange">
            <For each=move || names(control::with_button) key=Clone::clone children=with/>
            <For each=move || names(control::without_button) key=Clone::clone children=without/>
        </ul>
    }
}
