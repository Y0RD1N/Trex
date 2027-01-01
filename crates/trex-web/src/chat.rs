//! Un chat en vivo.
use std::collections::HashSet;
use std::rc::Rc;

use gloo_events::EventListener;
use trex_engine::chat::remote::{RemoteDetail, RemoteItem, RemotePending, RemoteSession};
use trex_engine::chat::{ToolStatus, Tone};
use trex_engine::session::Provider;
use web_sys::Element;
use yew::platform::spawn_local;
use yew::prelude::*;

use crate::art;
use crate::client::{Action, Client};
use crate::composer::Composer;
use crate::markdown::Markdown;
use crate::page;
use crate::sessions::{use_now, ProjectIcon};
use crate::sheets::Sheet;

/// Desde dónde se dan las órdenes a un chat. Si una falla, se enseña por qué.
#[derive(Clone, PartialEq)]
pub struct Desk { pub client: Client, pub session: AttrValue, pub toast: Callback<String> }

impl Desk {
    pub async fn run(&self, action: Action) -> bool {
        match self.client.command(&self.session, action).await { Ok(()) => true, Err(reason) => { self.toast.emit(reason); false } }
    }
}

pub fn duration(ms: u64) -> String {
    let seconds = (ms + 500) / 1000;
    let minutes = seconds / 60;
    if seconds < 60 { format!("{seconds} s") } else if minutes < 60 { format!("{minutes} m {} s", seconds % 60) } else { format!("{} h {} m", minutes / 60, minutes % 60) }
}

#[derive(Properties, PartialEq)]
pub struct Props { pub session: Option<RemoteSession>, pub detail: Option<Rc<RemoteDetail>>, pub desk: Desk, pub back: Callback<MouseEvent> }

#[component]
pub fn Chat(Props { session, detail, desk, back }: &Props) -> Html {
    let (thread, closed) = (use_node_ref(), use_state(|| None::<String>));
    // Mientras se esté al final, lo nuevo se ve sin tocar nada.
    let stuck = use_mut_ref(|| true);
    let keep = { let (thread, stuck) = (thread.clone(), stuck.clone()); move || if let Some(thread) = thread.cast::<Element>().filter(|_| *stuck.borrow()) { thread.set_scroll_top(thread.scroll_height()); } };
    { let keep = keep.clone(); use_effect_with(detail.clone(), move |_| keep()); }
    // Con el teclado abierto el hilo encoge: se mantiene pegado al final.
    use_effect_with((), move |()| { let ear = page::window().visual_viewport().map(|view| EventListener::new(&view, "resize", move |_| keep())); move || drop(ear) });
    let onscroll = { let thread = thread.clone(); move |_: Event| if let Some(thread) = thread.cast::<Element>() { *stuck.borrow_mut() = thread.scroll_height() - thread.scroll_top() - thread.client_height() < 80; } };
    let stop = { let desk = desk.clone(); move |_: MouseEvent| { let desk = desk.clone(); spawn_local(async move { desk.run(Action::Interrupt).await; }); } };
    let pending = detail.as_ref().and_then(|detail| detail.pending.as_ref());
    let asked = pending.map(item_of);
    let open = asked.is_some() && asked != closed.as_deref();
    html! {
        <div class="r-screen">
            <header class="r-chat-head">
                <div class="r-chat-top">
                    <button type="button" class="r-back" aria-label="Volver a las sesiones" onclick={back.clone()}>{ art::flipped(art::CHEVRON, 24, 2.) }</button>
                    <div class="r-who"><b>{ session.as_ref().map_or("Sesión", |session| session.title.as_str()) }</b>
                        <span>if let Some(session) = session {
                            <ProjectIcon id={session.project.id.clone()} size={13} />
                            { format!("{} · {}{}", session.project.name, session.agent, session.model.as_ref().map(|model| format!(" · {model}")).unwrap_or_default()) }
                        } else { { "cargando…" } }</span>
                    </div>
                    if detail.as_ref().is_some_and(|detail| detail.running) { <button type="button" class="r-stop" onclick={stop}>{ art::icon(art::STOP, 13) }{ "Detener" }</button> }
                </div>
                if let Some(detail) = detail.as_ref().filter(|detail| detail.tasks.total > 0) { { tasks(detail) } }
            </header>
            <div class="r-thread" ref={thread} {onscroll}>
                if let Some(detail) = detail {
                    if detail.dormant { <div class="r-notice is-info">{ "Esta sesión aún no se abrió en el PC desde que arrancó trex: su historial no está cargado. Lo que envíes desde aquí la reanuda." }</div> }
                    if detail.hidden > 0 { <div class="r-turn">{ format!("{} mensajes anteriores en el PC", detail.hidden) }</div> }
                    { items(&detail.items) }
                    if detail.running { <Working since={detail.turn_started_at} /> }
                } else { <div class="r-empty">{ art::loader(20) }</div> }
                if let Some(pending) = pending.filter(|_| !open) {
                    <button type="button" class="r-pending-bar" onclick={let closed = closed.clone(); move |_| closed.set(None)}>{ match pending {
                        RemotePending::Question { .. } => html! { <>{ art::icon(art::QUESTION, 15) }{ "Te hace una pregunta · ver" }</> },
                        RemotePending::Plan { .. } => html! { <>{ art::icon(art::MAP, 15) }{ "Propone un plan · ver" }</> },
                        RemotePending::Permission { .. } => html! { <>{ art::icon(art::ALERT, 15) }{ "Pide permiso · ver" }</> },
                    } }</button>
                }
            </div>
            if let Some(detail) = detail { <Composer key={detail.id.clone()} desk={desk.clone()} detail={detail.clone()} /> }
            if let Some(pending) = pending.filter(|_| open) {
                <Sheet key={item_of(pending).to_string()} agent={session.as_ref().map_or("El agente", |session| speaker(session.provider))} pending={pending.clone()} desk={desk.clone()}
                    close={let item = item_of(pending).to_string(); move |_| closed.set(Some(item.clone()))} />
            }
        </div>
    }
}

/// Quién pregunta, como se le conoce.
fn speaker(provider: Provider) -> &'static str {
    match provider { Provider::Claude => "Claude", Provider::Codex => "Codex", Provider::Antigravity => "Antigravity", Provider::Trex => "Trex" }
}

fn item_of(pending: &RemotePending) -> &str { match pending { RemotePending::Permission { item, .. } | RemotePending::Question { item, .. } | RemotePending::Plan { item, .. } => item } }

/// Las tareas, en como mucho 24 tramos.
fn tasks(detail: &RemoteDetail) -> Html {
    let tasks = &detail.tasks;
    let parts = tasks.total.min(24);
    let name = tasks.current.as_deref().unwrap_or(if tasks.done == tasks.total { "Tareas completadas" } else { "Tareas" });
    html! {
        <div class="r-tasks">
            <div class="r-tasks-h"><b>{ name }</b><span>{ format!("{}/{}", tasks.done, tasks.total) }</span></div>
            <div class="r-seglist" style={format!("grid-template-columns:repeat({parts},1fr)")}>{ for (0..parts).map(|at| {
                let at = at * tasks.total / parts;
                html! { <i class={if at < tasks.done { Some("is-done") } else { (at == tasks.done && tasks.current.is_some()).then_some("is-active") }} /> }
            }) }</div>
        </div>
    }
}

/// El hilo. Las herramientas seguidas van en un solo árbol: «├─ ✓ Leyó …».
fn items(items: &[RemoteItem]) -> Html {
    let is_tool = |item: &RemoteItem| matches!(item, RemoteItem::Tool { .. });
    let mut used = HashSet::new();
    // Dos elementos con el mismo nombre no pueden dejar la página sin dibujar.
    let mut unique = |id: &str, at: usize| if used.insert(id.to_string()) { id.to_string() } else { format!("{id}·{at}") };
    let blocks = items.chunk_by(|a, b| is_tool(a) && is_tool(b)).enumerate().map(|(at, block)| {
        let (RemoteItem::User { id, .. } | RemoteItem::Text { id, .. } | RemoteItem::Tool { id, .. } | RemoteItem::Notice { id, .. } | RemoteItem::Turn { id, .. }) = &block[0];
        let key = unique(id, at);
        match &block[0] {
            RemoteItem::Text { text, .. } => html! { <div {key} class="r-ai"><Markdown text={text.clone()} /></div> },
            RemoteItem::User { text, images, files, .. } => html! {
                <div {key} class="r-me">
                    <span class="r-me-mark" aria-hidden="true">{ art::bold(art::CHEVRON, 13, 2.) }</span>
                    if !text.is_empty() { <span class="r-me-text">{ text }</span> }
                    if *images > 0 || !files.is_empty() {
                        <span class="r-me-files">
                            if *images > 0 { <span class="r-file-tag">{ art::icon(art::IMAGE, 15) }{ format!("{images} {}", if *images == 1 { "imagen" } else { "imágenes" }) }</span> }
                            { for files.iter().map(|name| html! { <span class="r-file-tag">{ art::icon(art::FILE, 15) }{ name }</span> }) }
                        </span>
                    }
                </div>
            },
            RemoteItem::Notice { tone, text, .. } => html! { <div {key} class={classes!("r-notice", match tone { Tone::Info => "is-info", Tone::Warn => "is-warn", Tone::Error => "is-error" })}>{ text }</div> },
            RemoteItem::Turn { duration_ms, .. } => html! { <div {key} class="r-turn">{ format!("respuesta en {}", duration(*duration_ms)) }</div> },
            RemoteItem::Tool { .. } => html! { <div {key} class="r-tree">{ for block.iter().enumerate().map(|(at, tool)| row(tool, at + 1 == block.len())) }</div> },
        }
    });
    blocks.collect()
}

fn row(tool: &RemoteItem, last: bool) -> Html {
    let RemoteItem::Tool { verb, target, status, added, removed, .. } = tool else { return Html::default() };
    html! {
        <div class="r-tree-row">
            <span class="r-tree-branch">{ if last { "└─" } else { "├─" } }</span>
            { match status {
                ToolStatus::Running => art::loader(12),
                ToolStatus::Error => html! { <span class="r-tree-err">{ art::bold(art::CLOSE, 12, 2.) }</span> },
                ToolStatus::Done => html! { <span class="r-tree-ok">{ art::bold(art::CHECK, 13, 2.) }</span> },
            } }
            <span class="r-tree-text">{ format!("{verb} {target}") }</span>
            { changes(*added, *removed) }
        </div>
    }
}

/// Las líneas que pone y quita un cambio.
pub fn changes(added: usize, removed: usize) -> Html {
    if added + removed == 0 { return Html::default(); }
    html! { <span class="r-diff"><span class="is-add">{ format!("+{added}") }</span>{ " " }<span class="is-del">{ format!("−{removed}") }</span></span> }
}

#[derive(Properties, PartialEq)]
struct WorkingProps { since: Option<u64> }

#[component]
fn Working(WorkingProps { since }: &WorkingProps) -> Html {
    let now = use_now(1000);
    html! { <div class="r-working">{ art::loader(14) }{ "trabajando" }if let Some(since) = since { { format!(" · {}", duration(now.saturating_sub(*since))) } }</div> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_short() {
        assert_eq!([duration(400), duration(59_400), duration(61_000), duration(3_700_000)], ["0 s", "59 s", "1 m 1 s", "1 h 1 m"]);
    }
}
