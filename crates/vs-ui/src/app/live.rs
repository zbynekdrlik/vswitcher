use std::time::Duration;

use leptos::prelude::*;
use wstack_view::page::{Player, Shown};
use wstack_view::rules::Why;

use crate::live::{comes, delay_ms, is_live};

/// The picture usually comes sooner. After this it is said that it does not.
const LONG: Duration = Duration::from_secs(6);

/// How a live picture goes, for the screen that shows it.
#[derive(Clone, Copy)]
pub struct Live {
    shown: RwSignal<Shown>,
    is_long: RwSignal<bool>,
    pub is_live: Memo<bool>,
    /// In ms, for measurements.
    pub delay: Memo<Option<f64>>,
}

impl Live {
    /// Has to be called in the component that shows the picture.
    pub fn new() -> Self {
        let shown = RwSignal::new(Shown::default());
        let comes = Memo::new(move |_| shown.with(|shown| comes(shown.why)));
        let is_long = RwSignal::new(false);
        Effect::new(move |before: Option<Option<TimeoutHandle>>| {
            if let Some(before) = before.flatten() {
                before.clear();
            }
            is_long.set(false);
            // The page may show something else by then.
            let late = move || {
                let _ = is_long.try_set(true);
            };
            let wait = comes.get().then(|| set_timeout_with_handle(late, LONG));
            wait.and_then(Result::ok)
        });
        Self {
            shown,
            is_long,
            is_live: Memo::new(move |_| shown.with(is_live)),
            delay: Memo::new(move |_| shown.with(delay_ms)),
        }
    }

    /// What is said in the place of the picture: `words` are told why there is none, with the technical words for it,
    /// and whether it should have come already.
    pub fn without(
        self,
        words: impl Fn(Why, &str, bool) -> Option<String> + Send + Sync + 'static,
    ) -> Memo<Option<String>> {
        Memo::new(move |_| {
            let shown = self.shown.read();
            words(shown.why?, &shown.detail, self.is_long.get())
        })
    }
}

/// The picture that the server has at the address. It is taken from the strih as long as this is on the screen.
#[component]
pub fn Picture(#[prop(into)] address: String, live: Live) -> impl IntoView {
    let canvas = NodeRef::new();
    let player = StoredValue::new_local(None);
    let shown = live.shown;
    Effect::new(move || {
        if let Some(canvas) = canvas.get() {
            let tell = move |now: &Shown| shown.set(now.clone());
            player.set_value(Some(Player::new(canvas, &address, tell)));
        }
    });
    on_cleanup(move || {
        let _ = shown.try_set(Shown::default());
    });
    view! { <canvas node_ref=canvas aria-hidden="true"></canvas> }
}
