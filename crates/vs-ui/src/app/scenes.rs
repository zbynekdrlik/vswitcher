use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::attr::custom::custom_attribute;
use leptos::prelude::*;
use leptos::task::spawn_local;
use vs_api::{
    AddSceneItemArgs, Command, DeleteSceneArgs, DeleteSceneItemArgs, DeleteSourceArgs, MAX_LAYERS,
    SceneArgs, SceneItem, SceneItemArgs, SourceArgs, SourceChange, SourceId, SourceKind, Step,
    Switch,
};
use web_sys::HtmlInputElement;

use super::parts::{Options, Turn};
use crate::remote::Remote;
use crate::scenes::{self, Item, Part, Place, Row, Scenes};

/// How long the question before something is deleted stays.
const SURE: Duration = Duration::from_secs(5);

/// The scenes as they are, with what was just changed here.
fn now(remote: Remote) -> Memo<Option<Scenes>> {
    Memo::new(move |_| {
        let made = remote.scenes.now.get();
        made.or_else(|| Some(remote.state.read().as_ref()?.scenes.clone()))
    })
}

/// The scenes with the sources in them, and all sources. Every change is in use at once.
#[component]
pub fn ScenesAndSources() -> impl IntoView {
    let is_sources = RwSignal::new(false);
    let tab = move |sources: bool, label: &'static str| {
        view! {
            <button
                aria-pressed=move || (is_sources.get() == sources).to_string()
                on:click=move |_| is_sources.set(sources)
            >
                {label}
            </button>
        }
    };
    view! {
        <a class="row" href="#nastavenia"><span>"← Nastavenia"</span></a>
        <div class="tabs">{tab(false, "Scény")} {tab(true, "Všetky zdroje")}</div>
        <Show when=move || is_sources.get() fallback=|| view! { <AllScenes/> }>
            <AllSources/>
        </Show>
    }
}

#[component]
fn AllScenes() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let all = now(remote);
    let rows = Memo::new(move |_| {
        let (state, all) = (remote.state.read(), all.read());
        let both = state.as_deref().zip(all.as_ref());
        both.map(|(state, all)| scenes::list(state, all))
            .unwrap_or_default()
    });
    let picked = RwSignal::new(None::<SourceId>);
    // At first the one in program. It stays when somebody cuts, until another one is picked or it is deleted.
    let scene = Memo::new(move |before: Option<&Option<SourceId>>| {
        let (rows, picked) = (rows.read(), picked.get());
        scenes::open(&rows, picked.as_ref(), before.and_then(Option::as_ref))
    });
    let ids = Memo::new(move |_| {
        rows.read()
            .iter()
            .map(|row| row.id.clone())
            .collect::<Vec<_>>()
    });
    let button = move |id: SourceId| {
        let row = {
            let id = id.clone();
            Memo::new(move |_| rows.read().iter().find(|row| row.id == id).cloned())
        };
        let is_picked = {
            let id = id.clone();
            move || scene.read().as_ref() == Some(&id)
        };
        let place = move || row.get().and_then(|row| row.place);
        view! {
            <button
                class:in-program=move || place() == Some(Place::Program)
                class:in-preview=move || place() == Some(Place::Preview)
                aria-pressed=move || is_picked().to_string()
                on:click=move |_| picked.set(Some(id.clone()))
            >
                <span>{move || row.get().map(|row| row.name)}</span>
                <small>{move || row.get().map(|row| row.count)}</small>
            </button>
        }
    };
    let add = move |_| {
        let Some(state) = remote.state.get_untracked() else {
            return;
        };
        add_scene(remote, picked, scenes::new_scene(&state));
    };
    view! {
        <div class="two">
            <div class="scenes" role="group" aria-label="Scény">
                <For each=move || ids.get() key=Clone::clone children=button/>
                <button on:click=add>"+ Nová scéna"</button>
            </div>
            // Made anew for another scene, so nothing of the last one stays open.
            {move || scene.get().map(|id| view! { <OneScene id all rows picked/> })}
        </div>
    }
}

/// It is picked when it is there.
fn add_scene(remote: Remote, picked: RwSignal<Option<SourceId>>, new: SceneArgs) {
    spawn_local(async move {
        let id = new.scene.clone();
        if remote.ask(Command::Scene(new)).await {
            // The screen may be gone by now.
            picked.try_set(Some(id));
        }
    });
}

#[component]
fn OneScene(
    id: SourceId,
    all: Memo<Option<Scenes>>,
    rows: Memo<Vec<Row>>,
    picked: RwSignal<Option<SourceId>>,
) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let is_cg = id.as_str() == SourceId::CG;
    let id = StoredValue::new(id);
    let stored = Memo::new(move |_| {
        let all = all.read();
        let items = all.as_ref().and_then(|all| all.get(&id.get_value()));
        items.cloned().unwrap_or_default()
    });
    let items = Memo::new(move |_| {
        let state = remote.state.read();
        let state = state.as_deref();
        state.map_or_else(Vec::new, |state| scenes::items(state, &stored.read()))
    });
    let place = move || {
        let rows = rows.read();
        let row = rows.iter().find(|row| row.id == id.get_value());
        match row.and_then(|row| row.place)? {
            Place::Program => Some(view! { <span class="tag in-program">"v programe"</span> }),
            Place::Preview => Some(view! { <span class="tag in-preview">"v náhľade"</span> }),
        }
    };
    let title = match is_cg {
        true => view! { <h2>"CG"</h2> }.into_any(),
        false => {
            view! { <Written id=id.get_value() part=Part::Name label="Názov scény"/> }.into_any()
        }
    };
    let copy = move |_| {
        if let Some(state) = remote.state.get_untracked() {
            let new = scenes::copy(&state, &id.get_value(), &stored.get_untracked());
            add_scene(remote, picked, new);
        }
    };
    let is_deletable = remote.show(move |state| scenes::is_scene_deletable(state, &id.get_value()));
    let delete = move |()| {
        let scene = id.get_value();
        remote.send(Command::DeleteScene(DeleteSceneArgs { scene }));
    };
    let ids = Memo::new(move |_| {
        items
            .read()
            .iter()
            .map(|it| it.id.clone())
            .collect::<Vec<_>>()
    });
    let line = move |source: SourceId| view! { <Line scene=id.get_value() source items/> };
    let outputs = remote.show(move |state| scenes::sent(state, &id.get_value()));
    let sent = move || {
        let names = outputs.get().filter(|names| !names.is_empty())?;
        let names = names.join(", ");
        let text = format!("Ukazuje ju výstup cez NDI: {names}. Dovtedy sa nedá zmazať.");
        Some(view! { <p class="hint">{text}</p> })
    };
    let hint = match is_cg {
        true => {
            "Čo leží cez program, keď je zapnuté. Zapína sa to s prelínačkou. Hore je to, čo leží navrchu."
        }
        false => "Hore je to, čo leží navrchu. Každá zmena platí hneď.",
    };
    view! {
        <section class="scene edit">
            <div class="title">{title} {place}</div>
            <p class="hint">{hint}</p>
            <ul>
                <For each=move || ids.get() key=Clone::clone children=line/>
            </ul>
            <Show when=move || items.read().is_empty()>
                <p class="hint">"Scéna je prázdna, v programe by bola čierna."</p>
            </Show>
            <Add scene=id.get_value() stored/>
            <Show when=move || !is_cg>
                <div class="pair">
                    <button on:click=copy>"Kopírovať scénu"</button>
                    <Delete
                        label="Zmazať scénu"
                        is_possible=Signal::derive(move || is_deletable.get() == Some(true))
                        delete
                    />
                </div>
                {sent}
            </Show>
        </section>
    }
}

/// A source in a scene.
#[component]
fn Line(scene: SourceId, source: SourceId, items: Memo<Vec<Item>>) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let is_open = RwSignal::new(false);
    let item = {
        let source = source.clone();
        Memo::new(move |_| items.read().iter().find(|it| it.id == source).cloned())
    };
    let name = move || item.get().map(|item| item.name).unwrap_or_default();
    let change = {
        let (scene, source) = (scene.clone(), source.clone());
        move |on, step| {
            remote.change_scene(Command::SceneItem(SceneItemArgs {
                scene: scene.clone(),
                source: source.clone(),
                on,
                step,
            }));
        }
    };
    let step = |to: Step, sign: &'static str, does: &'static str| {
        let (source, change) = (source.clone(), change.clone());
        let is_last = Memo::new(move |_| {
            let items = items.read();
            let end = match to {
                Step::Up => items.first(),
                Step::Down => items.last(),
            };
            end.is_none_or(|item| item.id == source)
        });
        view! {
            <button
                class="small"
                aria-label=move || format!("{}: {does}", name())
                disabled=move || is_last.get()
                on:click=move |_| change(None, Some(to))
            >
                {sign}
            </button>
        }
    };
    let steps = (
        step(Step::Up, "▲", "vyššie"),
        step(Step::Down, "▼", "nižšie"),
    );
    let is_on = Signal::derive(move || item.get().is_some_and(|item| item.is_on));
    let turn = move |on| change(Some(Switch::Set(on)), None);
    let remove = {
        let source = source.clone();
        move |_| {
            remote.change_scene(Command::DeleteSceneItem(DeleteSceneItemArgs {
                scene: scene.clone(),
                source: source.clone(),
            }));
        }
    };
    view! {
        <li class:is-off=move || !is_on.get()>
            <div class="line">
                <span class="steps">{steps}</span>
                <button
                    class="name"
                    aria-expanded=move || is_open.get().to_string()
                    on:click=move |_| is_open.update(|it| *it = !*it)
                >
                    <b>{name}</b>
                    <small>
                        {move || item.get().map(|item| item.kind)}
                        {move || if is_open.get() { " · zavrieť" } else { " · upraviť" }}
                    </small>
                </button>
                <Turn label=Signal::derive(name) is_on turn/>
                <button
                    class="small"
                    aria-label=move || format!("{}: odobrať zo scény", name())
                    on:click=remove
                >
                    "×"
                </button>
            </div>
            <Show when=move || is_open.get()>
                <Fields id=source.clone()/>
            </Show>
        </li>
    }
}

/// What can be changed of a source, wherever it is seen.
#[component]
fn Fields(id: SourceId) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let of = {
        let id = id.clone();
        move || {
            remote
                .state
                .with_untracked(|state| scenes::kind_of(state.as_deref()?, &id))
        }
    };
    let part = |part, label| view! { <Written id=id.clone() part label/> };
    let more = match of() {
        Some(SourceKind::Page) => (
            part(Part::Address, "Adresa stránky"),
            part(Part::Zoom, "Veľkosť v %"),
        )
            .into_any(),
        Some(SourceKind::Ndi) => (
            part(Part::Address, "Meno NDI zdroja"),
            view! { <Transparency id=id.clone()/> },
        )
            .into_any(),
        Some(SourceKind::Camera) => part(Part::Zoom, "Zväčšenie v %").into_any(),
        _ => {
            let text = "Čo v CG leží, sa mení v scéne CG. Tu je miesto, kde v tejto scéne leží.";
            return view! { <p class="hint">{text}</p> }.into_any();
        }
    };
    view! { <div class="fields">{part(Part::Name, "Názov")} {more}</div> }.into_any()
}

/// A line to write on. It is in use when the operator leaves it or presses Enter.
#[component]
fn Written(id: SourceId, part: Part, label: &'static str) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let text = {
        let id = id.clone();
        remote.show(move |state| scenes::text(state, &id, part))
    };
    let write = move |event| {
        let input: HtmlInputElement = event_target(&event);
        let Some(state) = remote.state.get_untracked() else {
            return;
        };
        let back = move |input: HtmlInputElement| {
            // The screen may be gone by now.
            let old = text.try_get_untracked().flatten();
            input.set_value(&old.unwrap_or_default());
        };
        match scenes::written(&state, &id, part, &input.value()) {
            Ok(new) => spawn_local(async move {
                if !remote.ask(Command::Source(new)).await {
                    back(input);
                }
            }),
            Err(why) => {
                remote.tell(why);
                back(input);
            }
        }
    };
    // The keyboard of a phone must not begin an address with a capital letter or correct it.
    let is_exact = part != Part::Name;
    // Leptos does not know its name.
    let correct = custom_attribute("autocorrect", is_exact.then_some("off"));
    view! {
        <label>
            <span>{label}</span>
            <input
                type="text"
                autocomplete="off"
                autocapitalize=is_exact.then_some("none")
                spellcheck=is_exact.then_some("false")
                on:change=write
                prop:value=move || text.get().unwrap_or_default()
                {..correct}
            />
        </label>
    }
}

/// Whether the camera is seen where an NDI source covers nothing.
#[component]
fn Transparency(id: SourceId) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let now = {
        let id = id.clone();
        remote.show(move |state| {
            let source = state.sources.iter().find(|source| source.id == id);
            source.and_then(|source| source.transparent)
        })
    };
    let is_on = Signal::derive(move || now.get().flatten() == Some(true));
    let turn = move |is_on| {
        remote.send(Command::Source(SourceArgs {
            source: id.clone(),
            change: SourceChange {
                transparent: Some(is_on),
                ..SourceChange::default()
            },
        }));
    };
    view! {
        <div class="switch">
            <span>"Priehľadnosť"</span>
            <Turn label="Priehľadnosť" is_on turn/>
        </div>
    }
}

/// Puts another source over the others in a scene, also one that is not there yet.
#[component]
fn Add(scene: SourceId, stored: Memo<Vec<SceneItem>>) -> impl IntoView {
    const NEW: [(&str, &str, SourceKind); 2] = [
        ("+page", "Nová stránka…", SourceKind::Page),
        ("+ndi", "Nový NDI zdroj…", SourceKind::Ndi),
    ];
    let remote = expect_context::<Remote>();
    let scene = StoredValue::new(scene);
    let options = Memo::new(move |_| {
        let state = remote.state.read();
        let state = state.as_deref();
        let free = |state| scenes::free(state, &scene.get_value(), &stored.read());
        let mut all: Options = state.map_or_else(Vec::new, free);
        all.extend(NEW.map(|(id, name, _)| (id.into(), name.into())));
        all
    });
    let is_full = Memo::new(move |_| {
        let state = remote.state.read();
        let is_full = |state| scenes::is_full(state, &scene.get_value(), &stored.read());
        state.as_deref().is_some_and(is_full)
    });
    let select = NodeRef::<leptos::html::Select>::new();
    let add = move |_| {
        let value = select.get_untracked().map(|it| it.value());
        let (Some(value), Some(state)) = (value, remote.state.get_untracked()) else {
            return;
        };
        let put_in = move |source: SourceId| {
            Command::AddSceneItem(AddSceneItemArgs {
                scene: scene.get_value(),
                source,
                on: None,
            })
        };
        match NEW.iter().find(|(id, ..)| *id == value) {
            None => remote.change_scene(put_in(SourceId::new(value))),
            Some((_, _, kind)) => {
                let new = scenes::new_source(&state, *kind);
                let source = new.source.clone();
                let put_in = put_in(source.clone());
                spawn_local(async move {
                    // When there is no room in the scene, nothing is left behind.
                    if remote.ask(Command::Source(new)).await && !remote.ask(put_in).await {
                        remote.send(Command::DeleteSource(DeleteSourceArgs { source }));
                    }
                });
            }
        }
    };
    let option = |(id, name): (SourceId, String)| {
        view! { <option value=id.to_string()>{name}</option> }
    };
    view! {
        <div class="add">
            <select node_ref=select aria-label="Zdroj, ktorý sa pridá">
                {move || options.get().into_iter().map(option).collect_view()}
            </select>
            <button class="big" on:click=add>"Pridať"</button>
        </div>
        <Show when=move || is_full.get()>
            <p class="hint">{format!("Cez seba leží najviac {MAX_LAYERS} stránok a NDI zdrojov aj s tými z CG. Pridať sa dá ešte kamera.")}</p>
        </Show>
    }
}

/// It asks once more before it deletes.
#[component]
fn Delete(
    label: &'static str,
    /// What is read out, when it is not clear from the label.
    #[prop(optional, into)]
    name: Option<Signal<String>>,
    #[prop(into)] is_possible: Signal<bool>,
    #[prop(into)] delete: Callback<()>,
) -> impl IntoView {
    let is_asked = RwSignal::new(false);
    let press = move |_| {
        if is_asked.get_untracked() {
            is_asked.set(false);
            delete.run(());
            return;
        }
        is_asked.set(true);
        spawn_local(async move {
            sleep(SURE).await;
            is_asked.try_set(false);
        });
    };
    let words = move || {
        if is_asked.get() {
            "Naozaj zmazať?"
        } else {
            label
        }
    };
    view! {
        <button
            class:sure=is_asked
            aria-label=move || name.map(|name| format!("{}: {}", name.get(), words()))
            disabled=move || !is_possible.get()
            on:click=press
        >
            {words}
        </button>
    }
}

/// All sources: where they are used, and what can be changed of them.
#[component]
fn AllSources() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let ids = remote.show(|state| {
        let own = |kind| !matches!(kind, SourceKind::Composition | SourceKind::Unknown);
        let sources = state.sources.iter().filter(|source| own(source.kind));
        sources.map(|source| source.id.clone()).collect::<Vec<_>>()
    });
    view! {
        <p class="hint">"Zdroj môže byť vo viacerých scénach. Zmazať sa dá ten, ktorý nie je v žiadnej inej ani v programe, v náhľade alebo vo výstupe cez NDI."</p>
        <ul class="scene edit">
            <For
                each=move || ids.get().unwrap_or_default()
                key=Clone::clone
                children=|id| view! { <OneSource id/> }
            />
        </ul>
        <div class="pair">
            <New kind=SourceKind::Page label="+ Nová stránka"/>
            <New kind=SourceKind::Ndi label="+ Nový NDI zdroj"/>
        </div>
    }
}

#[component]
fn New(kind: SourceKind, label: &'static str) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let add = move |_| {
        if let Some(state) = remote.state.get_untracked() {
            remote.send(Command::Source(scenes::new_source(&state, kind)));
        }
    };
    view! { <button on:click=add>{label}</button> }
}

#[component]
fn OneSource(id: SourceId) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let is_open = RwSignal::new(false);
    let show = |what: fn(&vs_api::State, &SourceId) -> String| {
        let id = id.clone();
        let text = remote.show(move |state| what(state, &id));
        Signal::derive(move || text.get().unwrap_or_default())
    };
    let name = show(vs_words::picture);
    let about = show(scenes::about);
    let is_without_scene = {
        let id = id.clone();
        remote.show(move |state| scenes::is_without_scene(state, &id))
    };
    let own_scene = {
        let id = StoredValue::new(id.clone());
        move |_| remote.send(Command::Scene(scenes::own_scene(&id.get_value())))
    };
    let is_deletable = {
        let id = id.clone();
        remote.show(move |state| scenes::is_deletable(state, &id))
    };
    let is_camera = {
        let id = id.clone();
        remote.show(move |state| scenes::kind_of(state, &id) == Some(SourceKind::Camera))
    };
    let delete = {
        let source = id.clone();
        Callback::new(move |()| {
            let source = source.clone();
            remote.send(Command::DeleteSource(DeleteSourceArgs { source }));
        })
    };
    view! {
        <li>
            <div class="line of-source">
                <button
                    class="name"
                    aria-expanded=move || is_open.get().to_string()
                    on:click=move |_| is_open.update(|it| *it = !*it)
                >
                    <b>{name}</b>
                    <small>{about}{move || if is_open.get() { " · zavrieť" } else { " · upraviť" }}</small>
                </button>
                <Show when=move || is_camera.get() == Some(false)>
                    <Delete
                        label="Zmazať"
                        name
                        is_possible=Signal::derive(move || is_deletable.get() == Some(true))
                        delete
                    />
                </Show>
            </div>
            <Show when=move || is_open.get()>
                <Fields id=id.clone()/>
                <Show when=move || is_without_scene.get() == Some(true)>
                    <button class="wide" on:click=own_scene>"Urobiť z neho aj scénu"</button>
                </Show>
            </Show>
        </li>
    }
}
