use leptos::prelude::*;
use vs_api::{Area, FalseColor, Field, Layout, SourceId, ViewId};

use super::parts::{Options, Select};
use crate::layouts::{MOST, after_divide, divide, place, with_area, with_field};
use crate::remote::Remote;

/// The colours of false colour that can be chosen.
const TYPES: [FalseColor; 4] = [
    FalseColor::Off,
    FalseColor::RedVideo,
    FalseColor::Arri,
    FalseColor::Spectrum,
];

/// The layouts of the views. A change is seen on the screens at once.
#[component]
pub fn Layouts() -> impl IntoView {
    let remote = expect_context::<Remote>();
    let view = RwSignal::new(ViewId::Multiview);
    // The area and the field in it that is being changed.
    let picked = RwSignal::new(None::<(usize, usize)>);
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
    let layout = Memo::new(move |_| remote.layout(view.get()));
    let change = Callback::new(move |new: Layout| remote.set_layout(view.get_untracked(), new));
    view! {
        <a class="row" href="#nastavenia"><span>"← Nastavenia"</span></a>
        <div class="tabs">{tabs.collect_view()}</div>
        <Sketch layout picked/>
        <Show
            when=move || picked.get().is_some()
            fallback=|| view! { <p class="hint">"Ťukni na pole, ktoré chceš zmeniť."</p> }
        >
            <Edit layout picked change/>
        </Show>
    }
}

/// The view as it is divided.
#[component]
fn Sketch(layout: Memo<Option<Layout>>, picked: RwSignal<Option<(usize, usize)>>) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let names = remote.show(vs_words::pictures);
    let name = move |id: &SourceId| {
        let known = |all: &Options| all.iter().find(|it| it.0 == *id).map(|it| it.1.clone());
        names
            .with(|all| all.as_ref().and_then(known))
            .unwrap_or_else(|| id.to_string())
    };
    let field = move |at: (usize, usize), field: &Field| {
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
        let fields = area
            .fields
            .iter()
            .enumerate()
            .map(|(m, it)| field((n, m), it));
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
fn Edit(
    layout: Memo<Option<Layout>>,
    picked: RwSignal<Option<(usize, usize)>>,
    change: Callback<Layout>,
) -> impl IntoView {
    let remote = expect_context::<Remote>();
    let options = remote.show(vs_words::pictures);
    let options = Signal::derive(move || options.get().unwrap_or_default());
    let area = Memo::new(move |_| {
        let (n, _) = picked.get()?;
        layout.with(|it| it.as_ref()?.areas.get(n).cloned())
    });
    let field = Memo::new(move |_| {
        let (_, m) = picked.get()?;
        area.with(|it| it.as_ref()?.fields.get(m).cloned())
    });
    let with = move |new: &dyn Fn(Field) -> Field| {
        let all = (
            layout.get_untracked(),
            field.get_untracked(),
            picked.get_untracked(),
        );
        if let (Some(layout), Some(field), Some((n, m))) = all {
            change.run(with_field(&layout, n, m, new(field)));
        }
    };
    let choose = move |source: Option<SourceId>| {
        with(&|field| Field {
            source: source.clone(),
            ..field
        })
    };
    let types = TYPES.map(|one| {
        let is_it = move || field.get().is_some_and(|field| field.false_color == one);
        let press = move |_| {
            with(&|field| Field {
                false_color: one,
                ..field
            })
        };
        view! {
            <button aria-pressed=move || is_it().to_string() on:click=press>
                {vs_words::false_color(one)}
            </button>
        }
    });
    let split = move |cols: u32, rows: u32| {
        let all = (
            layout.get_untracked(),
            area.get_untracked(),
            picked.get_untracked(),
        );
        if let (Some(layout), Some(area), Some((n, m))) = all {
            change.run(with_area(&layout, n, divide(&area, cols, rows)));
            picked.set(after_divide(&area, m, cols, rows).map(|m| (n, m)));
        }
    };
    let sides =
        move |label: &'static str, get: fn(&Area) -> u32, set: fn(&Area, u32) -> (u32, u32)| {
            let step = move |by: i32, does: &str, sign: &'static str| {
                let to = move || {
                    let area = area.get()?;
                    let to = get(&area).checked_add_signed(by)?;
                    (1..=MOST).contains(&to).then(|| set(&area, to))
                };
                let press = move |_| {
                    if let Some((cols, rows)) = untrack(to) {
                        split(cols, rows);
                    }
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
                    <b>{move || area.get().map(|area| get(&area))}</b>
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
                    chosen=Signal::derive(move || field.get().and_then(|field| field.source))
                    choose
                />
            </label>
            <div class="tabs" role="group" aria-label="False color">{types.collect_view()}</div>
            <ul class="lines">
                {sides("Stĺpce v tejto časti", |area| area.cols, |area, to| (to, area.rows))}
                {sides("Riadky v tejto časti", |area| area.rows, |area, to| (area.cols, to))}
            </ul>
        </section>
    }
}
