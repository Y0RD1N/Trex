//! El hilo de un chat: decide las filas, las mantiene al día con lo que cuenta el servidor y guarda qué está desplegado.
//! Solo se dibujan las que se ven. Cómo se pinta cada una está en `items.rs`, `cards.rs` y `summary.rs`.
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::content::{answers_of, diff_stats, input_diff};
use trex_engine::chat::describe::{a11y_verified, describe_tool, ToolSummary};
use trex_engine::chat::state::{A11yOutcome, ChangeStats, ChatItem, DiffLine, Tone, ToolItem, ToolStatus};
use trex_engine::chat::tasks::{chat_tasks, ChatAttribution, ChatTask};
use trex_engine::chat::work::{change_tree, summarize_work, ChangeNode, WorkSummary};
use trex_engine::json::Fields as _;
use trex_engine::Provider;

use super::crew::owner;
use super::errands::Errands;
use super::markdown::{tidy, Prose};
use super::media::Media;
use super::menus::current_mode;
use super::rows::{ranges, rows, shift, Row, Scene, What};
use super::studio::{weave, Studio};
use crate::chat::{Changed, Chat};
use crate::far;
use crate::look::{icon, Look};
use crate::ui::{press, shadow, tip, u};

/// El ancho de lectura, como `--chat-width`.
pub const WIDTH: f32 = 780.;
/// El margen a los lados del texto.
pub const SIDE: f32 = 28.;

/// Lo que la persona pide desde un mensaje y resuelve el compositor.
pub enum Wish { Edit(String), Resend(String), Implement, Member(String), Answered, Draft(String) }

/// Lo que cuesta calcular de una herramienta: solo se rehace si ella cambia.
pub struct Used { pub summary: ToolSummary, pub diff: Option<Vec<DiffLine>>, pub stats: ChangeStats, pub answer: Option<String>, pub verified: bool }

/// Lo que hizo una respuesta, con sus archivos en árbol.
pub struct Work { pub summary: WorkSummary, pub tree: Vec<ChangeNode> }

/// Lo que hace un botón al pulsarlo.
type Pressed = dyn Fn(&ClickEvent, &mut Window, &mut App);

pub struct Thread {
    pub chat: Entity<Chat>,
    pub(super) rows: Vec<Row>,
    list: Entity<MessageScrollerState>,
    /// Lo que está desplegado, por su clave.
    open: HashSet<SharedString>,
    pub(super) prose: Prose,
    pub(super) cwd: String,
    /// La letra del chat, de Ajustes.
    pub(super) size: f32,
    /// En un grupo, quién firma lo de cada miembro y cada elemento.
    authors: HashMap<String, ChatAttribution>,
    pub labels: HashMap<String, ChatAttribution>,
    /// Solo se lee: ni se cambia lo enviado ni se vuelve a pedir.
    pub read_only: bool,
    /// El mensaje que se está cambiando.
    pub editing: Option<String>,
    /// Lo que el asistente se apuntó, y a nombre de quién. Se ven en su panel, así que en el hilo ocupan una línea.
    pub tasks: Rc<Vec<ChatTask>>,
    pub author: SharedString,
    /// El chat está en modo plan: el último que propuso se puede implementar.
    planning: bool,
    /// El texto de cada elemento y, si lleva formato, el que se le da a Markdown.
    texts: RefCell<HashMap<String, SharedString>>,
    proses: RefCell<HashMap<String, SharedString>>,
    used: RefCell<HashMap<String, Rc<Used>>>,
    works: RefCell<HashMap<String, Rc<Work>>>,
    pub(super) errands: Entity<Errands>,
    /// Las imágenes que se crean en este chat. La conversación de un subagente no las tiene.
    pub(super) studio: Option<Entity<Studio>>,
}

impl EventEmitter<Wish> for Thread {}

impl Thread {
    pub fn new(chat: Entity<Chat>, cwd: String, author: SharedString, cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| MessageScrollerState::new(0, cx));
        cx.observe(&list, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&chat, |thread, _, changed: &Changed, cx| thread.changed(changed, cx)).detach();
        // Una imagen que llega cambia el alto de su fila.
        cx.observe(&Media::of(cx), |thread, _, cx| { thread.list.update(cx, |list, cx| list.remeasure(cx)); cx.notify(); }).detach();
        // Lo que se sabe de un encargo cambia su tarjeta, y puede cambiar su alto.
        let errands = Errands::of(cx);
        cx.observe(&errands, |thread, _, cx| { thread.list.update(cx, |list, cx| list.remeasure(cx)); cx.notify(); }).detach();
        let mut thread = Self { errands, chat, rows: Vec::new(), list, open: HashSet::new(), prose: Prose::new(&cwd), cwd, size: 14., authors: HashMap::new(), labels: HashMap::new(), read_only: false, editing: None, tasks: Default::default(), author, planning: false,
            texts: Default::default(), proses: Default::default(), used: Default::default(), works: Default::default(), studio: None };
        thread.sign(cx);
        thread.plan(cx);
        thread.arrange(&[], cx);
        thread
    }

    /// Enseña también las imágenes que se creen en el chat.
    pub fn draws(&mut self, studio: &Entity<Studio>, cx: &mut Context<Self>) {
        cx.observe(studio, |thread, _, cx| { thread.arrange(&[], cx); thread.list.update(cx, |list, cx| list.remeasure(cx)); }).detach();
        self.studio = Some(studio.clone());
        self.prose = self.reading();
    }

    fn reading(&self) -> Prose { Prose::drawing(&self.cwd, self.studio.as_ref().map(Entity::downgrade)) }

    /// Pone la firma a lo que llegó. Si cambia lo que se sabe de un miembro, a todo.
    fn sign(&mut self, cx: &App) {
        let chat = self.chat.read(cx);
        let (Some(crew), items) = (chat.crew(), &chat.talk.state.items) else { return };
        let authors = crew.authors(&chat.members);
        if authors != self.authors || self.labels.len() > items.len() { self.labels.clear(); self.authors = authors; }
        for id in items.iter().map(ChatItem::id) {
            if self.labels.contains_key(id) { continue; }
            if let Some(author) = owner(id).and_then(|member| self.authors.get(member)) { self.labels.insert(id.into(), author.clone()); }
        }
    }

    /// Pone al día las tareas y el modo. Dice si eso cambia cómo se ven las filas.
    fn plan(&mut self, cx: &App) -> bool {
        let before = (self.tasks.is_empty(), self.planning);
        let chat = self.chat.read(cx);
        let items = &chat.talk.state.items;
        let tasks = match chat.crew() { Some(crew) => { let (tasks, author) = crew.tasks(items); self.author = author; tasks } None => chat_tasks(items, &self.author) };
        self.planning = current_mode(chat) == "plan";
        if *self.tasks != tasks { self.tasks = Rc::new(tasks); }
        before != (self.tasks.is_empty(), self.planning)
    }

    /// La carpeta, la letra y el nombre del perfil pueden cambiar con el chat abierto.
    pub fn configure(&mut self, cwd: String, size: f32, author: SharedString, cx: &mut Context<Self>) {
        if author != self.author && self.chat.read(cx).group.is_none() { self.author = author; self.plan(cx); cx.notify(); }
        if cwd == self.cwd && size == self.size { return; }
        let moved = cwd != self.cwd;
        (self.cwd, self.size) = (cwd, size);
        if moved { self.prose = self.reading(); self.used.borrow_mut().clear(); self.works.borrow_mut().clear(); }
        self.list.update(cx, |list, cx| list.remeasure(cx));
        cx.notify();
    }

    fn changed(&mut self, changed: &Changed, cx: &mut Context<Self>) {
        {
            let chat = self.chat.read(cx);
            let items = &chat.talk.state.items;
            let (mut texts, mut proses, mut used, mut works) = (self.texts.borrow_mut(), self.proses.borrow_mut(), self.used.borrow_mut(), self.works.borrow_mut());
            for item in changed.touched.iter().filter_map(|at| items.get(*at)) { texts.remove(item.id()); proses.remove(item.id()); used.remove(item.id()); }
            // El resumen de una respuesta depende de lo que hay antes de su cierre.
            if let Some(first) = changed.touched.first() { for item in items.iter().skip(*first) { if let ChatItem::Turn(turn) = item { works.remove(&turn.id); } } }
        }
        if changed.whole { self.sign(cx); }
        let tools = changed.whole || changed.touched.iter().any(|at| matches!(self.chat.read(cx).talk.state.items.get(*at), Some(ChatItem::Tool(_))));
        if tools && self.plan(cx) || changed.whole { self.arrange(&changed.touched, cx); }
        else {
            let touched: Vec<usize> = self.rows.iter().enumerate().filter(|(_, row)| changed.touched.iter().any(|item| row.items.contains(item))).map(|(at, _)| at).collect();
            self.list.update(cx, |list, cx| for range in ranges(&touched) { list.remeasure_items(range, cx); });
        }
        cx.notify();
    }

    /// Vuelve a decidir las filas y le cuenta a la lista solo lo que cambió, para que nadie pierda su sitio.
    pub fn arrange(&mut self, touched: &[usize], cx: &mut Context<Self>) {
        let chat = self.chat.read(cx);
        let state = &chat.talk.state;
        let running = chat.talk.working();
        let mut after = rows(&Scene { items: &state.items, labels: &self.labels, provider: chat.provider, running, ended: chat.talk.dead() || chat.talk.extras.setup.is_some(), history: state.history_count,
            tasks: !self.tasks.is_empty(), planning: self.planning, read_only: self.read_only || chat.group.is_some() || matches!(chat.provider, Provider::Trex | Provider::Antigravity), target: None });
        if let Some(studio) = &self.studio { weave(&mut after, studio.read(cx).placed(&state.items, &self.cwd)); }
        let shift = shift(&self.rows, &after, touched);
        let fresh = self.rows.is_empty();
        self.rows = after;
        self.list.update(cx, |list, cx| {
            if fresh { list.reset(shift.with, cx); return; }
            if shift.replaced.is_empty() && shift.replaced.start == list.item_count() { if shift.with > 0 { list.append(shift.with, cx); } }
            else if !shift.replaced.is_empty() || shift.with > 0 { list.splice(shift.replaced.clone(), shift.with, cx); }
            for range in ranges(&shift.remeasure) { list.remeasure_items(range, cx); }
        });
        cx.notify();
    }

    /// Va al final y se queda ahí mientras llegan cosas.
    pub fn follow(&mut self, cx: &mut Context<Self>) { self.list.update(cx, |list, cx| list.scroll_to_end(cx)); }

    /// Lleva la vista a donde salió algo; lo de un subagente se ve en su conversación. `false` si ya no está en el hilo.
    pub fn reveal(&mut self, item: &str, cx: &mut Context<Self>) -> bool {
        if let Some(member) = self.labels.get(item).filter(|author| author.worker).and_then(|author| author.member_id.clone()) { cx.emit(Wish::Member(member)); return true; }
        let Some(at) = self.chat.read(cx).talk.state.items.iter().rposition(|known| known.id() == item) else { return false };
        let Some(row) = self.rows.iter().position(|row| row.items.contains(&at)) else { return false };
        self.list.update(cx, |list, cx| list.scroll_to_item(row, cx))
    }

    /// El mensaje que se está cambiando: se marca en el hilo.
    pub fn edit(&mut self, id: Option<String>, cx: &mut Context<Self>) { self.editing = id; self.list.update(cx, |list, cx| list.remeasure(cx)); cx.notify(); }

    pub fn empty(&self) -> bool { self.rows.is_empty() }

    pub(super) fn is_open(&self, key: &str) -> bool { self.open.contains(key) }

    pub(super) fn toggle(&mut self, key: SharedString, row: usize, cx: &mut Context<Self>) {
        if !self.open.remove(&key) { self.open.insert(key); }
        self.list.update(cx, |list, cx| list.remeasure_items(row..row + 1, cx));
        cx.notify();
    }

    /// Lo que se despliega al pulsar una fila.
    pub(super) fn toggler(&self, key: impl Into<SharedString>, row: usize, cx: &mut Context<Self>) -> Box<Pressed> {
        let key = key.into();
        Box::new(cx.listener(move |thread, _, _, cx| thread.toggle(key.clone(), row, cx)))
    }

    /// El texto de un elemento, sin copiarlo en cada fotograma.
    pub(super) fn text(&self, id: &str, text: &str) -> SharedString {
        self.texts.borrow_mut().entry(id.into()).or_insert_with(|| self.said(id, text).to_string().into()).clone()
    }

    /// El mismo texto listo para Markdown.
    pub(super) fn formatted(&self, id: &str, text: &str) -> SharedString {
        self.proses.borrow_mut().entry(id.into()).or_insert_with(|| tidy(self.said(id, text)).into()).clone()
    }

    /// El plan que se entrega de un agente a otro, sin la marca con la que se encuentra.
    fn said<'a>(&self, id: &str, text: &'a str) -> &'a str {
        let plan = || text.trim().strip_prefix("<trex_plan>")?.strip_suffix("</trex_plan>").map(str::trim);
        if self.labels.contains_key(id) { plan().unwrap_or(text) } else { text }
    }

    pub(super) fn used(&self, tool: &ToolItem) -> Rc<Used> {
        self.used.borrow_mut().entry(tool.id.clone()).or_insert_with(|| {
            let diff = tool.patch.clone().or_else(|| input_diff(&tool.name, &tool.input));
            let events = tool.a11y_events.as_deref().unwrap_or_default();
            Rc::new(Used {
                summary: describe_tool(&tool.name, &tool.input, far::bare(&self.cwd), tool.status == ToolStatus::Running), stats: diff_stats(diff.as_deref()), diff, answer: answer_summary(tool),
                verified: tool.status == ToolStatus::Done && (a11y_verified(&tool.name, tool.output.as_deref()) || !events.is_empty() && events.iter().all(|event| event.outcome == A11yOutcome::Verified)),
            })
        }).clone()
    }

    pub(super) fn work(&self, id: &str, items: &[ChatItem], diff: Option<&str>) -> Rc<Work> {
        self.works.borrow_mut().entry(id.into()).or_insert_with(|| { let summary = summarize_work(items, far::bare(&self.cwd), diff); Rc::new(Work { tree: change_tree(&summary.files), summary }) }).clone()
    }

    pub(super) fn act(&self, action: Value, cx: &mut Context<Self>) { self.chat.update(cx, |chat, cx| chat.act(action, cx)); }

    pub(super) fn answer(&self, item: &str, allowed: bool, remember: bool, cx: &mut Context<Self>) {
        self.act(json!({ "do": "answer", "item": item, "allowed": allowed, "remember": remember, "choices": null }), cx);
        cx.emit(Wish::Answered);
    }

    fn row(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = Look::of(cx);
        let Some(row) = self.rows.get(at).cloned() else { return div().into_any_element() };
        let chat = self.chat.clone();
        // Se lee una vez y se suelta: las tarjetas necesitan `cx` para sus botones.
        let items: Vec<ChatItem> = match row.what { What::Turn { .. } | What::Images { .. } | What::Working | What::Ended => Vec::new(), _ => chat.read(cx).talk.state.items[row.items.clone()].to_vec() };
        let body = match (&row.what, items.first()) {
            (What::User { editable }, Some(ChatItem::User(user))) => self.user(user, *editable, at == 0, look, window, cx),
            (What::Text { origin, actions }, Some(ChatItem::Text(text))) => self.reply(text, origin.as_deref(), *actions, look, window, cx),
            (What::Thinking, Some(ChatItem::Thinking(text))) => self.thinking(at, text, look, cx),
            (What::Tool { whole, implement }, Some(ChatItem::Tool(tool))) => self.tool(at, tool, *whole, *implement, row.closes, look, window, cx),
            (What::Permission, Some(ChatItem::Permission(item))) => self.permission(item, look, cx),
            (What::Notice(notice), Some(item)) => self.notice(at, item, notice, look, cx),
            (What::Turn { from }, _) => self.turn(at, *from, row.items.start, look, cx),
            (What::Commands, _) => self.commands(at, &items, look, window, cx),
            (What::Worker { author, live, attention }, _) => self.worker(at, &items, author, *live, *attention, look, window, cx),
            (What::Images { jobs, under }, _) => self.images(jobs, *under, look, window, cx),
            (What::Working, _) => self.working(look, window, cx),
            (What::Ended, _) => self.ended(look, cx),
            _ => div().into_any_element(),
        };
        // Cada fila deja el hueco de la siguiente; las herramientas seguidas se tocan para que el árbol no se corte.
        div().id(SharedString::from(format!("fila-{}", row.key))).w_full().flex().justify_center().pb(u(if row.closes { 10. } else { 2. })).when(at == 0, |row| row.pt(u(8.)))
            .child(div().w_full().max_w(u(WIDTH)).px(u(SIDE)).child(body)).into_any_element()
    }
}

/// Lo respondido a una pregunta, para la fila plegada: la respuesta si es una, o cuántas.
fn answer_summary(tool: &ToolItem) -> Option<String> {
    if tool.name != "AskUserQuestion" || tool.status == ToolStatus::Running { return None; }
    let answers = answers_of(&tool.input);
    Some(match answers.len() {
        0 if !tool.input.text("response").is_empty() => "Respondiste con un mensaje".into(),
        0 => "Sin respuesta".into(),
        1 => answers[0].1.clone(),
        many => format!("{many} respuestas"),
    })
}

pub(super) fn tone_color(tone: Tone, look: Look) -> Hsla { match tone { Tone::Info => look.dim, Tone::Warn => look.warn, Tone::Error => look.danger } }

impl Render for Thread {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (thread, look, list) = (cx.entity(), Look::of(cx), self.list.clone());
        let away = list.read(cx).is_scrolled_up();
        div().relative().size_full()
            .child(MessageScroller::new("hilo", list.clone(), move |at, window, cx| thread.update(cx, |thread, cx| thread.row(at, window, cx))).jump_button(false).with_bottom_fade(look.app).with_row_style(StyleRefinement::default().pb(px(0.))).size_full())
            // Flota en el margen de lectura: no le quita sitio a nada.
            .when(away, |thread| thread.child(div().absolute().bottom(u(8.)).right(u(16.)).child(tip(press("ir-al-final", "Ir al final", look), "Ir al final").justify_center().size(u(34.)).rounded_full()
                .border_color(look.floating).bg(look.elevated).text_color(look.muted).shadow(shadow(look)).hover(move |button| button.text_color(look.text).border_color(look.strong)).child(icon("arrow-down", 17.))
                .on_click(move |_, _, cx| list.update(cx, |list, cx| list.scroll_to_end(cx))))))
    }
}
