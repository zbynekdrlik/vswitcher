use leptos::prelude::*;
use vs_api::{
    AREA_SPLIT, Area, Command, DivideArgs, FalseColor, FalseColorArgs, FalseColorWish, Field,
    FieldArgs, Layout, SourceId, ViewId,
};

use super::parts::{Options, Select};
use crate::changes::Changes;
use crate::layouts::{Picked, place};
use crate::remote::Remote;

/// The layouts of the views. A change is seen on the screens at once.
#[component]
pub fn Layouts() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let changes = expect_context::<Changes>();
    let view = RwSignal::new(ViewId::Multiview);
    let picked = RwSignal::new(None::<Picked>);
    let tabs = ViewId::ALL.map(|one| {
        let press = move |_| {
            view.set(one);
            picked.set(None);
        };
        view! {
            <button aria-pressed=move || (view.get() == one).to_string() on:click=press>
                {vs_words::view(one)}
            </button>
        }
    });
    let layout = Memo::new(move |_| {
        let (made, state) = (changes.views.now.read(), remote.state.read());
        let views = made.as_ref().or(state.as_deref().map(|state| &state.views));
        views?.get(&view.get()).cloned()
    });
    let field = Memo::new(move |_| {
        let picked = picked.get()?;
        let layout = layout.read();
        let (area, number) = picked.find(layout.as_ref()?)?;
        Some(Now {
            view: view.get(),
            area_number: picked.area,
            number,
            area: area.clone(),
        })
    });
    view! {
        <a class="row" href="#nastavenia"><span>"← Nastavenia"</span></a>
        <div class="tabs">{tabs.collect_view()}</div>
        <Sketch layout picked/>
        <Show
            when=move || field.with(Option::is_some)
            fallback=|| view! { <p class="hint">"Ťukni na pole, ktoré chceš zmeniť."</p> }
        >
            <Edit field/>
        </Show>
    }
}

/// The picked field as it is now, with its area.
#[derive(Clone, PartialEq)]
struct Now {
    view: ViewId,
    area_number: usize,
    number: usize,
    area: Area,
}

/// The view as it is divided.
#[component]
fn Sketch(layout: Memo<Option<Layout>>, picked: RwSignal<Option<Picked>>) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let names = remote.show(vs_words::pictures);
    let name = move |id: &SourceId| {
        let known = |all: &Options| all.iter().find(|it| it.0 == *id).map(|it| it.1.clone());
        names
            .with(|all| all.as_ref().and_then(known))
            .unwrap_or_else(|| id.to_string())
    };
    let field = move |at: Picked, field: &Field| {
        let words = field.source.as_ref().map(name);
        let label = words.clone().unwrap_or_else(|| "Prázdne pole".into());
        let is_false = field.false_color != FalseColor::Off;
        view! {
            <button
                class:false-color=is_false
                aria-label=label
                aria-pressed=move || (picked.get() == Some(at)).to_string()
                on:click=move |_| picked.set(Some(at))
            >
                {words}
            </button>
        }
    };
    let area = move |(n, whole, area): (usize, &Layout, &Area)| {
        let [x, y, width, height] = place(whole, area);
        let style = format!(
            "left:{x}%;top:{y}%;width:{width}%;height:{height}%;\
             grid-template-columns:repeat({},minmax(0,1fr));grid-template-rows:repeat({},minmax(0,1fr))",
            area.cols, area.rows
        );
        let fields = area.fields.iter().enumerate();
        let fields = fields.map(|(m, it)| field(Picked::new(n, m, area.cols), it));
        view! { <div class="area" style=style>{fields.collect_view()}</div> }
    };
    move || {
        layout.get().map(|layout| {
            let ratio = format!("aspect-ratio:{}/{}", layout.width, layout.height);
            let areas = layout.areas.iter().enumerate();
            let areas = areas.map(|(n, one)| area((n, &layout, one))).collect_view();
            view! { <div class="sketch" style=ratio>{areas}</div> }
        })
    }
}

/// What the picked field shows, and how its area is divided.
#[component]
fn Edit(field: Memo<Option<Now>>) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let changes = expect_context::<Changes>();
    let options = remote.show(vs_words::pictures);
    let options = Signal::derive(move || options.get().unwrap_or_default());
    let shown = move || {
        field
            .get()
            .and_then(|it| it.area.fields.get(it.number).cloned())
    };
    let send = move |command: &dyn Fn(Now) -> Command| {
        if let Some(now) = field.get_untracked() {
            changes.layout(command(now));
        }
    };
    let choose = move |source: Option<SourceId>| {
        send(&|now| {
            Command::Field(FieldArgs {
                view: now.view,
                area: now.area_number,
                field: now.number,
                source: source.clone(),
            })
        })
    };
    let luts = remote.show(|state| state.luts.clone());
    let one_type = move |one: FalseColor| {
        let words =
            vs_words::false_color(&one, luts.read_untracked().as_deref().unwrap_or_default());
        let one = StoredValue::new(one);
        let is_it =
            move || shown().is_some_and(|field| one.with_value(|it| field.false_color == *it));
        let press = move |_| {
            send(&|now| {
                Command::FalseColor(FalseColorArgs {
                    view: now.view,
                    area: now.area_number,
                    field: now.number,
                    false_color: FalseColorWish::Set(one.get_value()),
                })
            })
        };
        view! {
            <button aria-pressed=move || is_it().to_string() on:click=press>
                {words}
            </button>
        }
    };
    // Made anew when somebody adds or deletes a LUT.
    let types = move || {
        let luts = luts.read();
        let all = FalseColor::all(luts.as_deref().unwrap_or_default());
        all.map(one_type).collect_view()
    };
    let sides = move |label: &'static str, side: fn(&mut Area) -> &mut u32| {
        let get = move || Some(*side(&mut field.get()?.area));
        let step = move |by: i32, does: &str, sign: &'static str| {
            let to = move || {
                let to = get()?.checked_add_signed(by)?;
                AREA_SPLIT.contains(&to).then_some(to)
            };
            let press = move |_| {
                let Some(to) = untrack(to) else { return };
                send(&|mut now| {
                    *side(&mut now.area) = to;
                    Command::Divide(DivideArgs {
                        view: now.view,
                        area: now.area_number,
                        cols: now.area.cols,
                        rows: now.area.rows,
                    })
                });
            };
            view! {
                <button
                    class="small"
                    aria-label=format!("{label}: {does}")
                    disabled=move || to().is_none()
                    on:click=press
                >
                    {sign}
                </button>
            }
        };
        view! {
            <li>
                <span class="label">{label}</span>
                {step(-1, "menej", "−")}
                <b>{get}</b>
                {step(1, "viac", "+")}
            </li>
        }
    };
    view! {
        <section class="edit">
            <label>
                <span>"V poli je"</span>
                <Select
                    label="V poli je"
                    options
                    nothing="nič"
                    chosen=Signal::derive(move || shown().and_then(|field| field.source))
                    choose
                />
            </label>
            <div class="tabs" role="group" aria-label="False color">{types}</div>
            <ul class="lines">
                {sides("Stĺpce v tejto časti", |area| &mut area.cols)}
                {sides("Riadky v tejto časti", |area| &mut area.rows)}
            </ul>
        </section>
    }
}
