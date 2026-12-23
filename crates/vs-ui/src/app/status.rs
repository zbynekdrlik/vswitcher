use leptos::prelude::*;
use vs_api::{Command, NdiArgs, OutputArgs, ReloadArgs, Show as Shown, SourceId, Switch};

use super::parts::{Options, Says, Select, Turn};
use crate::remote::Remote;
use crate::status;

#[component]
pub fn Status() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let whole = Memo::new(move |_| {
        let server = remote.server.get();
        remote.state.with(|state| {
            let state = state.as_deref()?;
            Some(status::whole(
                state,
                server.as_ref().map(|it| it.version.as_str()),
            ))
        })
    });
    let count = whole.get_untracked().unwrap_or_default().len();
    let lines = (0..count).map(|n| {
        let line = Signal::derive(move || whole.with(|all| all.as_ref()?.get(n).cloned()));
        view! { <li><Says line/></li> }
    });
    view! {
        <ul class="lines">{lines.collect_view()}</ul>
        <Guests/>
        <Senders/>
        <Screens/>
        <p class="links"><a href="/api/v1/docs">"Popis API"</a></p>
    }
}

/// The pages and the NDI sources.
#[component]
fn Guests() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let guests = remote.show(status::guests);
    let ids = Memo::new(move |_| {
        let all = guests.get().unwrap_or_default().into_iter();
        all.map(|guest| (guest.id, guest.is_page))
            .collect::<Vec<_>>()
    });
    let row = move |(id, is_page): (SourceId, bool)| {
        let wanted = id.clone();
        let line = Signal::derive(move || {
            let all = guests.get()?;
            all.into_iter()
                .find(|guest| guest.id == wanted)
                .map(|guest| guest.line)
        });
        let name = line
            .get_untracked()
            .map(|line| line.label)
            .unwrap_or_default();
        let reload = is_page.then(|| {
            let press = move |_| remote.send(Command::Reload(ReloadArgs { source: id.clone() }));
            view! {
                <button class="small" aria-label=format!("{name}: načítať znova") on:click=press>"↻"</button>
            }
        });
        view! { <li><Says line/> {reload}</li> }
    };
    view! {
        <Show when=move || !ids.get().is_empty()>
            <h2>"Stránky a NDI zdroje"</h2>
            <ul class="lines">
                <For each=move || ids.get() key=Clone::clone children=row/>
            </ul>
        </Show>
    }
}

/// The outputs over NDI.
#[component]
fn Senders() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let senders = remote.show(status::senders);
    let ids = Memo::new(move |_| {
        let all = senders.get().unwrap_or_default().into_iter();
        all.map(|sender| sender.id).collect::<Vec<_>>()
    });
    let row = move |id: String| {
        let wanted = id.clone();
        let sender = Memo::new(move |_| {
            let all = senders.get()?;
            all.into_iter().find(|sender| sender.id == wanted)
        });
        let line = Signal::derive(move || sender.get().map(|sender| sender.line));
        let is_on = Signal::derive(move || sender.get().is_some_and(|sender| sender.is_on));
        let label = line
            .get_untracked()
            .map(|line| line.label)
            .unwrap_or_default();
        let turn = move |on| {
            remote.send(Command::Ndi(NdiArgs {
                output: id.clone(),
                on: Switch::Set(on),
            }))
        };
        view! { <li><Says line/> <Turn label is_on turn/></li> }
    };
    view! {
        <Show when=move || !ids.get().is_empty()>
            <h2>"Výstupy cez NDI"</h2>
            <ul class="lines">
                <For each=move || ids.get() key=Clone::clone children=row/>
            </ul>
        </Show>
    }
}

/// The screens at the connectors of the strih.
#[component]
fn Screens() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let screens = remote.show(status::screens);
    let names = Memo::new(move |_| {
        let all = screens.get().unwrap_or_default().into_iter();
        all.map(|screen| screen.name).collect::<Vec<_>>()
    });
    let options = || -> Options {
        vec![
            ("program".into(), "Program".into()),
            ("multiview".into(), "Multiview".into()),
        ]
    };
    let row = move |name: String| {
        let wanted = name.clone();
        let chosen = Signal::derive(move || {
            let screen = screens
                .get()?
                .into_iter()
                .find(|screen| screen.name == wanted)?;
            match screen.show {
                Shown::Program => Some("program".into()),
                Shown::Multiview => Some("multiview".into()),
                Shown::Unknown => None,
            }
        });
        let output = name.clone();
        let choose = move |id: Option<SourceId>| {
            let show = match id.as_ref().map(SourceId::as_str) {
                Some("program") => Shown::Program,
                _ => Shown::Multiview,
            };
            let output = output.clone();
            remote.send(Command::Output(OutputArgs { output, show }));
        };
        view! {
            <li>
                <span class="label">{name.clone()}</span>
                <Select label=name options=Signal::derive(options) chosen choose/>
            </li>
        }
    };
    view! {
        <Show when=move || !names.get().is_empty()>
            <h2>"Obrazovky na strihu"</h2>
            <ul class="lines">
                <For each=move || names.get() key=Clone::clone children=row/>
            </ul>
        </Show>
    }
}
