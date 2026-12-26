use std::time::Duration;

use leptos::ev::MouseEvent;
use leptos::prelude::*;
use vs_hand::Hand;

use wstack_view::page::{Player, Shown};

use crate::multiview::{Field, delay_ms, is_live, multiview, without_picture};
use crate::remote::Remote;

const PICTURE: &str = "/api/v1/views/multiview/live";

/// The multiview as on the strih: a click on a field is preview, a double click is program.
#[component]
pub fn Multiview() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let hand = StoredValue::new(Hand::default());
    let now = remote.show(multiview);
    let now = Memo::new(move |_| now.get().flatten());
    let numbers = move || 0..now.read().as_ref().map_or(0, |it| it.fields.len());
    let ratio = move || {
        let now = now.read();
        now.as_ref()
            .map(|it| format!("{} / {}", it.width, it.height))
    };
    let field = move |number: usize| {
        let field = Memo::new(move |_| {
            let now = now.read();
            now.as_ref()?.fields.get(number).cloned()
        });
        let press = move |event: MouseEvent| {
            let source = field.get_untracked().and_then(|field| field.source);
            let (Some(source), Some(state)) = (source, remote.state.get_untracked()) else {
                return;
            };
            // When it was pressed, also when the page had no time until now.
            let at = Duration::from_secs_f64(event.time_stamp().max(0.0) / 1000.0);
            let command = hand.try_update_value(|hand| hand.field(number, &source, &state, at, at));
            if let Some(command) = command.flatten() {
                remote.send(command);
            }
        };
        view! { <Pane field press/> }
    };
    let shown = RwSignal::new(Shown::default());
    let is_live = Memo::new(move |_| shown.with(is_live));
    let delay = Memo::new(move |_| shown.with(delay_ms));
    let why = Memo::new(move |_| {
        let shown = shown.read();
        without_picture(shown.why?, &shown.detail)
    });
    view! {
        <Show when=move || now.read().is_some()>
            <section
                class="multiview"
                class:live=is_live
                aria-label="Multiview"
                style:aspect-ratio=ratio
                data-delay-ms=move || delay.get()
            >
                <Picture shown/>
                <For each=numbers key=|number| *number children=field/>
                {move || why.get().map(|why| view! { <p class="why" role="note">{why}</p> })}
            </section>
        </Show>
    }
}

/// The live picture. It is taken from the strih as long as this is on the screen.
#[component]
fn Picture(shown: RwSignal<Shown>) -> impl IntoView {
    let canvas = NodeRef::new();
    let player = StoredValue::new_local(None);
    Effect::new(move || {
        if let Some(canvas) = canvas.get() {
            let tell = move |now: &Shown| shown.set(now.clone());
            player.set_value(Some(Player::new(canvas, PICTURE, tell)));
        }
    });
    on_cleanup(move || shown.set(Shown::default()));
    view! { <canvas node_ref=canvas aria-hidden="true"></canvas> }
}

/// One field. It says what is in it while there is no live picture, where that is written too.
#[component]
fn Pane(
    field: Memo<Option<Field>>,
    press: impl Fn(MouseEvent) + Copy + Send + 'static,
) -> impl IntoView {
    let style = move || {
        let [x, y, width, height] = field.get().map(|field| field.place).unwrap_or_default();
        format!("left:{x}%;top:{y}%;width:{width}%;height:{height}%")
    };
    let name = move || field.get().map(|field| field.name);
    let look = move || field.get().map(|field| field.look).unwrap_or_default();
    let is_picked = Memo::new(move |_| field.get().is_some_and(|field| field.source.is_some()));
    move || {
        if is_picked.get() {
            view! {
                <button
                    class=move || look().class()
                    style=style
                    aria-label=move || name().map(|name| format!("Obraz {name}"))
                    aria-description=move || look().words()
                    on:click=press
                >
                    {name}
                </button>
            }
            .into_any()
        } else {
            view! { <p class=move || look().class() style=style>{name}</p> }.into_any()
        }
    }
}
