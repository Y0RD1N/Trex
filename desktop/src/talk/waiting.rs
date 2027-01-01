//! Lo que espera encima de la caja: los mensajes en cola y las terminales que el asistente dejó en marcha. Cada cosa es una
//! pestaña que abre su panel, y solo ocupa sitio cuando hay algo que contar.
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::state::ChatItem;
use trex_engine::chat::terminals::{AgentTerminal, TerminalState, TerminalStatus};
use trex_engine::queue::{QueueSnapshot, QueuedDelivery, QueuedMessage};
use trex_engine::requests::{ProjectRequest, ProjectRequestKind, ProjectRequestStatus};
use trex_engine::room::RoomRole;
use trex_engine::session::Provider;

use super::crew::{Crew, Room, Team};
use super::errands::{progress, visit, Errands};
use super::items::plain;
use super::media::Media;
use crate::chat::Chat;
use crate::clock::now;
use crate::home::emblem;
use crate::look::{icon, Look, MONO};
use crate::nav;
use crate::ui::{Pressable, button, chevron, icon_button, off, option, press, scratch, shadow, tip, tip_closed, u, Kind, Opener};

/// Cada cuánto se pide lo que escribe una terminal en marcha con su panel abierto.
const READ: Duration = Duration::from_millis(1500);

/// Cuánto se ve que un mensaje llegó.
const RECEIVED: Duration = Duration::from_millis(2300);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel { Lead, Asked, Incoming, Queue, Terminals }

/// En qué punto está un mensaje de la cola. `Kept`: ya no está, pero se estaba cambiando y su texto no se pierde.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Place { Reading, Pending, Sent(String), Kept }

struct Edit { message: QueuedMessage, field: Entity<TextareaState>, conflict: Option<&'static str> }

/// Una terminal y de quién es: del chat o de un miembro del grupo.
struct Line { owner: Option<(String, String)>, terminal: AgentTerminal }

impl Line { fn key(&self) -> String { format!("{}/{}", self.owner.as_ref().map_or("", |(id, _)| id), self.terminal.id) } }

pub struct Waiting {
    chat: Entity<Chat>,
    panel: Option<Panel>,
    edits: Vec<Edit>,
    /// Lo que está en camino, con su nombre, y lo que falló.
    busy: HashMap<String, &'static str>,
    errors: HashMap<String, SharedString>,
    details: bool,
    chosen: Option<String>,
    input: Entity<InputState>,
    note: Option<SharedString>,
    reader: Option<Task<()>>,
    /// Lo último que se escribió para la respuesta en curso, hasta que el asistente lo recibe, y cuándo lo hizo.
    expected: Option<String>,
    received: Option<Task<()>>,
    /// Lo que va y viene de otros proyectos, y si se ve la ayuda.
    errands: Entity<Errands>,
    explained: bool,
}

/// Por qué ya no se puede guardar lo que se cambió de un mensaje.
fn conflict(queue: &QueueSnapshot, id: &str, expected: &str) -> Option<&'static str> {
    if queue.receipt.iter().flat_map(|receipt| &receipt.messages).any(|message| message.id == id) { return Some("El agente ya está leyendo este mensaje."); }
    if queue.outbox.iter().any(|dispatch| dispatch.message.id == id) { return Some("Este mensaje pasó a un envío pendiente de confirmar."); }
    match queue.messages.iter().find(|message| message.id == id) {
        None => Some("Este mensaje ya no está en la cola: pudo haberse leído o eliminado."),
        Some(message) if message.text != expected => Some("El texto del mensaje cambió mientras lo editabas."),
        Some(_) => None,
    }
}

/// Las filas, en el orden en que se van a leer.
fn places(queue: &QueueSnapshot) -> Vec<(&QueuedMessage, Place)> {
    queue.receipt.iter().flat_map(|receipt| &receipt.messages).map(|message| (message, Place::Reading)).chain(queue.messages.iter().map(|message| (message, Place::Pending)))
        .chain(queue.outbox.iter().map(|dispatch| (&dispatch.message, Place::Sent(dispatch.id.clone())))).collect()
}

/// La salida de una terminal sin sus colores ni sus movimientos de cursor.
fn bare(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        if letter != '\u{1b}' { if letter != '\r' { plain.push(letter); } continue; }
        if letters.next_if_eq(&'[').is_some() { for letter in letters.by_ref() { if ('@'..='~').contains(&letter) { break; } } }
    }
    plain
}

fn state_name(state: TerminalState) -> &'static str {
    match state { TerminalState::Running => "Activa", TerminalState::Stopping => "Deteniendo…", TerminalState::Completed => "Finalizada", TerminalState::Failed => "Falló", TerminalState::Stopped => "Detenida", TerminalState::Unknown => "Sin confirmar" }
}

impl Waiting {
    pub fn new(chat: Entity<Chat>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&chat, |waiting, _, cx| { waiting.heard(cx); waiting.arrived(cx); cx.notify(); }).detach();
        let errands = Errands::of(cx);
        cx.observe(&errands, |_, _, cx| cx.notify()).detach();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Respuesta o comando…"));
        cx.subscribe_in(&input, window, |waiting, _, event: &InputEvent, window, cx| match event { InputEvent::PressEnter { .. } => waiting.type_in(window, cx), InputEvent::Change => cx.notify(), _ => {} }).detach();
        Self { errands, explained: false, chat, panel: None, edits: Vec::new(), busy: HashMap::new(), errors: HashMap::new(), details: false, chosen: None, input, note: None, reader: None, expected: None, received: None }
    }

    /// Un mensaje que cambió o se leyó mientras se editaba no vuelve a poder guardarse sin que la persona lo vea.
    fn heard(&mut self, cx: &App) {
        let queue = &self.chat.read(cx).talk.queue.snapshot;
        for edit in &mut self.edits { if edit.conflict.is_none() { edit.conflict = conflict(queue, &edit.message.id, &edit.message.text); } }
        if self.panel == Some(Panel::Queue) && !self.has_queue(cx) { self.panel = None; }
    }

    /// Avisa un momento cuando el asistente recibe esto sin dejar lo que hace.
    pub fn expect(&mut self, text: String, cx: &mut Context<Self>) { self.expected = Some(text); self.arrived(cx); }

    fn arrived(&mut self, cx: &mut Context<Self>) {
        let Some(expected) = &self.expected else { return };
        let talk = &self.chat.read(cx).talk;
        let last = talk.state.items.iter().rev().find_map(|item| match item { ChatItem::User(user) => Some(user), _ => None });
        if !talk.working() { self.expected = None; return; }
        if last.is_none_or(|user| user.text != *expected) { return; }
        self.expected = None;
        self.received = Some(cx.spawn(async move |waiting, cx| {
            cx.background_executor().timer(RECEIVED).await;
            let _ = waiting.update(cx, |waiting, cx| { waiting.received = None; cx.notify(); });
        }));
        cx.notify();
    }

    fn has_queue(&self, cx: &App) -> bool {
        let queue = &self.chat.read(cx).talk.queue;
        !places(&queue.snapshot).is_empty() || queue.error.is_some() || !self.edits.is_empty()
    }

    /// Pide algo al chat y lo cuenta en su sitio mientras tanto.
    fn perform(&mut self, key: String, label: &'static str, member: Option<&str>, action: Value, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        if self.busy.contains_key(&key) { return; }
        self.busy.insert(key.clone(), label);
        self.errors.remove(&key);
        let answer = self.chat.read(cx).ask_member(member, action);
        cx.spawn(async move |waiting, cx| {
            let answer = answer.await;
            let _ = waiting.update(cx, |waiting, cx| {
                waiting.busy.remove(&key);
                match answer { Ok(Ok(_)) => then(waiting, cx), Ok(Err(why)) => { waiting.errors.insert(key, why.into()); } Err(_) => { waiting.errors.insert(key, "Se perdió la conexión con el servidor.".into()); } }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn show(&mut self, panel: Panel, open: bool, cx: &mut Context<Self>) {
        self.panel = open.then_some(panel);
        if panel == Panel::Terminals { self.read_on(cx); }
        cx.notify();
    }

    // --- La cola ----------------------------------------------------------------------------

    fn start_edit(&mut self, message: QueuedMessage, window: &mut Window, cx: &mut Context<Self>) {
        let text = message.text.clone();
        let end = text.len();
        let field = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 9).default_value(text));
        field.update(cx, |field, cx| field.set_selected_range(end..end, cx));
        cx.observe(&field, |_, _, cx| cx.notify()).detach();
        let handle = field.focus_handle(cx);
        window.focus(&handle, cx);
        self.edits.push(Edit { message, field, conflict: None });
        cx.notify();
    }

    fn end_edit(&mut self, id: &str, cx: &mut Context<Self>) { self.edits.retain(|edit| edit.message.id != id); self.errors.remove(&format!("mensaje:{id}")); self.heard(cx); cx.notify(); }

    fn queue_panel(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let chat = self.chat.read(cx);
        let (queue, running, crew, interrupts) = (chat.talk.queue.clone(), chat.talk.working(), chat.crew(), matches!(chat.provider, Provider::Trex | Provider::Antigravity));
        let ready = queue.ready;
        let mut rows: Vec<(QueuedMessage, Place)> = places(&queue.snapshot).into_iter().map(|(message, place)| (message.clone(), place)).collect();
        for edit in &self.edits { if !rows.iter().any(|(message, _)| message.id == edit.message.id) { rows.push((edit.message.clone(), Place::Kept)); } }
        let (pending, reading) = (queue.snapshot.messages.len(), queue.snapshot.receipt.as_ref().map_or(0, |receipt| receipt.messages.len()));
        let said = if pending > 0 {
            format!("{}{}", if reading > 0 { format!("{reading} en lectura · ") } else { String::new() }, if !running { "Listos para continuar" } else if queue.snapshot.messages.iter().all(|message| message.delivery == Some(QueuedDelivery::After)) { "Para el próximo turno" } else { "Pendientes de entrega" })
        } else if reading > 0 { format!("{reading} en lectura · esperando confirmación") } else if !queue.snapshot.outbox.is_empty() { "Seguimiento del envío directo".into() } else { "Ediciones conservadas".into() };
        let resumes = !running && pending + reading > 0;
        let continuing = self.busy.get("seguir").copied();
        let reloading = self.busy.get("cargar").copied();
        let details = self.details;
        div().flex().flex_col().px(u(12.)).pb(u(12.))
            .when(!rows.is_empty(), |panel| panel.child(div().flex().flex_wrap().items_center().gap(u(8.)).text_size(u(11.)).text_color(look.muted).child(div().flex_1().min_w_0().child(said))
                .when(resumes, |head| head.child(off(button("seguir-cola", continuing.unwrap_or("Continuar con la cola"), Kind::Primary, look), !ready || continuing.is_some()).when(ready && continuing.is_none(), |button| button.on_click(cx.listener(|waiting, _, _, cx| waiting.perform("seguir".into(), "Continuando…", None, json!({ "do": "deliverQueued" }), cx, |_, _| {}))))))))
            .children(queue.error.clone().map(|why| div().flex().items_start().flex_wrap().gap(u(8.))
                .child(div().flex_1().min_w_0().flex().flex_col().child(press("fallo-cola", "No se pudo cargar la cola", look).aria_expanded(details).min_h(u(30.)).gap(u(6.)).rounded(u(8.)).text_size(u(12.)).text_color(look.danger).child(icon("error", 15.)).child("No se pudo cargar la cola").child(chevron(details, 12., look.danger)).on_click(cx.listener(|waiting, _, _, cx| { waiting.details = !waiting.details; cx.notify(); })))
                    .when(details, |failure| failure.child(div().pl(u(22.)).text_size(u(12.)).text_color(look.muted).child(plain("fallo-de-la-cola", why)))))
                .child(off(button("recargar-cola", reloading.unwrap_or("Reintentar"), Kind::Ghost, look).text_color(look.accent_strong), reloading.is_some()).on_click(cx.listener(|waiting, _, _, cx| waiting.perform("cargar".into(), "Cargando…", None, json!({ "do": "loadQueue" }), cx, |_, _| {}))))))
            .children(["seguir", "cargar"].into_iter().filter_map(|key| self.errors.get(key)).map(|why| failure(why.clone(), look)))
            .child(div().flex().flex_col().mt(u(4.)).children(rows.into_iter().enumerate().map(|(at, (message, place))| self.row(at, message, place, ready, crew.as_deref(), interrupts, look, cx))))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn row(&self, at: usize, message: QueuedMessage, place: Place, ready: bool, crew: Option<&Crew>, interrupts: bool, look: Look, cx: &mut Context<Self>) -> Div {
        let id = message.id.clone();
        let key = match &place { Place::Sent(dispatch) => format!("envio:{dispatch}"), _ => format!("mensaje:{id}") };
        let sending = self.busy.get(&format!("mensaje:{id}")).copied();
        let pending = self.busy.get(&key).copied().or(sending);
        let stuck = !ready || pending.is_some();
        let edit = self.edits.iter().find(|edit| edit.message.id == id);
        let uncertain = matches!(place, Place::Sent(_)) && sending != Some("Enviando…");
        let state = match (&place, message.delivery) {
            (Place::Pending, None) => None,
            (Place::Pending, Some(QueuedDelivery::After)) => Some("Después · Próximo turno"),
            (Place::Pending, Some(QueuedDelivery::Auto)) => Some("Pendiente · Automático"),
            (Place::Reading, _) => Some("Entregando · Esperando confirmación"),
            (Place::Sent(_), _) => Some(if uncertain { "Revisa si se envió" } else { "Entregando…" }),
            (Place::Kept, _) => Some("Edición conservada"),
        };
        let number = at + 1;
        let actions = (place == Place::Pending && edit.is_none()).then(|| {
            let (edited, sent, removed) = (message.clone(), id.clone(), id.clone());
            let label = if interrupts { "Interrumpir y enviar" } else { "Enviar ahora" };
            let reason = crew.and_then(|crew| crew.send_reason(&id)).map(String::from);
            let blocked = stuck || reason.is_some();
            let now = button(SharedString::from(format!("enviar-{id}")), if pending == Some("Enviando…") { "Enviando…" } else { label }, Kind::Plain, look).aria_label(format!("{label} mensaje en cola {number}"));
            div().flex().flex_none().items_center().gap(u(2.))
                .child(off(icon_button(SharedString::from(format!("editar-{id}")), "pencil", format!("Editar mensaje en cola {number}"), 28., look), stuck).when(!stuck, |button| button.on_click(cx.listener(move |waiting, _, window, cx| waiting.start_edit(edited.clone(), window, cx)))))
                .child(off(tip(now, reason.unwrap_or_else(|| if interrupts { "Interrumpe la tarea actual para enviar el mensaje" } else { "Enviar este mensaje ahora sin esperar a que el agente lea la cola" }.into())), blocked)
                    .when(!blocked, |button| button.on_click(cx.listener(move |waiting, _, _, cx| waiting.perform(format!("mensaje:{sent}"), "Enviando…", None, json!({ "do": "deliverNow", "id": sent }), cx, |_, _| {})))))
                .child(off(icon_button(SharedString::from(format!("quitar-{id}")), "close", format!("Quitar mensaje en cola {number}"), 28., look), stuck)
                    .when(!stuck, |button| button.on_click(cx.listener(move |waiting, _, _, cx| waiting.perform(format!("mensaje:{removed}"), "Quitando…", None, json!({ "do": "remove", "id": removed }), cx, |_, _| {})))))
        });
        let restore = match &place {
            Place::Sent(dispatch) if uncertain => {
                let (dispatch, key) = (dispatch.clone(), key.clone());
                Some(div().flex().flex_col().items_start().gap(u(6.)).mt(u(4.)).child(help("Revisa el historial antes de reenviar. El mensaje podría duplicarse.", look))
                    .child(off(button(SharedString::from(format!("devolver-{id}")), pending.unwrap_or("Devolver a la cola"), Kind::Plain, look), stuck).when(!stuck, |button| button.on_click(cx.listener(move |waiting, _, _, cx| waiting.perform(key.clone(), "Devolviendo…", None, json!({ "do": "restoreDirect", "id": dispatch }), cx, |_, _| {}))))))
            }
            _ => None,
        };
        let pictures: Vec<_> = message.previews.iter().enumerate().filter_map(|(at, url)| Media::of(cx).update(cx, |media, _| media.preview(&format!("cola-{id}-{at}"), url)).ready()).collect();
        let text = if message.text.is_empty() { "Imágenes adjuntas".to_string() } else { message.text.clone() };
        let failed = self.errors.get(&key).or_else(|| self.errors.get(&format!("mensaje:{id}"))).cloned();
        div().flex().items_start().gap(u(10.)).py(u(12.)).px(u(4.)).when(at > 0, |row| row.border_t_1().border_color(look.border)).child(div().flex_none().min_w(u(20.)).pt(u(5.)).font_family(MONO).text_size(u(11.)).line_height(u(20.)).text_color(look.dim).child(format!("{number:02}")))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .children(state.map(|state| div().flex().items_center().gap(u(5.)).mb(u(4.)).text_size(u(11.)).text_color(if uncertain { look.warn } else { look.dim }).child(div().size(u(4.)).rounded_full().bg(if uncertain { look.warn } else { look.dim })).child(state)))
                .child(match edit {
                    Some(edit) => self.editor(edit, number, stuck, pending, look, cx),
                    None => div().flex().items_center().gap(u(10.)).child(div().flex_1().min_w_0().line_height(relative(1.65)).line_clamp(4).text_ellipsis().child(text)).children(actions),
                })
                .when(!pictures.is_empty(), |row| row.child(div().flex().flex_wrap().gap(u(4.)).pt(u(6.)).children(pictures.into_iter().map(|picture| img(picture).size(u(42.)).rounded(u(12.)).object_fit(ObjectFit::Cover)))))
                .children(restore).children(failed.map(|why| failure(why, look))))
    }

    fn editor(&self, edit: &Edit, number: usize, stuck: bool, pending: Option<&'static str>, look: Look, cx: &mut Context<Self>) -> Div {
        let (id, lost) = (edit.message.id.clone(), edit.conflict);
        let text = edit.field.read(cx).value().to_string();
        let blank = text.trim().is_empty() && edit.message.images.is_empty();
        let (save, close) = (id.clone(), id.clone());
        let (field, expected) = (edit.field.clone(), edit.message.text.clone());
        div().flex().flex_col().gap(u(6.)).capture_action(cx.listener({ let id = id.clone(); move |waiting, _: &gpui_kit::component::input::Escape, _, cx| { waiting.end_edit(&id, cx); cx.stop_propagation(); } }))
            .child(div().text_size(u(11.)).font_weight(FontWeight::MEDIUM).child(if lost.is_some() { "Tu edición conservada".to_string() } else { format!("Editar mensaje {number}") }))
            .child(div().px(u(10.)).py(u(8.)).rounded(u(12.)).border_1().border_color(look.border).bg(look.app).when(lost.is_some(), |field| field.text_color(look.muted)).child(Textarea::new(&edit.field).appearance(false).bordered(false).p_0().text_size(u(13.)).line_height(relative(1.5)).readonly(lost.is_some() || pending.is_some()).aria_label(format!("Editar mensaje {number}"))))
            .child(help(match lost { Some(why) => format!("{why} Conservamos tu texto en modo de solo lectura. Puedes copiarlo al compositor; no se guardará ni enviará automáticamente."), None => "Solo cambia el texto de este mensaje; las imágenes y el borrador del compositor se conservan. Esc cancela.".into() }, look))
            .child(div().flex().items_center().gap(u(6.))
                .child(if lost.is_some() { button(SharedString::from(format!("copiar-{id}")), "Copiar texto", Kind::Plain, look).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))) }
                    else { off(button(SharedString::from(format!("guardar-{id}")), pending.unwrap_or("Guardar"), Kind::Primary, look), stuck || blank).when(!stuck && !blank, |button| button.on_click(cx.listener(move |waiting, _, _, cx| {
                        let (text, done) = (field.read(cx).value().to_string(), save.clone());
                        waiting.perform(format!("mensaje:{save}"), "Guardando…", None, json!({ "do": "update", "id": save, "text": text, "expected": expected }), cx, move |waiting, cx| waiting.end_edit(&done, cx));
                    }))) })
                .child(off(button(SharedString::from(format!("cerrar-{id}")), if lost.is_some() { "Cerrar edición" } else { "Cancelar" }, Kind::Ghost, look), pending.is_some()).when(pending.is_none(), |button| button.on_click(cx.listener(move |waiting, _, _, cx| waiting.end_edit(&close, cx))))))
    }

    // --- Las terminales ----------------------------------------------------------------------

    /// Las del chat y las de los miembros, y si hay alguna que no se pudo confirmar.
    fn lines(&self, cx: &App) -> (Vec<Line>, bool, bool, Option<String>) {
        let chat = self.chat.read(cx);
        let all = [(None, &chat.talk)].into_iter().chain(chat.members.iter().map(|member| (Some((member.id.clone(), member.label.clone())), &member.talk)));
        let (mut lines, mut unknown, mut loading, mut error) = (Vec::new(), false, false, None);
        for (owner, talk) in all {
            let Some(snapshot) = &talk.terminals else { continue };
            unknown |= matches!(snapshot.status, TerminalStatus::Error | TerminalStatus::Unsupported) || snapshot.entries.iter().any(|terminal| terminal.state == TerminalState::Unknown);
            loading |= snapshot.status == TerminalStatus::Loading;
            error = error.or_else(|| snapshot.error.clone());
            lines.extend(snapshot.entries.iter().map(|terminal| Line { owner: owner.clone(), terminal: terminal.clone() }));
        }
        (lines, unknown, loading, error)
    }

    /// La que se enseña: la elegida, la primera en marcha o la última.
    fn current<'a>(&self, lines: &'a [Line]) -> Option<&'a Line> {
        self.chosen.as_ref().and_then(|chosen| lines.iter().find(|line| line.key() == *chosen)).or_else(|| lines.iter().find(|line| line.terminal.state.is_live())).or(lines.last())
    }

    /// Pide lo que escribe la terminal que se ve, una vez y tantas como haga falta mientras siga en marcha.
    fn read_on(&mut self, cx: &mut Context<Self>) {
        self.reader = None;
        if self.panel != Some(Panel::Terminals) { return; }
        self.reader = Some(cx.spawn(async move |waiting, cx| loop {
            let Ok(Some((answer, live))) = waiting.update(cx, |waiting, cx| {
                let lines = waiting.lines(cx).0;
                let line = waiting.current(&lines)?;
                Some((waiting.chat.read(cx).ask_member(line.owner.as_ref().map(|(id, _)| id.as_str()), json!({ "do": "readTerminal", "id": line.terminal.id })), line.terminal.state.is_live()))
            }) else { return };
            if let Ok(Err(why)) = answer.await { let _ = waiting.update(cx, |waiting, cx| { waiting.note = Some(why.into()); cx.notify(); }); }
            if !live { return; }
            cx.background_executor().timer(READ).await;
        }));
    }

    fn type_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let lines = self.lines(cx).0;
        let Some(line) = self.current(&lines).filter(|line| line.terminal.can_write && !text.is_empty() && !self.busy.contains_key("escribir")) else { return };
        let owner = line.owner.as_ref().map(|(id, _)| id.clone());
        self.input.update(cx, |input, cx| input.set_value("", window, cx));
        self.perform("escribir".into(), "Enviando…", owner.as_deref(), json!({ "do": "writeTerminal", "id": line.terminal.id, "text": format!("{text}\n") }), cx, |waiting, cx| waiting.read_on(cx));
    }

    fn terminals_panel(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (lines, unknown, _, error) = self.lines(cx);
        let current = self.current(&lines);
        let named = lines.iter().any(|line| line.owner.is_some());
        let shown = current.map(Line::key);
        let rows: Vec<_> = lines.iter().enumerate().map(|(at, line)| {
            let (key, state) = (line.key(), line.terminal.state);
            let stop = format!("detener:{key}");
            let stopping = state == TerminalState::Stopping || self.busy.contains_key(&stop);
            let mark = match state {
                TerminalState::Completed => icon("check", 13.).text_color(look.ok).into_any_element(),
                TerminalState::Failed => icon("close", 12.).text_color(look.danger).into_any_element(),
                TerminalState::Stopped => icon("stop", 12.).text_color(look.dim).into_any_element(),
                TerminalState::Unknown => icon("question", 13.).text_color(look.warn).into_any_element(),
                TerminalState::Running | TerminalState::Stopping => scratch(("terminal-viva", at), 13., look.warn, window, cx).into_any_element(),
            };
            let (id, owner) = (line.terminal.id.clone(), line.owner.as_ref().map(|(id, _)| id.clone()));
            let quiet = stopping || state != TerminalState::Running;
            div().flex().items_center().gap(u(4.)).rounded(u(12.)).when(shown.as_ref() == Some(&key), |row| row.bg(look.selected))
                .child(press(("terminal", at), format!("Ver salida de {} ({})", line.terminal.command, state_name(state)), look).flex_1().min_w_0().gap(u(10.)).px(u(8.)).py(u(6.)).rounded(u(12.)).hover(move |row| row.bg(look.hover)).child(div().flex_none().w(u(14.)).flex().justify_center().child(mark))
                    .child(div().flex_1().min_w_0().flex().items_baseline().gap(u(8.)).child(div().min_w_0().truncate().font_family(MONO).font_weight(FontWeight::MEDIUM).text_size(u(11.)).child(line.terminal.command.clone())).when(named, |name| name.children(line.owner.as_ref().map(|(_, label)| div().flex_none().text_size(u(11.)).text_color(look.dim).child(label.clone())))))
                    .child(div().flex_none().text_size(u(11.)).text_color(look.dim).child(state_name(state)))
                    .on_click(cx.listener(move |waiting, _, _, cx| { (waiting.chosen, waiting.note) = (Some(key.clone()), None); waiting.read_on(cx); cx.notify(); })))
                .when(line.terminal.can_stop, |row| row.child(off(press(("detener", at), format!("Detener {}", line.terminal.command), look), quiet).gap(u(6.)).min_h(u(28.)).px(u(10.)).rounded(u(12.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.muted)
                    .when(!stopping, |button| button.child(icon("stop", 11.))).child(if stopping { "Deteniendo…" } else { "Detener" })
                    .when(!quiet, |button| button.hover(move |button| button.bg(look.danger_tint.back).text_color(look.danger)).on_click(cx.listener(move |waiting, _, _, cx| waiting.perform(stop.clone(), "Deteniendo…", owner.as_deref(), json!({ "do": "stopTerminal", "id": id }), cx, |_, _| {}))))))
        }).collect();
        let output = current.map(|line| {
            let terminal = &line.terminal;
            let text = bare(&terminal.output);
            let writing = self.busy.contains_key("escribir");
            let blank = self.input.read(cx).value().is_empty();
            div().mx(u(8.)).mb(u(8.)).rounded(u(14.)).bg(look.code).flex().flex_col()
                .when(!terminal.cwd.is_empty() || terminal.exit_code.is_some(), |output| output.child(div().flex().items_baseline().justify_between().gap(u(12.)).px(u(16.)).py(u(8.)).border_b_1().border_color(look.border).text_size(u(11.)).text_color(look.dim).child(div().min_w_0().font_family(MONO).child(terminal.cwd.clone())).children(terminal.exit_code.map(|code| div().flex_none().child(format!("Código {code}"))))))
                .child(div().id("salida").min_h(u(72.)).max_h(u(180.)).overflow_y_scroll().px(u(14.)).py(u(12.)).font_family(MONO).text_size(u(11.)).line_height(relative(1.6)).child(plain("salida-de-terminal", if text.is_empty() { "Sin salida todavía.".to_string() } else { text })))
                .when(terminal.truncated, |output| output.child(div().px(u(16.)).pb(u(8.)).text_size(u(11.)).text_color(look.dim).child("Se muestran los últimos 64 KiB de salida.")))
                .when(terminal.can_write, |output| output.child(div().flex().items_center().gap(u(8.)).pl(u(16.)).pr(u(12.)).py(u(4.)).border_t_1().border_color(look.border).child(icon("chevron", 12.).text_color(look.dim))
                    .child(div().flex_1().min_w_0().child(Input::new(&self.input).appearance(false).bordered(false).p_0().h(u(28.)).font_family(MONO).text_size(u(11.)).aria_label("Entrada para la terminal seleccionada")))
                    .child(off(button("escribir-en-terminal", if writing { "Enviando…" } else { "Enviar" }, Kind::Ghost, look), writing || blank).when(!writing && !blank, |button| button.on_click(cx.listener(|waiting, _, window, cx| waiting.type_in(window, cx)))))))
        });
        let failed = self.note.clone().or_else(|| self.errors.iter().find(|(key, _)| key.starts_with("detener:") || *key == "escribir" || *key == "actualizar").map(|(_, why)| why.clone())).or(error.map(Into::into));
        div().flex().flex_col()
            .child(if rows.is_empty() { div().px(u(16.)).pt(u(10.)).pb(u(12.)).text_size(u(11.)).text_color(look.dim).child(if unknown { "No se pudo confirmar la lista. Actualiza el proveedor para disponer del control de terminales." } else { "Sin terminales en segundo plano." }) } else { div().flex().flex_col().gap(px(1.)).px(u(8.)).pb(u(10.)).children(rows) })
            .children(output).children(failed.map(|why| div().px(u(16.)).pt(u(2.)).pb(u(12.)).text_size(u(11.)).text_color(look.danger).child(why))).into_any_element()
    }

    // --- Lo de otros proyectos ----------------------------------------------------------------

    /// Las peticiones de este chat que siguen abiertas y las respuestas de este proyecto que se quedaron sin chat.
    fn requests(&self, cx: &App) -> (Vec<ProjectRequest>, Vec<ProjectRequest>) {
        let (errands, chat) = (self.errands.read(cx), &self.chat.read(cx).id);
        (errands.asked(chat), nav::home(cx).map(|home| errands.orphans(chat, home)).unwrap_or_default())
    }

    /// Pide algo sobre una petición y vuelve a leer el diario, que ya no la trae.
    fn settle(&mut self, id: &str, failure: &'static str, command: &str, args: Value, cx: &mut Context<Self>) {
        let key = format!("peticion:{id}");
        if self.busy.contains_key(&key) { return; }
        self.busy.insert(key.clone(), "");
        self.errors.retain(|key, _| !key.starts_with("peticion:"));
        let answer = self.chat.read(cx).run(command, args);
        cx.spawn(async move |waiting, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into()));
            let _ = waiting.update(cx, |waiting, cx| {
                waiting.busy.remove(&key);
                match answer {
                    Ok(_) => waiting.errands.update(cx, |errands, cx| errands.look(cx)),
                    Err(why) => { waiting.errors.insert(key, format!("{failure}: {why}").into()); }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn asked_panel(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let (open, orphans) = self.requests(cx);
        let time = now();
        let busy = |one: &ProjectRequest| self.busy.contains_key(&format!("peticion:{}", one.id));
        let rows: Vec<Div> = open.iter().enumerate().map(|(at, one)| {
            let (what, whole) = match one.kind { ProjectRequestKind::Change => ("el encargo", format!("Encargo a {}", one.to_name)), ProjectRequestKind::Message => ("el mensaje", format!("Mensaje a {}", one.to_name)), ProjectRequestKind::Ask => ("la pregunta", one.to_name.clone()) };
            let (id, stuck, live) = (one.id.clone(), busy(one), one.status == ProjectRequestStatus::Running);
            petition(at, one.chat_title.as_ref().unwrap_or(&whole), progress(one, time), live, &one.question, vec![
                one.to_session.clone().filter(|_| one.kind == ProjectRequestKind::Change).map(|chat| visit(format!("ir-a-{id}"), chat, look)),
                Some(off(icon_button(SharedString::from(format!("cancelar-{id}")), "close", format!("Cancelar {what} a {}", one.to_name), 24., look), stuck).when(!stuck, |button| button.on_click(cx.listener(move |waiting, _, _, cx| waiting.settle(&id, "No se pudo cancelar", "project_request_cancel", json!({ "id": id }), cx))))),
            ], look)
        }).collect();
        let has = |kind: ProjectRequestKind| open.iter().any(|one| one.kind == kind);
        let (asks, changes) = (has(ProjectRequestKind::Ask), has(ProjectRequestKind::Change));
        let explained = self.explained;
        let lost: Vec<Div> = orphans.iter().enumerate().map(|(at, one)| {
            let (stuck, id, done) = (busy(one), one.id.clone(), one.id.clone());
            let (chat, project) = (self.chat.read(cx).id.clone(), nav::home(cx).and_then(|home| Some(home.project_of(home.chat(&self.chat.read(cx).id)?)?.path.clone())).unwrap_or_else(|| one.from_project.clone()));
            petition(at, &one.to_name, if one.status == ProjectRequestStatus::Answered { "respondió" } else { "sin respuesta" }.into(), false, &one.question, Vec::new(), look).child(div().flex().flex_wrap().gap(u(6.)).mt(u(4.))
                .child(off(button(SharedString::from(format!("recoger-{id}")), "Pasar a este chat", Kind::Plain, look), stuck).when(!stuck, |button| button.on_click(cx.listener(move |waiting, _, _, cx| waiting.settle(&id, "No se pudo pasar", "project_request_reassign", json!({ "id": id, "session": chat, "project": project }), cx)))))
                .child(off(button(SharedString::from(format!("descartar-{done}")), "Descartar", Kind::Ghost, look), stuck).when(!stuck, |button| button.on_click(cx.listener(move |waiting, _, _, cx| waiting.settle(&done, "No se pudo descartar", "project_requests_delivered", json!({ "ids": [done] }), cx))))))
        }).collect();
        div().flex().flex_col().px(u(4.)).pb(u(12.)).children(rows)
            .when(asks || changes, |panel| panel.child(div().mx(u(12.)).mt(u(8.)).flex().flex_col().items_start().gap(u(6.)).child(press("como-funcionan", "Cómo funcionan", look).aria_expanded(explained).gap(u(6.)).rounded(u(8.)).text_size(u(12.)).text_color(look.muted).child(chevron(explained, 11., look.dim)).child("Cómo funcionan").on_click(cx.listener(|waiting, _, _, cx| { waiting.explained = !waiting.explained; cx.notify(); })))
                .when(explained && asks, |fold| fold.child(help("Un chat de solo lectura responde y avisa al agente.", look))).when(explained && changes, |fold| fold.child(help("Cancelar un encargo en marcha solo detiene la espera del informe.", look)))))
            .when(!lost.is_empty(), |panel| panel.child(div().id("respuestas-sin-chat").role(Role::Group).aria_label("Respuestas sin chat").flex().flex_col().when(!open.is_empty(), |part| part.mt(u(12.)).pt(u(8.)).border_t_1().border_color(look.subtle)).child(help("Respuestas de chats cerrados.", look).px(u(12.))).children(lost)))
            .children(self.errors.iter().find(|(key, _)| key.starts_with("peticion:")).map(|(_, why)| failure(why.clone(), look).px(u(12.)))).into_any_element()
    }

    fn incoming_panel(&self, look: Look, cx: &App) -> AnyElement {
        let rows = self.errands.read(cx).incoming(&self.chat.read(cx).id);
        div().flex().flex_col().px(u(4.)).pb(u(12.)).children(rows.iter().enumerate().map(|(at, one)| petition(at, &one.from_name, "en cola".into(), false, &one.question, Vec::new(), look)))
            .child(help("Trex se lo pasará a este agente en cuanto termine lo que está haciendo; lo verás aquí, como un mensaje más.", look).px(u(12.)).pt(u(8.))).into_any_element()
    }

    // --- A quién se escribe en un grupo -------------------------------------------------------

    fn lead_panel(&self, look: Look, cx: &App) -> AnyElement {
        let body = div().flex().flex_col().gap(u(10.)).px(u(16.)).pt(u(2.)).pb(u(14.)).text_size(u(12.)).text_color(look.dim);
        match self.chat.read(cx).crew().as_deref() {
            Some(Crew::Room(crew)) => self.lead_room(body, crew, look),
            Some(Crew::Team(crew)) => lead_team(body, crew, look),
            None => body,
        }.into_any_element()
    }

    fn lead_room(&self, body: Div, crew: &Room, look: Look) -> Div {
        let (view, active) = (&crew.view, crew.room.active);
        let (stuck, planning) = (view.locked || view.busy || view.queued, view.plan_intent);
        let ask = |action: Value| { let chat = self.chat.clone(); move |_: &ClickEvent, _: &mut Window, cx: &mut App| { let action = action.clone(); chat.update(cx, |chat, cx| { chat.request(action, cx); }); } };
        let people = RoomRole::BOTH.map(|role| {
            let (agent, chosen) = (&crew.room.participant(role).agent, role == active);
            let row = option(SharedString::from(format!("enviar-a-{}", role.name())), Some(icon(emblem(agent.provider), 15.).text_color(look.muted)), format!("{} · {}", role.label(), agent.profile_name), None, chosen, look);
            let blocked = stuck && !chosen;
            off(row, blocked).when(!blocked && !chosen, |row| row.on_click(ask(json!({ "do": "select", "role": role }))))
        });
        let plan = tip(press("planear-y-ejecutar", "Planear y ejecutar", look), "La siguiente tarea inicia un ciclo. También puedes escribir /plan tarea.").aria_toggled(if planning { accesskit::Toggled::True } else { accesskit::Toggled::False })
            .gap(u(6.)).min_h(u(30.)).px(u(10.)).rounded(u(12.)).text_color(look.muted).border_color(if planning { look.strong } else { look.edge }).when(planning, |button| button.bg(look.selected).text_color(look.text)).hover(move |button| button.text_color(look.text)).child(icon("map", 13.)).child("Planear y ejecutar");
        body.child(div().flex().flex_col().gap(u(2.)).child(div().pb(u(4.)).child("Enviar a")).children(people))
            .child(div().flex().flex_wrap().items_center().gap(u(10.)).child(off(plan, stuck).when(!stuck, |button| button.on_click(ask(json!({ "do": if planning { "cancelPlanning" } else { "newPlanning" } }))))).when(planning, |row| row.child("Escribe la nueva tarea · /plan")))
    }

    // --- Las pestañas ------------------------------------------------------------------------

    fn tab(&self, panel: Panel, tab: Tab, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.panel == Some(panel);
        let ink = if tab.alarm { look.danger } else if open { look.accent_strong } else { look.text };
        let label = format!("{}{}{}{}", tab.label, tab.count.as_ref().map(|count| format!(": {count}")).unwrap_or_default(), if tab.live.is_some() { ", en curso" } else { "" }, if tab.alarm { ", requiere atención" } else { "" });
        let trigger = tip_closed(press(tab.label, label, look), tab.title, open).gap(u(7.)).min_h(u(28.)).px(u(10.)).py(u(3.)).rounded(u(12.)).text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(if open { look.accent_strong } else { look.muted }).hover(move |tab| tab.bg(look.hover).text_color(look.text))
            .child(icon(tab.mark, 15.).when(tab.alarm, |mark| mark.text_color(look.danger))).child(tab.label).children(tab.count.map(|count| div().font_weight(FontWeight::SEMIBOLD).text_color(ink).child(count))).children(tab.live).when(tab.alarm, |tab| tab.child(icon("alert", 13.).text_color(look.danger)));
        let waiting = cx.entity();
        let (title, close, detail) = (tab.title, tab.close, tab.detail);
        Popover::new(SharedString::from(format!("panel-{}", tab.label))).anchor(Anchor::BottomLeft).offset(px(11.)).appearance(false).open(open).on_open_change(cx.listener(move |waiting, open: &bool, _, cx| waiting.show(panel, *open, cx))).trigger(Opener::new(trigger, look))
            .content(move |_, window, cx| waiting.update(cx, |waiting, cx| {
                let refreshing = panel == Panel::Terminals && waiting.lines(cx).2;
                let body = match panel { Panel::Lead => waiting.lead_panel(look, cx), Panel::Asked => waiting.asked_panel(look, cx), Panel::Incoming => waiting.incoming_panel(look, cx), Panel::Queue => waiting.queue_panel(look, cx), Panel::Terminals => waiting.terminals_panel(look, window, cx) };
                div().id("panel-abierto").w(u(540.)).max_h(u(460.)).flex().flex_col().rounded(u(18.)).border_1().border_color(look.border).bg(look.elevated).shadow(shadow(look)).text_color(look.text).text_size(u(13.)).role(Role::Region).aria_label(title)
                    .child(div().flex().flex_none().items_center().gap(u(10.)).pt(u(12.)).pb(u(8.)).pl(u(16.)).pr(u(10.)).child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title)).children(detail.clone().map(|detail| div().min_w_0().truncate().text_size(u(11.)).text_color(look.dim).child(detail)))
                        .when(panel == Panel::Terminals, |head| head.child(off(icon_button("actualizar-terminales", "refresh", "Actualizar terminales", 28., look), refreshing).when(!refreshing, |button| button.on_click(cx.listener(|waiting, _, _, cx| waiting.refresh(cx))))))
                        .child(icon_button("contraer", "close", close, 28., look).on_click(cx.listener(move |waiting, _, _, cx| waiting.show(panel, false, cx)))))
                    .child(div().id("cuerpo").flex_1().min_h_0().overflow_y_scroll().child(body))
            }))
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.note = None;
        let owners: HashSet<Option<String>> = self.lines(cx).0.into_iter().map(|line| line.owner.map(|(id, _)| id)).chain([None]).collect();
        for owner in owners { self.perform(format!("actualizar{}", owner.as_deref().unwrap_or_default()), "Actualizando…", owner.as_deref(), json!({ "do": "refreshTerminals" }), cx, |_, _| {}); }
    }
}

fn lead_team(body: Div, crew: &Team, look: Look) -> Div {
    let (view, issued) = (&crew.view, crew.issued());
    body.child(div().flex().gap(u(6.)).child("Enviar al principal").child(div().font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(crew.team.master.name.clone())))
        .when(crew.team.setup.is_some() && (view.preparing || !view.busy), |body| body.child(if view.preparing { "Preparando tu idea y el contexto del equipo…" } else { "Escribe tu idea aquí; el principal preparará el plan y coordinará al equipo." }))
        .when(view.snapshot.iter().flat_map(|snapshot| &snapshot.tasks).any(|task| task.status.is_active()), |body| body.child(format!("{issued} delegaciones en curso; las aclaraciones pueden añadirse a la cola.")))
}

/// Lo que se ve de un panel cuando está plegado.
struct Tab { label: &'static str, title: &'static str, close: &'static str, mark: &'static str, count: Option<String>, detail: Option<String>, live: Option<AnyElement>, alarm: bool }

/// Una petición de la lista: de quién es, cómo va y qué se pidió.
fn petition(at: usize, name: &str, state: String, live: bool, question: &str, actions: Vec<Option<Pressable>>, look: Look) -> Div {
    div().px(u(12.)).py(u(10.)).flex().flex_col().gap(u(4.)).when(at > 0, |row| row.border_t_1().border_color(look.subtle))
        .child(div().flex().items_center().gap(u(8.)).child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(name.to_string())).child(div().flex_1().min_w_0().truncate().font_family(MONO).text_size(u(11.)).text_color(if live { look.muted } else { look.dim }).child(state)).children(actions.into_iter().flatten()))
        .child(div().text_size(u(12.)).line_height(relative(1.6)).text_color(look.muted).line_clamp(3).text_ellipsis().child(question.to_string()))
}

fn help(text: impl Into<SharedString>, look: Look) -> Div { div().text_size(u(11.)).line_height(relative(1.5)).text_color(look.dim).child(text.into()) }
fn failure(text: impl Into<SharedString>, look: Look) -> Div { div().mt(u(6.)).text_size(u(11.)).line_height(relative(1.5)).text_color(look.danger).child(text.into()) }

impl Render for Waiting {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let queued = self.has_queue(cx).then(|| {
            let queue = &self.chat.read(cx).talk.queue;
            let count = places(&queue.snapshot).len().max(self.edits.len());
            Tab { label: "Cola", title: "Mensajes pendientes", close: "Contraer cola", mark: "lines", count: (count > 0).then(|| count.to_string()), detail: None, live: None, alarm: queue.error.is_some() || self.errors.keys().any(|key| !key.starts_with("detener:") && !key.starts_with("actualizar") && !key.starts_with("peticion:") && key != "escribir") }
        });
        let (lines, unknown, ..) = self.lines(cx);
        let active = lines.iter().filter(|line| line.terminal.state.is_live()).count();
        // Una consulta vacía o lo que ya terminó no quita sitio; un panel abierto se queda hasta cerrarlo.
        let terminals = (active > 0 || lines.iter().any(|line| line.terminal.state == TerminalState::Unknown) || self.panel == Some(Panel::Terminals)).then(|| Tab {
            label: "Terminales", title: "Terminales", close: "Contraer terminales", mark: "terminal", count: Some(match (unknown, active) { (false, active) => active.to_string(), (true, 0) => "?".into(), (true, active) => format!("{active}+") }),
            detail: Some(format!("{active} {} · {}{}", if active == 1 { "activa" } else { "activas" }, if lines.iter().any(|line| line.owner.is_some()) { "este equipo" } else { "este chat" }, if unknown { " · estado parcial" } else { "" })),
            live: (active > 0).then(|| scratch("terminales-vivas", 13., look.warn, window, cx).into_any_element()), alarm: false });
        let row = div().flex().flex_wrap().items_center().gap(u(2.)).mb(u(7.)).p(u(3.)).rounded(u(18.)).border_1().border_color(look.edge).bg(look.elevated);
        let received = self.received.as_ref().map(|_| {
            let word = if self.chat.read(cx).provider == Provider::Claude { "Enviado" } else { "Recibido" };
            div().id("mensaje-recibido").role(Role::Status).aria_label(word).flex_none().flex().items_center().gap(u(4.)).px(u(8.)).min_h(u(28.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.accent).child(icon("check", 11.)).child(word)
        });
        let lead = self.chat.read(cx).crew().map(|_| Tab { label: "Planificación", title: "Planificación y ejecución", close: "Contraer planificación", mark: "map", count: None, detail: None, live: None, alarm: false });
        let (asked, orphans) = self.requests(cx);
        let requests = (!asked.is_empty() || !orphans.is_empty()).then(|| Tab { label: "Peticiones", title: "Peticiones", close: "Contraer peticiones", mark: "folder", count: Some((asked.len() + orphans.len()).to_string()), detail: None,
            live: asked.iter().any(|one| one.status == ProjectRequestStatus::Running).then(|| scratch("peticiones-vivas", 13., look.warn, window, cx).into_any_element()), alarm: !orphans.is_empty() });
        let incoming = self.errands.read(cx).incoming(&self.chat.read(cx).id).len();
        let incoming = (incoming > 0).then(|| Tab { label: "Encargos", title: "Encargos de otros proyectos", close: "Contraer encargos", mark: "folder-plus", count: Some(incoming.to_string()), detail: None, live: None, alarm: false });
        if requests.is_none() && incoming.is_none() && queued.is_none() && terminals.is_none() && received.is_none() && lead.is_none() { return div(); }
        row.children(lead.map(|tab| self.tab(Panel::Lead, tab, look, cx).into_any_element())).children(requests.map(|tab| self.tab(Panel::Asked, tab, look, cx).into_any_element())).children(incoming.map(|tab| self.tab(Panel::Incoming, tab, look, cx).into_any_element())).children(received).children(queued.map(|tab| self.tab(Panel::Queue, tab, look, cx).into_any_element())).children(terminals.map(|tab| self.tab(Panel::Terminals, tab, look, cx).into_any_element()))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use trex_engine::queue::{QueueDispatch, QueueReceipt};

    use super::*;

    fn message(id: &str, text: &str) -> QueuedMessage { QueuedMessage { id: id.into(), text: text.into(), images: Vec::new(), previews: Vec::new(), created_at: 0, delivery: None } }

    #[test]
    fn an_edit_stops_being_savable_when_the_message_moves_on() {
        let queue = QueueSnapshot { messages: vec![message("a", "uno"), message("b", "dos")], receipt: Some(QueueReceipt { id: "r".into(), messages: vec![message("c", "tres")] }), outbox: vec![QueueDispatch { id: "d".into(), message: message("e", "cuatro"), predecessors: Vec::new() }] };
        assert_eq!(conflict(&queue, "a", "uno"), None);
        for (id, expected) in [("b", "otra cosa"), ("c", "tres"), ("e", "cuatro"), ("z", "")] { assert!(conflict(&queue, id, expected).is_some(), "{id}"); }
        assert_eq!(places(&queue).into_iter().map(|(message, place)| (message.id.as_str(), place)).collect::<Vec<_>>(), [("c", Place::Reading), ("a", Place::Pending), ("b", Place::Pending), ("e", Place::Sent("d".into()))]);
    }

    #[test]
    fn the_output_of_a_terminal_loses_its_colours_only() {
        assert_eq!(bare("\u{1b}[32mok\u{1b}[0m [1/2]\r\n\u{1b}[2Kfin"), "ok [1/2]\nfin");
    }
}
