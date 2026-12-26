use std::time::Duration;

use leptos::ev::MouseEvent;
use leptos::prelude::*;
use vs_hand::Hand;

use crate::multiview::{Field, multiview};
use crate::remote::Remote;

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
    view! {
        <Show when=move || now.read().is_some()>
            <section class="multiview" aria-label="Multiview" style:aspect-ratio=ratio>
                <For each=numbers key=|number| *number children=field/>
            </section>
        </Show>
    }
}

/// One field. It says what is in it while it has no picture.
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
