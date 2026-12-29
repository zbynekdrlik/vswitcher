use std::time::Duration;

use gloo_timers::future::sleep;
use leptos::attr::custom::custom_attribute;
use leptos::prelude::*;
use leptos::task::spawn_local;
use vs_api::{Command, NdiSetting, SourceId};
use wstack_state::page::get;

use super::luts::Luts;
use super::parts::{Select, Turn};
use crate::control;
use crate::remote::{Remote, is_done};
use crate::settings::{Form, new_output, sources};

const AGAIN: Duration = Duration::from_millis(500);

/// What is written on the screen, and what was there when it came.
#[derive(Clone, Copy)]
struct Paper {
    now: RwSignal<Form>,
    before: RwSignal<Form>,
}

#[component]
pub fn Settings() -> impl IntoView {
    // The settings as they came.
    let form = RwSignal::new(None::<Form>);
    let load = move || {
        spawn_local(async move {
            let settings = loop {
                if let Some(settings) = get("/api/v1/settings").await {
                    break settings;
                }
                sleep(AGAIN).await;
                // The screen may be gone by now.
                if form.is_disposed() {
                    return;
                }
            };
            form.try_set(Some(Form::of(&settings)));
        });
    };
    load();
    view! {
        <a class="row" href="#sceny"><span>"Scény a zdroje"</span> <b>"upraviť"</b></a>
        <a class="row" href="#rozlozenie"><span>"Rozloženie obrazov"</span> <b>"upraviť"</b></a>
        <Luts/>
        {move || match form.get() {
            Some(own) => view! { <Fields own form load/> }.into_any(),
            None => view! { <p class="wait">"Čakám na nastavenia…"</p> }.into_any(),
        }}
    }
}

#[component]
fn Fields(
    own: Form,
    /// Set again, it begins anew.
    form: RwSignal<Option<Form>>,
    #[prop(into)] load: Callback<()>,
) -> impl IntoView {
    let paper = Paper {
        now: RwSignal::new(own.clone()),
        before: RwSignal::new(own),
    };
    let remote = expect_context::<Remote>();
    let is_same = move || {
        paper
            .now
            .with(|now| paper.before.with(|before| now == before))
    };
    // Nothing can be written until the new settings are here: it would be lost with the old ones.
    let is_saving = RwSignal::new(false);
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(state) = remote.state.get_untracked() else {
            return;
        };
        let (now, before) = (paper.now.get_untracked(), paper.before.get_untracked());
        match now.changes(&before, &state) {
            Err(why) => remote.tell(why),
            Ok(new) => {
                is_saving.set(true);
                spawn_local(async move {
                    if is_done(&remote.ask(Command::Settings(Box::new(new))).await) {
                        // The alert says when they do not get to the disk.
                        remote.tell("Zmeny platia");
                        // The screen may be gone by now.
                        let _ = load.try_run(());
                    } else {
                        is_saving.try_set(false);
                    }
                });
            }
        }
    };
    // It needs no connection, and what is written next is not lost when an answer comes.
    let forget = move |_| form.set(Some(paper.before.get_untracked()));
    view! {
        <form class="settings" on:submit=save>
            <fieldset disabled=move || is_saving.get()>
                <Times paper/>
                <Recorded paper/>
                <Senders paper/>
                <OnStream paper/>
                <div class="pair save">
                    <button class="big" type="submit" disabled=is_same>"Uložiť"</button>
                    <button class="big" type="button" disabled=is_same on:click=forget>
                        "Zahodiť zmeny"
                    </button>
                </div>
            </fieldset>
        </form>
    }
}

/// A line to write on.
#[component]
fn Write(
    #[prop(into)] label: String,
    /// The label is only read out, because it is clear from what is around.
    #[prop(optional)]
    is_quiet: bool,
    /// The keyboard of a phone must not begin it with a capital letter or correct it.
    #[prop(optional)]
    is_exact: bool,
    text: String,
    #[prop(into)] write: Callback<String>,
) -> impl IntoView {
    let quiet = is_quiet.then(|| label.clone());
    // Leptos does not know its name.
    let correct = custom_attribute("autocorrect", is_exact.then_some("off"));
    let loud = (!is_quiet).then(|| view! { <span>{label}</span> });
    view! {
        <label>
            {loud}
            <input
                type="text"
                aria-label=quiet
                autocomplete="off"
                autocapitalize=is_exact.then_some("none")
                spellcheck=is_exact.then_some("false")
                prop:value=text
                on:input=move |event| write.run(event_target_value(&event))
                {..correct}
            />
        </label>
    }
}

/// The fades, the recordings and the sound.
#[component]
fn Times(paper: Paper) -> impl IntoView {
    type Part = fn(&mut Form) -> &mut String;
    let parts: [(&str, Part); 5] = [
        ("Prelínačka zdrojov (s)", |form| &mut form.fade),
        ("Prelínačka CG (s)", |form| &mut form.cg_fade),
        ("Nahrávka programu (Mb/s)", |form| &mut form.program_mbps),
        ("Nahrávka kamery (Mb/s)", |form| &mut form.camera_mbps),
        ("Oneskorenie zvuku (ms)", |form| &mut form.sound_delay_ms),
    ];
    let mut form = paper.now.get_untracked();
    let row = |(label, part): (&'static str, Part)| {
        let write = move |text| paper.now.update(|form| *part(form) = text);
        view! { <Write label text=part(&mut form).clone() write/> }
    };
    view! {
        <details>
            <summary>"Časy a kvalita"</summary>
            {parts.map(row).collect_view()}
        </details>
    }
}

/// The cameras that are recorded together with the program.
#[component]
fn Recorded(paper: Paper) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let cameras = remote.show(control::recorded);
    // Their names may change meanwhile, and the switches stay.
    let ids = Memo::new(move |_| {
        let cameras = cameras.get().unwrap_or_default();
        cameras
            .into_iter()
            .map(|camera| camera.id)
            .collect::<Vec<_>>()
    });
    let row = move |id: SourceId| {
        let name = {
            let id = id.clone();
            let is_it = move |camera: &control::Choice| camera.id == id;
            move || {
                let cameras = cameras.get().unwrap_or_default();
                cameras.into_iter().find(&is_it).map(|camera| camera.name)
            }
        };
        let is_on = {
            let id = id.clone();
            Signal::derive(move || paper.now.with(|form| form.recorded.contains(&id)))
        };
        let label = format!("{id} s programom");
        let turn = move |is_on| paper.now.update(|form| form.record(&id, is_on));
        view! { <li><span class="label">{name}</span> <Turn label is_on turn/></li> }
    };
    view! {
        <details>
            <summary>"Kamery nahrávané s programom"</summary>
            <p class="hint">"Ich nahrávka sa začne a skončí s nahrávkou programu. Zmena platí od jej ďalšieho začiatku."</p>
            <ul class="lines">
                <For each=move || ids.get() key=Clone::clone children=row/>
            </ul>
        </details>
    }
}

/// The outputs over NDI.
#[component]
fn Senders(paper: Paper) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let options = remote.show(vs_words::outputs);
    let options = Signal::derive(move || options.get().unwrap_or_default());
    let ids = Memo::new(move |_| {
        let ids = |form: &Form| form.ndi.iter().map(|it| it.id.clone()).collect::<Vec<_>>();
        paper.now.with(ids)
    });
    let row = move |id: String| {
        let get = {
            let id = id.clone();
            move |form: &Form| form.ndi.iter().find(|it| it.id == id).cloned()
        };
        let name = paper
            .now
            .with_untracked(&get)
            .map(|it| it.name)
            .unwrap_or_default();
        let chosen = Signal::derive(move || paper.now.with(&get).map(|it| it.show));
        let change = {
            let id = id.clone();
            move |change: &dyn Fn(&mut NdiSetting)| {
                paper.now.update(|form| {
                    form.ndi
                        .iter_mut()
                        .filter(|it| it.id == id)
                        .for_each(change);
                });
            }
        };
        let rename = {
            let change = change.clone();
            move |text: String| change(&|it| it.name.clone_from(&text))
        };
        let choose = move |show: Option<SourceId>| {
            if let Some(show) = show {
                change(&|it| it.show = show.clone());
            }
        };
        let remove = move |_| paper.now.update(|form| form.ndi.retain(|it| it.id != id));
        view! {
            <div class="sender">
                <Write label="Meno v sieti" is_quiet=true text=name.clone() write=rename/>
                <Select label=format!("{name}: čo ukazuje") options chosen choose/>
                <button type="button" class="small" aria-label=format!("{name}: zmazať") on:click=remove>
                    "×"
                </button>
            </div>
        }
    };
    let add = move |_| {
        paper.now.update(|form| {
            paper
                .before
                .with_untracked(|before| form.ndi.push(new_output(form, before)))
        })
    };
    view! {
        <details>
            <summary>"Výstupy cez NDI"</summary>
            <For each=move || ids.get() key=Clone::clone children=row/>
            <button type="button" class="row" on:click=add>"Pridať výstup"</button>
        </details>
    }
}

/// The picture that goes out to the people, and who says whether they see it.
#[component]
fn OnStream(paper: Paper) -> impl IntoView {
    const SOURCE: &str = "Zdroj streamu";
    let remote = expect_context::<Remote>();
    let options = remote.show(sources);
    let options = Signal::derive(move || options.get().unwrap_or_default());
    let chosen = Signal::derive(move || paper.now.with(|form| form.stream.clone()));
    let choose = move |source| paper.now.update(|form| form.stream = source);
    let text = paper.now.with_untracked(|form| form.stream_status.clone());
    let write = move |text| paper.now.update(|form| form.stream_status = text);
    view! {
        <details>
            <summary>"Stream"</summary>
            <p class="hint">
                "Pole s týmto zdrojom hovorí namiesto názvu, či sme LIVE. Vie to počítač, ktorý stream posiela, na adrese svojho stavu."
            </p>
            <label>
                <span>{SOURCE}</span>
                <Select label=SOURCE options chosen nothing="žiadny" choose/>
            </label>
            <Write label="Adresa stavu" is_exact=true text write/>
        </details>
    }
}
