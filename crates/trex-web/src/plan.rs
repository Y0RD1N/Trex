//! Un plan dibujado: en mapa, en lista o como una portada de periódico. Las tres vistas comparten la etapa elegida.
use std::fmt::Write;
use std::rc::Rc;

use trex_engine::chat::plan_diagram::{mermaid_plan, parse_visual_plan, VisualPlan};
use trex_engine::chat::plan_map::{plan_map, Stroke};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::JsCast;
use web_sys::{Element, Event, HtmlDetailsElement, HtmlDialogElement, HtmlElement, ResizeObserver};
use yew::prelude::*;

use crate::art;
use crate::page;

/// La misma preferencia que recordaba la página anterior.
const VIEW: &str = "trex:plan-view";

#[derive(Clone, Copy, PartialEq, Eq)]
enum View { Map, List, Paper }

impl View {
    fn usual() -> Self { match page::recall(VIEW).as_deref() { Some("list") => Self::List, Some("paper") => Self::Paper, _ => Self::Map } }
    fn name(self) -> &'static str { match self { Self::Map => "map", Self::List => "list", Self::Paper => "paper" } }
}

fn number(at: usize) -> String { format!("{:02}", at + 1) }

#[derive(Properties, PartialEq)]
pub struct BlockProps { pub source: String, pub mermaid: bool, /** El bloque como texto: siempre se puede leer, también si no se entiende. */ pub children: Html }

#[component]
pub fn PlanBlock(props: &BlockProps) -> Html {
    let plan = use_memo((props.source.clone(), props.mermaid), |(source, mermaid)| (if *mermaid { mermaid_plan(source) } else { parse_visual_plan(source) }).map(Rc::new));
    let original = use_state(|| false);
    let Some(plan) = (*plan).clone() else { return props.children.clone() };
    let ontoggle = { let original = original.clone(); move |event: Event| original.set(event.target_unchecked_into::<HtmlDetailsElement>().open()) };
    html! {
        <div class="pd-block">
            <Plan key={props.source.clone()} {plan} />
            <details class="pd-source" {ontoggle}>
                <summary>{ if props.mermaid { "Ver original Mermaid" } else { "Ver código del plan" } }</summary>
                if *original { { props.children.clone() } }
            </details>
        </div>
    }
}

#[derive(Properties, PartialEq)]
struct PlanProps { plan: Rc<VisualPlan> }

#[component]
fn Plan(PlanProps { plan }: &PlanProps) -> Html {
    let (view, active, focused, expanded) = (use_state(View::usual), use_state(|| plan.focus), use_state(|| false), use_state(|| false));
    let change = { let view = view.clone(); Callback::from(move |next: View| { view.set(next); page::remember(VIEW, next.name()); }) };
    let select = { let active = active.clone(); Callback::from(move |at| active.set(at)) };
    let focus = { let focused = focused.clone(); Callback::from(move |on| focused.set(on)) };
    let expand = { let expanded = expanded.clone(); Callback::from(move |on: bool| expanded.set(on)) };
    let panel = |expanded: bool| html! { <Panel plan={plan.clone()} view={*view} active={*active} focused={*focused} {expanded} change={change.clone()} select={select.clone()} focus={focus.clone()} expand={expand.clone()} /> };
    html! { <>{ panel(false) }if *expanded { <Enlarged title={plan.title.clone()} close={expand.reform(|()| false)}>{ panel(true) }</Enlarged> }</> }
}

/// El plan a toda la pantalla.
#[derive(Properties, PartialEq)]
struct EnlargedProps { title: String, close: Callback<()>, children: Html }

#[component]
fn Enlarged(props: &EnlargedProps) -> Html {
    let place = use_node_ref();
    { let place = place.clone(); use_effect_with((), move |()| {
        let dialog = place.cast::<HtmlDialogElement>();
        if let Some(dialog) = &dialog {
            let _ = dialog.show_modal();
            // El foco va al botón que lo cierra.
            if let Some(tool) = dialog.query_selector(".pd-tool").ok().flatten().and_then(|tool| tool.dyn_into::<HtmlElement>().ok()) { let _ = tool.focus(); }
        }
        move || if let Some(dialog) = dialog { dialog.close(); }
    }); }
    let oncancel = { let close = props.close.clone(); move |event: Event| { event.prevent_default(); close.emit(()); } };
    // Un toque fuera del panel, en el fondo, lo cierra.
    let onclick = { let (close, place) = (props.close.clone(), place.clone()); move |event: MouseEvent| if event.target().is_some_and(|target| place.get().is_some_and(|dialog| target == *dialog)) { close.emit(()); } };
    html! { <dialog ref={place} class="pd-dialog" aria-label={props.title.clone()} {oncancel} {onclick}>{ props.children.clone() }</dialog> }
}

#[derive(Properties, PartialEq)]
struct PanelProps {
    plan: Rc<VisualPlan>, view: View, active: usize, focused: bool, expanded: bool,
    change: Callback<View>, select: Callback<usize>, focus: Callback<bool>, expand: Callback<bool>,
}

#[component]
fn Panel(props: &PanelProps) -> Html {
    let PanelProps { plan, view, active, focused, expanded, change, select, focus, expand } = props;
    let (active, last) = (*active, plan.steps.len() - 1);
    let place = use_node_ref();
    let step = &plan.steps[active];
    let onward = plan.destinations(active);
    let detail = if step.detail.is_empty() { &step.caption } else { &step.detail };
    let parts = use_memo((plan.clone(), active), |(plan, active)| { let step = &plan.steps[*active]; plan.mentions(*active, if step.detail.is_empty() { &step.caption } else { &step.detail }) });
    let onkeydown = { let (select, place) = (select.clone(), place.clone()); move |event: KeyboardEvent| {
        let at = event.target_dyn_into::<Element>().and_then(|element| element.closest(".pd-step").ok().flatten()).and_then(|step| step.get_attribute("data-step")).and_then(|at| at.parse::<usize>().ok());
        let Some(at) = at.filter(|_| !event.alt_key() && !event.meta_key() && !event.ctrl_key()) else { return };
        let next = match event.key().as_str() { "ArrowRight" | "ArrowDown" => last.min(at + 1), "ArrowLeft" | "ArrowUp" => at.saturating_sub(1), "Home" => 0, "End" => last, _ => return };
        event.prevent_default();
        event.stop_propagation();
        select.emit(next);
        let stage = place.cast::<Element>().and_then(|panel| panel.query_selector(&format!("[data-step=\"{next}\"]")).ok().flatten());
        if let Some(stage) = stage.and_then(|stage| stage.dyn_into::<HtmlElement>().ok()) { let _ = stage.focus(); }
    } };
    let both = |to: usize| plan.links.iter().any(|link| link.both_ways && ((link.from == active && link.to == to) || (link.to == active && link.from == to)));
    let show_links = onward.iter().any(|(to, label)| both(*to) || !label.is_empty() || !parts.iter().any(|(_, stage)| *stage == Some(*to)));
    let tab = |one: View, mark: Html, name: &str| html! { <button type="button" aria-pressed={(*view == one).to_string()} onclick={change.reform(move |_| one)}>{ mark }{ name }</button> };
    let go = |to: usize| select.reform(move |_| to);
    html! {
        <div ref={place} class="pd-panel" role="group" aria-label={plan.title.clone()} {onkeydown}>
            <div class="pd-header">
                <span class="pd-title">{ art::icon(art::PLAN_MAP, 17) }{ &plan.title }</span>
                <div class="pd-switch" role="group" aria-label="Vista del plan">
                    { tab(View::Map, art::icon(art::PLAN_MAP, 17), "Mapa") }{ tab(View::List, art::icon(art::LINES, 17), "Lista") }{ tab(View::Paper, art::icon(art::PLAN_PAPER, 17), "Periódico") }
                </div>
                <button type="button" class="pd-tool" aria-label={if *expanded { "Cerrar vista ampliada" } else { "Ampliar el plan" }} onclick={let expanded = *expanded; expand.reform(move |_| !expanded)}>
                    { if *expanded { art::icon(art::CLOSE, 16) } else { art::icon(art::PLAN_EXPAND, 17) } }
                </button>
            </div>
            { match view {
                View::Map => html! { <Map plan={plan.clone()} {active} select={select.clone()} focused={*focused} /> },
                View::List => directory(plan, active, select),
                View::Paper => newspaper(plan, active, select),
            } }
            <div class="pd-detail" data-tone={step.color}>
                <div class="pd-reading" aria-live="polite" aria-atomic="true">
                    <div class="pd-heading"><span class="pd-number">{ number(active) }</span>{ &step.label }if !step.owner.is_empty() { <span class="pd-owner">{ &step.owner }</span> }</div>
                    if !detail.is_empty() {
                        <div class="pd-text">{ for parts.iter().map(|(text, stage)| match stage {
                            None => html! { { text } },
                            Some(stage) => html! { <button type="button" data-tone={plan.steps[*stage].color} title={format!("Ir a {}", plan.steps[*stage].label)} onclick={go(*stage)}>{ text }</button> },
                        }) }</div>
                    }
                </div>
                <div class="pd-controls">
                    if *view == View::Map {
                        <button type="button" class="pd-focus" aria-pressed={focused.to_string()} aria-label="Enfocar conexiones directas" title="Destacar las entradas y salidas de esta etapa"
                            onclick={let focused = *focused; focus.reform(move |_| !focused)}>{ art::icon(art::PLAN_FOCUS, 17) }<span>{ "Enfocar" }</span></button>
                    }
                    <button type="button" aria-label="Etapa anterior" disabled={active == 0} onclick={go(active.saturating_sub(1))}>{ art::flipped(art::CHEVRON, 16, 1.6) }</button>
                    <span>{ format!("{} / {}", active + 1, plan.steps.len()) }</span>
                    <button type="button" aria-label="Etapa siguiente" disabled={active == last} onclick={go(active + 1)}>{ art::icon(art::CHEVRON, 16) }</button>
                </div>
                if show_links && !onward.is_empty() { { destinations(plan, active, select) } }
            </div>
        </div>
    }
}

#[derive(Default)]
struct Look { style: Option<String>, paper: bool, entry: bool, compact: bool, dim: bool }

fn stage(plan: &VisualPlan, at: usize, active: usize, select: &Callback<usize>, look: Look) -> Html {
    let step = &plan.steps[at];
    let caption = if step.caption.is_empty() { &step.detail } else { &step.caption };
    html! {
        <button type="button" key={at} class="pd-step" data-step={at.to_string()} data-tone={step.color} style={look.style} data-entry={look.entry.then_some("true")} data-compact={look.compact.then_some("true")}
            data-state={look.dim.then_some("dim")} title={step.label.clone()} aria-label={format!("Etapa {}. {}", at + 1, step.label)} aria-pressed={(at == active).to_string()} onclick={select.reform(move |_| at)}>
            <span class="pd-number">{ number(at) }</span>
            { art::stage(step.icon, look.entry) }
            <span class="pd-label">{ &step.label }</span>
            if look.paper && !caption.is_empty() { <span class="pd-caption">{ caption }</span> }
        </button>
    }
}

fn newspaper(plan: &VisualPlan, active: usize, select: &Callback<usize>) -> Html {
    html! {
        <div class="pd-paper">
            <div class="pd-mast"><span>{ "El proceso" }</span><b>{ &plan.headline }</b><span>{ format!("{} etapas", plan.steps.len()) }</span></div>
            <div class="pd-columns" style={format!("--pd-count:{}", plan.steps.len().min(5))}>{ for (0..plan.steps.len()).map(|at| stage(plan, at, active, select, Look { paper: true, ..Look::default() })) }</div>
        </div>
    }
}

fn directory(plan: &VisualPlan, active: usize, select: &Callback<usize>) -> Html {
    html! { <div class="pd-map pd-directory">{ for (0..plan.steps.len()).map(|at| html! { <div key={at} class="pd-route">{ stage(plan, at, active, select, Look::default()) }{ destinations(plan, at, select) }</div> }) }</div> }
}

/// A dónde se va desde una etapa.
fn destinations(plan: &VisualPlan, at: usize, select: &Callback<usize>) -> Html {
    let ways = plan.links.iter().filter_map(|link| if link.from == at { Some((link.to, link)) } else if link.both_ways && link.to == at { Some((link.from, link)) } else { None });
    html! {
        <div class="pd-targets">{ for ways.map(|(to, link)| html! {
            <button type="button" onclick={select.reform(move |_| to)} data-tone={plan.steps[to].color}>
                if !link.label.is_empty() { <span>{ &link.label }</span> }
                if link.both_ways { <span role="img" aria-label="Ida y vuelta">{ art::icon(art::PLAN_BOTH, 14) }</span> } else { { art::icon(art::ARROW_RIGHT, 14) } }
                { format!("{} · {}", number(to), plan.steps[to].label) }
            </button>
        }) }</div>
    }
}

fn outline(path: &[Stroke]) -> String {
    let mut out = String::new();
    for stroke in path {
        let _ = match stroke {
            Stroke::Move((x, y)) => write!(out, "M{x:.1} {y:.1}"),
            Stroke::Line((x, y)) => write!(out, "L{x:.1} {y:.1}"),
            Stroke::Cubic((a, b), (c, d), (x, y)) => write!(out, "C{a:.1} {b:.1} {c:.1} {d:.1} {x:.1} {y:.1}"),
            Stroke::Quad((a, b), (x, y)) => write!(out, "Q{a:.1} {b:.1} {x:.1} {y:.1}"),
        };
    }
    out
}

#[derive(Properties, PartialEq)]
struct MapProps { plan: Rc<VisualPlan>, active: usize, select: Callback<usize>, focused: bool }

#[component]
fn Map(MapProps { plan, active, select, focused }: &MapProps) -> Html {
    let (canvas, width) = (use_node_ref(), use_state_eq(|| 0));
    { let (canvas, width) = (canvas.clone(), width.clone()); use_effect_with((), move |()| {
        let watched = canvas.cast::<Element>().map(|element| {
            width.set(element.client_width());
            let seen = element.clone();
            let changed = Closure::<dyn FnMut()>::new(move || width.set(seen.client_width()));
            let observer = ResizeObserver::new(changed.as_ref().unchecked_ref()).ok();
            if let Some(observer) = &observer { observer.observe(&element); }
            (observer, changed)
        });
        move || if let Some((Some(observer), _changed)) = watched { observer.disconnect(); }
    }); }
    let layout = use_memo((plan.clone(), *width), |(plan, width)| plan_map(plan, *width as f32));
    // Al avanzar por un plan largo se desplaza solo el mapa, nunca el chat.
    { let canvas = canvas.clone(); use_effect_with((*active, layout.clone()), move |(active, layout)| {
        let Some((canvas, card)) = canvas.cast::<Element>().zip(layout.cards.get(*active)) else { return };
        let (left, wide) = (canvas.scroll_left() as f32, canvas.client_width() as f32);
        if card.x - card.width / 2. < left || card.x + card.width / 2. > left + wide { canvas.set_scroll_left((card.x - wide / 2.) as i32); }
    }); }
    let direct = |at: usize| plan.links[at].from == *active || plan.links[at].to == *active;
    let near = |at: usize| at == *active || plan.links.iter().any(|link| (link.from == *active && link.to == at) || (link.to == *active && link.from == at));
    let state = |direct: bool| if direct { Some("direct") } else { focused.then_some("dim") };
    let tone = |back: bool| if back { "gold" } else { "mint" };
    html! {
        <div class="pd-map">
            <div class="pd-viewport" ref={canvas}>
                <div class="pd-chart" style={format!("height:{}px;width:{}px", layout.height, layout.width)}>
                    <svg class="pd-lines" width="100%" height="100%" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                        { for layout.routes.iter().enumerate().map(|(at, route)| html! {
                            <g key={at} data-state={state(direct(at))} data-tone={tone(route.back)}>
                                <path d={outline(&route.path)} stroke-dasharray={route.back.then_some("5 6")} />
                                <path fill="currentColor" stroke-width=".7" d={route.arrows.iter().map(|[a, b, c]| outline(&[Stroke::Move(*a), Stroke::Line(*b), Stroke::Line(*c)]) + "Z").collect::<String>()} />
                            </g>
                        }) }
                    </svg>
                    { for layout.routes.iter().enumerate().filter_map(|(at, route)| route.tag.as_ref().map(|tag| html! {
                        <span class="pd-link" aria-hidden="true" data-state={state(direct(at))} data-tone={tone(route.back)} style={format!("left:{}px;top:{}px;max-width:{}px", tag.x, tag.y, tag.width)}>{ &tag.label }</span>
                    })) }
                    { for layout.cards.iter().enumerate().map(|(at, card)| stage(plan, at, *active, select, Look {
                        style: Some(format!("left:{}px;top:{}px;width:{}px;height:{}px", card.x, card.y, card.width, card.height)), entry: card.entry, compact: card.compact, dim: *focused && !near(at), paper: false,
                    })) }
                </div>
            </div>
            if layout.routes.iter().any(|route| route.back) {
                <div class="pd-key"><span>{ art::icon(art::PLAN_GO, 16) }{ "Ida" }</span><span>{ art::icon(art::PLAN_BACK, 16) }{ "Retorno" }</span></div>
            }
        </div>
    }
}
