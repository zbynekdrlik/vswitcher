use std::time::Duration;

use leptos::ev::{MouseEvent, PointerEvent};
use leptos::prelude::*;
use vs_hand::Hand;

use super::live::{Live, Picture};
use crate::live::without_picture;
use crate::multiview::{Field, multiview};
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
    let width_to_height = move || {
        let now = now.read();
        now.as_ref()
            .map(|it| (f64::from(it.width) / f64::from(it.height.max(1))).to_string())
    };
    // When the finger or the mouse was put down, until its click comes. Not every press ends in one.
    let pressed = StoredValue::new(None);
    let down = move |event: PointerEvent| {
        let is_click = event.is_primary() && event.button() == 0;
        pressed.set_value(is_click.then(|| event.time_stamp()));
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
            // The click of a finger on an iPhone has the time when the page got to it, which may have been busy. That of
            // a key counts no presses.
            let down = pressed.try_update_value(Option::take).flatten();
            let down = down.filter(|_| event.detail() > 0);
            let at = ms(down.unwrap_or_else(|| event.time_stamp()));
            let command = hand.try_update_value(|hand| hand.field(number, &source, &state, at, at));
            if let Some(command) = command.flatten() {
                remote.send(command);
            }
        };
        view! { <Pane field press/> }
    };
    let live = Live::new();
    let why =
        live.without(|why, detail, is_long| without_picture(why, detail, is_long, "multiview"));
    view! {
        <Show when=move || now.read().is_some()>
            <section
                class="multiview"
                class:live=live.is_live
                aria-label="Multiview"
                style:aspect-ratio=ratio
                style=("--ratio", width_to_height)
                data-delay-ms=move || live.delay.get()
                on:pointerdown=down
            >
                <Picture address=PICTURE live/>
                <For each=numbers key=|number| *number children=field/>
                {move || why.get().map(|why| view! { <p class="why" role="note">{why}</p> })}
            </section>
        </Show>
    }
}

fn ms(time: f64) -> Duration {
    Duration::from_secs_f64(time.max(0.0) / 1000.0)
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
    let class = move || field.get().map(|field| field.class()).unwrap_or_default();
    let look = move || field.get().map(|field| field.look).unwrap_or_default();
    let is_picked = Memo::new(move |_| field.get().is_some_and(|field| field.source.is_some()));
    move || {
        if is_picked.get() {
            view! {
                <button
                    class=class
                    style=style
                    aria-label=move || name().map(|name| format!("Obraz {name}"))
                    aria-description=move || look().words()
                    on:click=press
                >
                    <span>{name}</span>
                </button>
            }
            .into_any()
        } else {
            view! {
                <p class=class style=style><span>{name}</span></p>
            }
            .into_any()
        }
    }
}
