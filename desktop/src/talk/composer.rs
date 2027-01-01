//! El sitio donde se escribe: el texto con sus citas, los adjuntos, las órdenes que resuelve el propio chat y cuándo se
//! entrega un mensaje. Los menús están en `menus.rs`, las sugerencias en `suggest.rs` y el uso en `usage.rs`.
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::input::{Enter, Escape, IndentInline, InputEvent, MoveDown, MoveUp, OutdentInline, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::commands::{insert_trigger, local_command, parse_command};
use trex_engine::chat::format::get_time_format;
use trex_engine::chat::models::{context_percent, context_tokens_label, current_model, effort_label, fast_speed, model_name, shown_usage, supported_efforts};
use trex_engine::chat::plan_usage::reset_label;
use trex_engine::chat::questions::{pending_text_question, text_question_answer};
use trex_engine::chat::references::{base_name, file_kind_label, format_bytes, insert_image_references, remove_image_reference, split_attached_files, ReferenceKind};
use trex_engine::chat::{ChatItem, Decision, PermissionItem, QuestionChoice};
use trex_engine::session::Provider;

use super::attach::{content, is_picture, prepare, Draft, Paper, Shot, MAX_FILES, MAX_IMAGES};
use super::dictate::Dictating;
use super::items::number;
use super::markdown::file_badge;
use super::menus::{modes, Menu};
use super::question::{Answered, Question};
use super::studio::Studio;
use super::suggest::Hints;
use super::thread::WIDTH;
use super::viewer::{self, Seen};
use super::waiting::Waiting;
use crate::chat::Chat;
use crate::clock::now;
use crate::far;
use crate::files;
use crate::git::branches::Branches;
use crate::git::Repo;
use crate::home::{agent_name, product, Home};
use crate::look::{icon, Look};
use crate::ui::{icon_button, low_shadow, off, press, scratch, tip, u};

/// Lo que cuenta a quien lo enseña.
pub enum Told {
    /// Se mandó algo: el hilo va al final.
    Sent,
    /// El mensaje que se está cambiando.
    Editing(Option<String>),
}

/// Cuándo se entrega lo que se escribe con el asistente trabajando. `Queue`: cuando él decida leerlo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When { Auto, After, Queue, Now }

/// De dónde sale una imagen que se adjunta.
enum Source { File(PathBuf), Pasted(Vec<u8>) }

/// Por debajo de este ancho los permisos se quedan en el icono; del segundo, además, se aprieta todo.
pub(super) const TIGHT: f32 = 400.;
const NARROW: f32 = 290.;

/// El mensaje que se cambia y lo que había escrito antes de empezar.
struct Editing { id: String, before: Draft }

pub struct Composer {
    pub(super) chat: Entity<Chat>,
    pub(super) home: Entity<Home>,
    pub(super) field: Entity<TextareaState>,
    shots: Vec<Shot>,
    papers: Vec<Paper>,
    next: u64,
    editing: Option<Editing>,
    /// Un mensaje de camino al servidor.
    sending: bool,
    /// Cuándo entregar el siguiente, si se eligió otra cosa que lo de siempre. Vale para la respuesta en curso.
    pub(super) when: Option<When>,
    turn: Option<String>,
    pub(super) menu: Option<Menu>,
    /// Los modelos que no son los principales.
    pub(super) others: bool,
    pub(super) hints: Hints,
    question: Option<Entity<Question>>,
    /// La pregunta escrita como texto que ya se contestó o se omitió.
    dismissed: Option<String>,
    waiting: Entity<Waiting>,
    /// El alto de la caja: los menús se abren por encima de ella.
    height: Rc<Cell<Pixels>>,
    /// Lo que mide de ancho, en puntos de diseño: en un panel estrecho el pie se queda con los iconos.
    pub(super) wide: Rc<Cell<f32>>,
    /// El modo de trabajo al que se vuelve al poner en marcha un plan.
    work_mode: Option<String>,
    pub(super) repo: Entity<Repo>,
    pub(super) branches: Option<Entity<Branches>>,
    pub(super) studio: Option<Entity<Studio>>,
    pub(super) voice: Dictating,
}

impl EventEmitter<Told> for Composer {}

impl Composer {
    pub fn new(chat: Entity<Chat>, home: Entity<Home>, repo: Entity<Repo>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextareaState::new(window, cx).placeholder("Escribe un mensaje…").auto_grow(1, 10).submit_on_enter(true));
        cx.observe_in(&chat, window, |composer, _, window, cx| composer.heard(window, cx)).detach();
        cx.observe(&home, |_, _, cx| cx.notify()).detach();
        cx.observe(&repo, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&field, window, |composer, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => composer.send(None, window, cx),
            InputEvent::Change => composer.written(cx),
            _ => {}
        }).detach();
        // El cursor también decide qué se sugiere.
        cx.observe(&field, |composer, _, cx| composer.suggest(cx)).detach();
        let waiting = cx.new(|cx| Waiting::new(chat.clone(), window, cx));
        let mut composer = Self { chat, home, field, shots: Vec::new(), papers: Vec::new(), next: 0, editing: None, sending: false, when: None, turn: None, menu: None, others: false, hints: Hints::default(),
            question: None, dismissed: None, waiting, height: Rc::new(Cell::new(px(130.))), wide: Rc::new(Cell::new(600.)), work_mode: None, repo, branches: None, studio: None, voice: Dictating::default() };
        composer.listen(window, cx);
        composer.heard(window, cx);
        composer
    }

    /// Desde aquí se piden imágenes y se pregunta antes de crearlas.
    pub fn draws(&mut self, studio: &Entity<Studio>, cx: &mut Context<Self>) {
        cx.observe(studio, |_, _, cx| cx.notify()).detach();
        self.studio = Some(studio.clone());
    }

    /// Cabe otra imagen en el mensaje.
    pub fn takes_picture(&self, cx: &App) -> bool { !self.locked(cx) && self.shots.len() < MAX_IMAGES }

    /// Adjunta una imagen que ya está leída.
    pub fn attach_picture(&mut self, name: &str, bytes: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        if self.takes_picture(cx) { self.add_pictures(vec![(name.into(), Source::Pasted(bytes))], window, cx); }
        self.focus(window, cx);
    }

    /// Las adjuntas que pueden servir de referencia.
    pub fn pictures(&self) -> Vec<(SharedString, std::sync::Arc<Image>)> { self.shots.iter().filter_map(|shot| Some((shot.name.clone(), shot.image.clone()?))).filter(|(_, image)| matches!(image.format(), ImageFormat::Png | ImageFormat::Jpeg)).collect() }

    /// Deja el cursor listo para escribir o, si hay una pregunta, para contestarla.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(question) = &self.question { question.update(cx, |question, cx| question.focus(window, cx)); return; }
        let field = self.field.focus_handle(cx);
        window.focus(&field, cx);
    }

    /// Añade algo a lo que se está escribiendo, sin perderlo.
    pub fn append(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.text(cx);
        let text = if before.trim().is_empty() { text.to_string() } else { format!("{before}\n\n{text}") };
        self.field.update(cx, |field, cx| field.set_value(text, window, cx));
        self.focus(window, cx);
    }

    /// Lo que cambió en el chat puede traer una pregunta, acabar el turno o traer más que sugerir.
    fn heard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self.chat.read(cx);
        let state = &chat.talk.state;
        let turn = state.pending_message_ids.first().cloned();
        if turn != self.turn { (self.turn, self.when) = (turn, None); }
        let mode = self.mode(cx);
        if mode != "plan" { self.work_mode = Some(mode); }
        let asked = self.asked(cx);
        if asked.as_ref().map(|item| item.id.as_str()) != self.question.as_ref().map(|question| question.read(cx).item.id.as_str()) {
            let (agent, size) = (agent_name(self.chat.read(cx).provider), self.home.read(cx).number("fontSize", 14.));
            // Quien estaba escribiendo contesta sin mover las manos; a quien está en otro sitio no se le quita el foco.
            let here = self.field.focus_handle(cx).contains_focused(window, cx) || self.question.as_ref().is_some_and(|question| question.focus_handle(cx).contains_focused(window, cx));
            self.question = asked.map(|item| {
                let question = cx.new(|cx| Question::new(item, agent, size, window, cx));
                cx.subscribe_in(&question, window, |composer, question, answered: &Answered, window, cx| { let item = question.read(cx).item.clone(); composer.answer(&item, answered, window, cx); }).detach();
                question
            });
            if here { self.focus(window, cx); }
        }
        self.suggest(cx);
        cx.notify();
    }

    /// La pregunta que espera respuesta: la que hizo con su herramienta o, si no la usó, la que dejó escrita con viñetas.
    fn asked(&self, cx: &App) -> Option<PermissionItem> {
        let items = &self.chat.read(cx).talk.state.items;
        let native = items.iter().rev().filter_map(ChatItem::as_permission).find(|item| item.state == Decision::Pending && item.tool_name == "AskUserQuestion");
        if native.is_some() || self.editing.is_some() { return native.cloned(); }
        pending_text_question(items).filter(|item| self.dismissed.as_ref() != Some(&item.id))
    }

    fn answer(&mut self, item: &PermissionItem, answered: &Answered, window: &mut Window, cx: &mut Context<Self>) {
        let choices: Option<&Vec<QuestionChoice>> = answered.0.as_ref();
        if item.id.starts_with("text-question:") {
            self.dismissed = Some(item.id.clone());
            let text = choices.map(|choices| text_question_answer(choices)).unwrap_or_default();
            if !text.is_empty() { self.chat.update(cx, |chat, cx| chat.act(json!({ "do": "write", "message": { "text": text } }), cx)); }
        } else {
            let action = json!({ "do": "answer", "item": item.id, "allowed": choices.is_some(), "remember": false, "choices": choices });
            self.chat.update(cx, |chat, cx| chat.act(action, cx));
        }
        self.question = None;
        self.focus(window, cx);
        cx.emit(Told::Sent);
        cx.notify();
    }

    // --- El texto y sus adjuntos ------------------------------------------------------------

    pub(super) fn text(&self, cx: &App) -> String { self.field.read(cx).value().to_string() }

    pub(super) fn draft(&self, cx: &App) -> Draft { Draft { text: self.text(cx), shots: self.shots.clone(), papers: self.papers.clone() } }

    /// Las citas que se escriben o se deshacen se vuelven a reconocer.
    fn written(&mut self, cx: &mut Context<Self>) {
        let text = self.text(cx);
        self.typed(&text);
        self.field.update(cx, |field, cx| { let _ = field.set_tokens(content(&text, self.shots.len(), self.papers.len()), cx); });
        if text.is_empty() { self.hints.reopen(); }
        self.suggest(cx);
        cx.notify();
    }

    /// Pone un texto con el cursor donde se diga. Se puede deshacer.
    pub(super) fn write(&mut self, text: &str, selection: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let marked = content(text, self.shots.len(), self.papers.len());
        self.field.update(cx, |field, cx| {
            if field.value() != text { field.replace_all(text.to_string(), window, cx); }
            let _ = field.set_tokens(marked, cx);
            field.set_selected_range(selection, cx);
        });
        cx.notify();
    }

    fn put(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        (self.shots, self.papers) = (draft.shots, draft.papers);
        // Los de un mensaje ya enviado vienen como los conoce su equipo.
        let near = self.chat.read(cx).id.clone();
        for paper in self.papers.iter_mut().filter(|paper| !paper.moving) { paper.path = far::beside(&near, &paper.path); }
        let end = draft.text.len();
        self.write(&draft.text, end..end, window, cx);
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.shots, self.papers) = (Vec::new(), Vec::new());
        self.hints.reopen();
        self.field.update(cx, |field, cx| field.set_value("", window, cx));
        cx.notify();
    }

    pub(super) fn fail(&self, why: impl Into<SharedString>, cx: &mut Context<Self>) { let why = why.into(); self.chat.update(cx, |chat, cx| chat.fail(why, cx)); }

    fn id(&mut self) -> u64 { self.next += 1; self.next }

    /// Cita lo que se adjunta en el sitio del cursor.
    fn cite(&mut self, kind: ReferenceKind, first: usize, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (text, selection) = { let field = self.field.read(cx); (field.value(), field.selected_range()) };
        let (text, selection) = insert_image_references(&text, selection, first, count, kind);
        self.write(&text, selection, window, cx);
    }

    /// Lo que llega arrastrado, pegado o elegido: las imágenes se ven en el chat y el resto va como archivo.
    pub fn attach(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if self.locked(cx) { return; }
        let (pictures, others): (Vec<_>, Vec<_>) = paths.iter().cloned().partition(|path| is_picture(path));
        self.add_pictures(pictures.into_iter().map(|path| (path.file_name().unwrap_or_default().to_string_lossy().into_owned(), Source::File(path))).collect(), window, cx);
        self.add_files(others, window, cx);
        self.focus(window, cx);
    }

    fn add_pictures(&mut self, mut sources: Vec<(String, Source)>, window: &mut Window, cx: &mut Context<Self>) {
        let (first, room) = (self.shots.len(), MAX_IMAGES - self.shots.len());
        if sources.len() > room { self.fail(format!("Puedes adjuntar hasta {MAX_IMAGES} imágenes por mensaje."), cx); sources.truncate(room); }
        if sources.is_empty() { return; }
        let count = sources.len();
        for (name, source) in sources {
            let id = self.id();
            self.shots.push(Shot { id, name: name.clone().into(), image: None });
            cx.spawn_in(window, async move |composer, cx| {
                let path = if let Source::File(path) = &source { Some(path.clone()) } else { None };
                let made = cx.background_executor().spawn(async move {
                    let bytes = match source { Source::File(path) => std::fs::read(&path).map_err(|error| format!("No se pudo leer «{name}»: {error}"))?, Source::Pasted(bytes) => bytes };
                    prepare(bytes, &name)
                }).await;
                let _ = composer.update_in(cx, |composer, window, cx| match (made, path) {
                    (Ok(image), _) => { if let Some(shot) = composer.shots.iter_mut().find(|shot| shot.id == id) { shot.image = Some(image); cx.notify(); } }
                    // Una imagen que no se puede enseñar (dañada o muy grande) se adjunta como archivo.
                    (Err(_), Some(path)) => if composer.remove(id, window, cx) { composer.add_files(vec![path], window, cx); },
                    (Err(why), None) => if composer.remove(id, window, cx) { composer.fail(why, cx); },
                });
            }).detach();
        }
        self.cite(ReferenceKind::Image, first, count, window, cx);
    }

    fn add_files(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let first = self.papers.len();
        let mut fresh: Vec<(String, u64)> = Vec::new();
        for path in paths {
            let shown = path.to_string_lossy().into_owned();
            if self.papers.iter().any(|paper| paper.path == shown) || fresh.iter().any(|(path, _)| *path == shown) { continue; }
            match std::fs::metadata(&path) {
                Ok(info) if !info.is_dir() => fresh.push((shown, info.len())),
                _ => self.fail(format!("«{}» no es un archivo que se pueda adjuntar.", base_name(&shown)), cx),
            }
        }
        let room = MAX_FILES - first;
        if fresh.len() > room { self.fail(format!("Puedes adjuntar hasta {MAX_FILES} archivos por mensaje."), cx); fresh.truncate(room); }
        let count = fresh.len();
        if count == 0 { return; }
        let near = self.chat.read(cx).id.clone();
        let moving = far::server_of(&near).is_some();
        for (path, size) in fresh {
            let id = self.id();
            if moving { self.carry(id, &path, &near, window, cx); }
            self.papers.push(Paper { id, name: base_name(&path).to_string().into(), path, size: Some(size), moving });
        }
        self.cite(ReferenceKind::File, first, count, window, cx);
    }

    /// El chat trabaja en otro equipo: el archivo se le manda y se adjunta el que queda allí.
    fn carry(&self, id: u64, path: &str, near: &str, window: &mut Window, cx: &mut Context<Self>) {
        let sent = files::send(path.into(), near, cx);
        cx.spawn_in(window, async move |composer, cx| {
            let sent = sent.await;
            let _ = composer.update_in(cx, |composer, window, cx| match sent {
                // El mensaje que se dejó a medias para cambiar otro también lo espera.
                Ok(there) => { let before = composer.editing.as_mut().map(|editing| &mut editing.before.papers); if let Some(paper) = composer.papers.iter_mut().chain(before.into_iter().flatten()).find(|paper| paper.id == id) { (paper.path, paper.moving) = (there, false); cx.notify(); } }
                Err(why) => { if let Some(editing) = &mut composer.editing { editing.before.papers.retain(|paper| paper.id != id); } composer.remove(id, window, cx); composer.fail(why, cx); }
            });
        }).detach();
    }

    /// Quita un adjunto con sus citas y renumera las demás.
    fn remove(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (kind, at, total) = if let Some(at) = self.shots.iter().position(|shot| shot.id == id) { let total = self.shots.len(); self.shots.remove(at); (ReferenceKind::Image, at, total) }
            else if let Some(at) = self.papers.iter().position(|paper| paper.id == id) { let total = self.papers.len(); self.papers.remove(at); (ReferenceKind::File, at, total) }
            else { return false };
        let (text, selection) = { let field = self.field.read(cx); (field.value(), field.selected_range()) };
        let (text, selection) = remove_image_reference(&text, selection, at, total, kind);
        self.write(&text, selection, window, cx);
        true
    }

    /// Lo que se pega: archivos o una imagen se adjuntan. Si también hay texto (una tabla copiada), va el texto.
    fn paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let entries = item.entries();
        if let Some(paths) = entries.iter().find_map(|entry| if let ClipboardEntry::ExternalPaths(paths) = entry { Some(paths.paths().to_vec()) } else { None }) { self.attach(&paths, window, cx); return true; }
        if entries.iter().any(|entry| matches!(entry, ClipboardEntry::String(text) if !text.text().is_empty())) { return false; }
        let pictures: Vec<_> = entries.iter().filter_map(|entry| if let ClipboardEntry::Image(image) = entry { Some(("imagen".to_string(), Source::Pasted(image.bytes.clone()))) } else { None }).collect();
        if pictures.is_empty() { return false; }
        if !self.locked(cx) { self.add_pictures(pictures, window, cx); }
        true
    }

    pub(super) fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Adjuntar".into()) });
        cx.spawn_in(window, async move |composer, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let _ = composer.update_in(cx, |composer, window, cx| composer.attach(&paths, window, cx));
        }).detach();
    }

    /// Escribe el disparador de unas sugerencias donde esté el cursor.
    pub(super) fn trigger(&mut self, char: char, window: &mut Window, cx: &mut Context<Self>) {
        let (text, caret) = { let field = self.field.read(cx); (field.value(), field.selected_range().start) };
        let next = insert_trigger(&text, caret, char);
        self.hints.reopen();
        self.write(&next.text, next.caret..next.caret, window, cx);
        self.focus(window, cx);
        self.suggest(cx);
    }

    // --- Cambiar lo que ya se mandó ---------------------------------------------------------

    pub fn edit(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat.read(cx).talk.working() || self.sending { return; }
        let Some(message) = self.chat.read(cx).talk.state.items.iter().filter_map(ChatItem::as_user).find(|user| user.id == id).cloned() else { return };
        let (text, files) = split_attached_files(&message.text);
        let Some(draft) = Draft::of(&message, text, files, || self.id()) else { self.fail("Las imágenes originales no están disponibles.", cx); return };
        self.stop_dictating(cx);
        let before = match self.editing.take() { Some(editing) => editing.before, None => self.draft(cx) };
        self.editing = Some(Editing { id: id.into(), before });
        self.hints.reopen();
        self.put(draft, window, cx);
        self.focus(window, cx);
        cx.emit(Told::Editing(Some(id.into())));
    }

    pub(super) fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else { return };
        self.stop_dictating(cx);
        self.put(editing.before, window, cx);
        cx.emit(Told::Editing(None));
    }

    /// Manda otra vez lo mismo, como un mensaje nuevo.
    pub fn resend(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self.chat.read(cx);
        if chat.talk.working() || self.sending || self.waits(cx) { return; }
        let Some(message) = chat.talk.state.items.iter().filter_map(ChatItem::as_user).find(|user| user.id == id).cloned() else { return };
        let Some(draft) = Draft::of(&message, message.text.clone(), Vec::new(), || self.id()) else { self.fail("Las imágenes originales no están disponibles.", cx); return };
        if self.editing.is_some() { self.stop_editing(window, cx); }
        self.deliver(json!({ "do": "write", "message": { "text": draft.text, "images": draft.images() } }), None, window, cx);
    }

    /// Pone en marcha el plan que se propuso, con el modo de trabajo de antes.
    pub fn implement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.work_mode.clone().unwrap_or_else(|| super::menus::usual_mode(self.chat.read(cx).provider).into());
        self.chat.update(cx, |chat, cx| chat.act(json!({ "do": "mode", "value": mode }), cx));
        self.deliver(json!({ "do": "write", "message": { "text": "Implementa el plan." } }), None, window, cx);
    }

    // --- Enviar -----------------------------------------------------------------------------

    /// Hay mensajes esperando a que el asistente los lea.
    pub(super) fn waits(&self, cx: &App) -> bool {
        let queue = &self.chat.read(cx).talk.queue.snapshot;
        !queue.messages.is_empty() || queue.receipt.is_some() || !queue.outbox.is_empty()
    }

    /// Un mensaje cambiado va de camino.
    pub(super) fn resending(&self) -> bool { self.sending && self.editing.is_some() }

    fn locked(&self, cx: &App) -> bool { self.question.is_some() || self.resending() || self.held(cx) }

    /// No admite nada ahora: una sala o un equipo que prepara una entrega o espera a que lo revisen, o un chat al que le falta el
    /// contexto de otro.
    pub(super) fn held(&self, cx: &App) -> bool { let chat = self.chat.read(cx); chat.carried.is_some() || chat.crew().is_some_and(|crew| crew.locked()) }

    /// Hay una pregunta esperando: no se escribe hasta contestarla.
    pub(super) fn asks(&self) -> bool { self.question.is_some() }

    /// Se puede elegir cuándo llega lo que se escriba.
    pub(super) fn can_choose_when(&self, cx: &App) -> bool { (self.chat.read(cx).talk.working() || self.waits(cx)) && self.editing.is_none() && self.question.is_none() }

    /// Las formas de entregar un mensaje: `Queue` sola si el asistente no admite otra cosa.
    pub(super) fn deliveries(&self, cx: &App) -> (Vec<When>, bool) {
        let chat = self.chat.read(cx);
        let interrupts = matches!(chat.provider, Provider::Trex | Provider::Antigravity);
        let automatic = self.home.read(cx).settings_of(&chat.id).auto_deliver_messages && chat.group.is_none();
        (if automatic { vec![When::Auto, When::After, When::Now] } else if interrupts { vec![When::Queue] } else { vec![When::Queue, When::Now] }, interrupts)
    }

    pub(super) fn delivery(&self, cx: &App) -> When { let (ways, _) = self.deliveries(cx); self.when.filter(|when| ways.contains(when)).unwrap_or(ways[0]) }

    fn send_label(&self, cx: &App) -> &'static str {
        if self.editing.is_some() { return "Guardar y regenerar"; }
        if !self.can_choose_when(cx) { return "Enviar"; }
        match self.delivery(cx) {
            When::Queue => "Añadir a la cola",
            When::After => "Enviar cuando termine",
            When::Auto => "Entregar durante la tarea",
            When::Now if self.deliveries(cx).1 && self.chat.read(cx).talk.working() => "Interrumpir y enviar",
            When::Now => "Enviar ahora",
        }
    }

    /// Manda lo escrito, o `text` si se elige una orden de las sugerencias.
    pub(super) fn send(&mut self, text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let mut draft = self.draft(cx);
        if !self.sending && self.question.is_none() && !draft.preparing() && !self.held(cx) && self.flush(&text, window, cx) { return; }
        if let Some(text) = text { draft.text = text; }
        if self.sending || self.question.is_some() || draft.empty() || draft.preparing() || self.held(cx) { return; }
        let trimmed = draft.text.trim().to_string();
        if let Some(editing) = &self.editing {
            if self.chat.read(cx).talk.working() { return; }
            let text = trex_engine::chat::references::with_attached_files(&trimmed, &draft.files());
            let action = json!({ "do": "edit", "id": editing.id, "message": { "text": text, "images": draft.images(), "previews": draft.previews() } });
            self.change(action, window, cx);
            return;
        }
        let command = if draft.shots.is_empty() && draft.papers.is_empty() { parse_command(&trimmed) } else { None };
        if let Some(command) = command { if self.run(&command.name, &command.args, cx) { self.clear(window, cx); cx.emit(Told::Sent); return; } }
        if !self.chat.read(cx).talk.queue.ready { self.fail("Espera a que termine de cargar la cola antes de enviar el mensaje.", cx); return; }
        let when = if self.can_choose_when(cx) { self.delivery(cx) } else { When::Auto };
        self.when = None;
        self.clear(window, cx);
        let awaited = (when == When::Auto && self.chat.read(cx).talk.working()).then(|| trex_engine::chat::references::with_attached_files(&trimmed, &draft.files()));
        self.deliver(json!({ "do": "write", "message": { "text": trimmed, "images": draft.images(), "files": draft.files(), "when": match when { When::Now => "now", When::After => "after", _ => "usual" } } }), Some(draft), window, cx);
        if let Some(text) = awaited { self.waiting.update(cx, |waiting, cx| waiting.expect(text, cx)); }
    }

    /// Lo lleva al servidor. Si no lo acepta, lo escrito vuelve a su sitio.
    pub(super) fn deliver(&mut self, action: Value, draft: Option<Draft>, window: &mut Window, cx: &mut Context<Self>) {
        self.sending = true;
        self.chat.update(cx, |chat, cx| { chat.trouble = None; cx.notify(); });
        let answer = self.chat.read(cx).ask(action);
        cx.emit(Told::Sent);
        cx.spawn_in(window, async move |composer, cx| {
            let answer = answer.await;
            let _ = composer.update_in(cx, |composer, window, cx| {
                composer.sending = false;
                if let Ok(Err(why)) = answer {
                    if let Some(draft) = draft { if composer.draft(cx).empty() { composer.put(draft, window, cx); } }
                    composer.fail(why, cx);
                }
                cx.notify();
            });
        }).detach();
    }

    /// Cambia un mensaje y vuelve a lo que se estaba escribiendo.
    fn change(&mut self, action: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.sending = true;
        let answer = self.chat.read(cx).ask(action);
        cx.emit(Told::Sent);
        cx.spawn_in(window, async move |composer, cx| {
            let answer = answer.await;
            let _ = composer.update_in(cx, |composer, window, cx| {
                composer.sending = false;
                match answer {
                    Ok(Err(why)) => {
                        composer.fail(why, cx);
                        let there = composer.editing.as_ref().is_some_and(|editing| composer.chat.read(cx).talk.state.items.iter().any(|item| item.id() == editing.id));
                        if !there { composer.editing = None; cx.emit(Told::Editing(None)); }
                    }
                    _ => composer.stop_editing(window, cx),
                }
                cx.notify();
            });
        }).detach();
    }

    fn halt(&self, cx: &mut Context<Self>) { self.chat.update(cx, |chat, cx| chat.act(json!({ "do": "interrupt" }), cx)); }

    // --- Las órdenes que resuelve el chat ----------------------------------------------------

    pub(super) fn act(&self, action: Value, cx: &mut Context<Self>) { self.chat.update(cx, |chat, cx| chat.act(action, cx)); }

    fn notice(&self, text: impl Into<String>, cx: &mut Context<Self>) { self.act(json!({ "do": "notice", "tone": "info", "text": text.into() }), cx); }

    /// `false` si no es cosa suya: va al asistente como un mensaje.
    pub(super) fn run(&mut self, name: &str, args: &str, cx: &mut Context<Self>) -> bool {
        let chat = self.chat.read(cx);
        let Some(local) = local_command(chat.provider, name) else { return false };
        let state = &chat.talk.state;
        let (model, choice) = (state.model.as_deref(), state.model_choice.as_deref());
        let wanted = args.trim().to_lowercase();
        let speed = fast_speed(&state.models, model, choice).cloned();
        match local {
            "clear" | "new" => {
                if !chat.talk.queue.ready { self.notice("Espera a que termine de cargar la cola antes de empezar otra conversación.", cx); }
                else if self.waits(cx) { self.notice("Lee o cancela los mensajes en cola antes de empezar otra conversación.", cx); }
                else { self.stop_dictating(cx); self.act(json!({ "do": "reset" }), cx); }
            }
            "model" => match state.models.iter().find(|model| !wanted.is_empty() && (model.value.to_lowercase() == wanted || model.display_name.to_lowercase() == wanted)).map(|model| model.value.clone()) {
                Some(value) => self.act(json!({ "do": "model", "value": value }), cx),
                None => self.open(Menu::Model, cx),
            },
            "effort" => {
                let efforts = supported_efforts(&state.models, model, choice);
                if efforts.contains(&wanted.as_str()) { self.act(json!({ "do": "effort", "value": wanted }), cx); }
                else if !efforts.is_empty() { self.open(Menu::Effort, cx); }
                else if speed.is_some() { self.open(Menu::Settings, cx); }
                else { self.notice("El modelo elegido no tiene niveles de esfuerzo.", cx); }
            }
            "fast" => {
                let Some(speed) = speed else { self.notice("El modelo elegido no tiene velocidad rápida.", cx); return true };
                let fast = match wanted.as_str() { "on" | "si" | "sí" => true, "off" | "no" => false, _ => !state.fast };
                if fast != state.fast { self.act(json!({ "do": "fast", "value": fast }), cx); }
                self.notice(if fast { format!("Velocidad rápida activada: {}", speed.hint) } else { "Velocidad estándar.".into() }, cx);
            }
            "permissions" => self.open(Menu::Settings, cx),
            "status" => self.notice(self.status(cx), cx),
            name => self.act(json!({ "do": "command", "name": name, "args": args }), cx),
        }
        true
    }

    fn status(&self, cx: &App) -> String {
        let chat = self.chat.read(cx);
        let state = &chat.talk.state;
        let (model, choice) = (state.model.as_deref(), state.model_choice.as_deref());
        let name = current_model(&state.models, model, choice).map(model_name).or_else(|| state.model.clone()).unwrap_or_else(|| "sin datos".into());
        let usage = shown_usage(state);
        let mode = self.mode(cx);
        let mut lines = vec![format!("Estado de {}", product(chat.provider)), format!("Modelo: {name}")];
        if let Some(effort) = &state.effort { lines.push(format!("Esfuerzo: {}", effort_label(effort))); }
        if fast_speed(&state.models, model, choice).is_some() { lines.push(format!("Velocidad: {}", if state.fast { "rápida" } else { "estándar" })); }
        lines.push(format!("Permisos: {}", modes(chat.provider, &chat.talk.extras, &mode).into_iter().find(|option| option.value == mode).map_or(mode.clone(), |option| option.label)));
        if let Some(usage) = &usage { lines.push(format!("Contexto: {}{}", context_tokens_label(usage), context_percent(Some(usage)).map(|percent| format!(" ({} %)", percent.round())).unwrap_or_default())); }
        for window in state.plan.iter().flat_map(|plan| &plan.windows) { lines.push(format!("{}: {} %{}", window.label, window.percent, reset_label(window.resets_at, now(), get_time_format()).map(|reset| format!(" ({reset})")).unwrap_or_default())); }
        if let Some(session) = &state.session_id { lines.push(format!("Conversación: {session}")); }
        lines.join("\n")
    }

    // --- Teclas -----------------------------------------------------------------------------

    fn on_up(&mut self, _: &MoveUp, _: &mut Window, cx: &mut Context<Self>) { if self.hints.step(-1) { cx.stop_propagation(); cx.notify(); } }
    fn on_down(&mut self, _: &MoveDown, _: &mut Window, cx: &mut Context<Self>) { if self.hints.step(1) { cx.stop_propagation(); cx.notify(); } }
    fn on_enter(&mut self, action: &Enter, window: &mut Window, cx: &mut Context<Self>) { if !action.shift && self.pick(None, false, window, cx) { cx.stop_propagation(); } }

    /// Con sugerencias, el tabulador elige y entra en las carpetas; sin ellas, pasa al siguiente control.
    fn on_tab(&mut self, _: &IndentInline, window: &mut Window, cx: &mut Context<Self>) { if !self.pick(None, true, window, cx) { window.focus_next(cx); } cx.stop_propagation(); }
    fn on_back_tab(&mut self, _: &OutdentInline, window: &mut Window, cx: &mut Context<Self>) { window.focus_prev(cx); cx.stop_propagation(); }

    fn on_escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if self.hints.dismiss() {} else if self.editing.is_some() { if !self.sending { self.stop_editing(window, cx); } } else if self.chat.read(cx).talk.working() { self.halt(cx); } else { return; }
        cx.stop_propagation();
        cx.notify();
    }

    // --- Cómo se ve --------------------------------------------------------------------------

    fn placeholder(&self, cx: &App) -> &'static str {
        if !self.chat.read(cx).talk.working() { return self.chat.read(cx).crew().map_or("Escribe un mensaje…", |crew| crew.placeholder()); }
        match self.delivery(cx) { When::Queue => "Añade un mensaje a la cola…", When::After => "Escribe para el siguiente turno…", _ => "Envía una indicación…" }
    }

    fn attached(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.shots.is_empty() && self.papers.is_empty() { return None; }
        let locked = self.sending;
        let away = |id: u64, name: String, cx: &mut Context<Self>| off(press(SharedString::from(format!("quitar-{id}")), name, look), locked).absolute().top(u(-6.)).right(u(-6.)).size(u(22.)).justify_center().rounded_full().border_color(look.strong).bg(look.elevated).text_color(look.muted).opacity(0.)
            .group_hover(SharedString::from(format!("adjunto-{id}")), |button| button.opacity(1.)).focus_visible(move |button| button.opacity(1.).border_color(look.accent_strong)).hover(move |button| button.text_color(look.text)).child(icon("close", 11.))
            .when(!locked, |button| button.on_click(cx.listener(move |composer, _, window, cx| { composer.remove(id, window, cx); composer.focus(window, cx); })));
        let mut cards: Vec<AnyElement> = Vec::new();
        for (at, shot) in self.shots.iter().enumerate() {
            let label = format!("{}: {}", at + 1, shot.name);
            let view = tip(press(SharedString::from(format!("imagen-{}", shot.id)), format!("Ver imagen {label}"), look), format!("[Imagen {}] · {}", at + 1, shot.name)).size_full().justify_center().rounded(u(16.));
            let view = match &shot.image {
                Some(image) => view.child(img(image.clone()).size_full().rounded(u(15.)).object_fit(ObjectFit::Cover)).on_click(cx.listener(move |composer, _, window, cx| {
                    let ready: Vec<_> = composer.shots.iter().enumerate().filter_map(|(at, shot)| Some((at, Seen { name: format!("Imagen {} · {}", at + 1, shot.name).into(), image: shot.image.clone()?, path: None }))).collect();
                    let place = ready.iter().position(|(of, _)| *of == at).unwrap_or(0);
                    viewer::show(ready.into_iter().map(|(_, seen)| seen).collect(), place, window, cx);
                })),
                None => view.child(scratch(SharedString::from(format!("prepara-{}", shot.id)), 18., look.muted, window, cx)),
            };
            cards.push(div().id(SharedString::from(format!("adjunto-{}", shot.id))).group(SharedString::from(format!("adjunto-{}", shot.id))).relative().flex_none().size(u(52.)).rounded(u(16.)).border_1().border_color(look.border).bg(look.inset)
                .child(view).child(number(at + 1).absolute().bottom(u(4.)).left(u(4.))).child(away(shot.id, format!("Quitar imagen {label}"), cx)).into_any_element());
        }
        for (at, paper) in self.papers.iter().enumerate() {
            let label = format!("{}: {}", at + 1, paper.name);
            let detail = [Some(if paper.moving { "Enviando".into() } else { file_kind_label(&paper.name).to_string() }), paper.size.map(format_bytes)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let open = paper.path.clone();
            let view = tip(press(SharedString::from(format!("archivo-{}", paper.id)), format!("Abrir archivo {label}"), look), format!("[Archivo {}] · {}", at + 1, far::bare(&paper.path))).h_full().gap(u(10.)).pl(u(12.)).pr(u(14.)).rounded(u(16.))
                .child(div().relative().flex_none().child(file_badge(&paper.name, false, look)).child(number(at + 1).absolute().right(u(-6.)).bottom(u(-5.)).min_w(u(16.)).h(u(16.))))
                .child(div().min_w_0().flex().flex_col().gap(u(2.)).child(div().truncate().text_size(u(12.)).font_weight(FontWeight::MEDIUM).child(paper.name.clone())).child(div().truncate().text_size(u(11.)).text_color(look.dim).child(detail)))
                .on_click(move |_, _, cx| files::open(&open, cx));
            cards.push(div().id(SharedString::from(format!("adjunto-{}", paper.id))).group(SharedString::from(format!("adjunto-{}", paper.id))).relative().flex_none().max_w(u(230.)).h(u(52.)).rounded(u(16.)).border_1().border_color(look.border).bg(look.inset).hover(move |card| card.border_color(look.strong))
                .child(view).child(away(paper.id, format!("Quitar archivo {label}"), cx)).into_any_element());
        }
        Some(div().id("adjuntos").flex().gap(u(8.)).mb(u(10.)).pt(u(6.)).pr(u(8.)).pb(u(4.)).overflow_x_scroll().children(cards))
    }

    fn writing(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let size = self.home.read(cx).number("fontSize", 14.) + 4.;
        let locked = self.locked(cx);
        let composer = cx.entity();
        div().px(u(23.)).pt(u(20.)).flex().flex_col()
            .when(self.editing.is_some(), |form| form.child(div().id("edicion").role(Role::Status).flex().items_center().gap(u(10.)).mb(u(10.)).pl(u(12.)).pr(u(6.)).py(u(6.)).rounded(u(12.)).bg(look.accent_soft).text_size(u(12.)).child(icon("pencil", 14.).text_color(look.accent_strong))
                .child(div().flex_1().min_w_0().flex().flex_wrap().gap_x(u(8.)).child(div().font_weight(FontWeight::SEMIBOLD).child("Editar mensaje")).child(div().text_color(look.muted).child("Regenera las respuestas desde este punto")))
                .child(off(icon_button("cancelar-edicion", "close", "Cancelar edición (Esc)", 28., look), self.sending).when(!self.sending, |button| button.on_click(cx.listener(|composer, _, window, cx| { composer.stop_editing(window, cx); composer.focus(window, cx); }))))))
            .children(self.attached(look, window, cx))
            .children(self.dictation_line(look, cx))
            .child(div().relative().capture_action(cx.listener(Self::on_up)).capture_action(cx.listener(Self::on_down)).capture_action(cx.listener(Self::on_enter)).capture_action(cx.listener(Self::on_tab)).capture_action(cx.listener(Self::on_back_tab)).capture_action(cx.listener(Self::on_escape))
                .child(Textarea::new(&self.field).appearance(false).bordered(false).p_0().text_size(u(size)).line_height(relative(1.45)).readonly(locked).aria_label(format!("Mensaje para {}", agent_name(self.chat.read(cx).provider)))
                    .on_paste(move |item, window, cx| composer.update(cx, |composer, cx| composer.paste(item, window, cx)))
                    .token(move |piece, _, _| div().px(u(4.)).rounded(u(5.)).bg(if piece.is_selected() { look.accent.opacity(0.3) } else { look.text.opacity(0.12) }).text_color(look.text).child(piece.token().text().trim_matches(['[', ']']).to_string())))
                .children(self.provisional(look, cx)))
    }

    fn controls(&mut self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let working = self.chat.read(cx).talk.working();
        let (empty, preparing) = { let draft = self.draft(cx); (draft.empty(), draft.preparing()) };
        let ready = self.chat.read(cx).talk.queue.ready && !self.held(cx);
        let round = |id: &'static str, label: &'static str, back: Hsla, ink: Hsla| press(id, label, look).size(u(38.)).justify_center().rounded_full().bg(back).text_color(ink);
        let dictating = self.is_dictating(cx);
        let microphone = if self.question.is_some() { None } else { self.microphone(empty, self.locked(cx), look, cx) };
        let last = if self.question.is_some() { None } else if working && empty && !dictating && self.editing.is_none() {
            Some(tip(round("parar", "Detener", look.text, look.app), "Detener (Esc)").hover(move |button| button.bg(look.text.opacity(0.86))).child(icon("stop", 15.)).on_click(cx.listener(|composer, _, _, cx| composer.halt(cx))))
        } else {
            let label = self.send_label(cx);
            let stuck = empty && !dictating || preparing || self.sending || self.voice.flushing || !ready || (self.editing.is_some() && working);
            let button = tip(round("enviar", label, if stuck { look.hover } else { look.accent }, if stuck { look.dim } else { look.accent_ink }), label);
            let button = if self.sending || self.voice.flushing { button.child(scratch("enviando", 17., look.muted, window, cx)) } else { button.child(icon("arrow-up", 18.)) };
            Some(if stuck { button.cursor_default() } else { button.hover(move |button| button.bg(look.accent_strong)).on_click(cx.listener(|composer, _, window, cx| { composer.send(None, window, cx); composer.focus(window, cx); })) })
        };
        let chooses = self.can_choose_when(cx) && !empty && !dictating;
        let (side, gap) = if self.wide.get() < NARROW { (10., 2.) } else { (16., 7.) };
        // Lo que queda para el nombre del modelo quitando los botones.
        let room = if self.wide.get() < TIGHT { (self.wide.get() - side * 2. - gap * 2. - 8. - 34. - 34. - 80. - if chooses { 38. } else { 0. } - if microphone.is_some() { 42. } else { 0. }).max(34.) } else { 280. };
        div().flex().items_center().justify_between().gap(u(8.)).px(u(side)).pt(u(18.)).pb(u(15.))
            .child(div().flex().items_center().gap(u(gap)).min_w_0().child(self.more_menu(look, cx)).child(self.model_menu(room, look, cx)).child(self.settings_menu(look, cx)))
            .child(div().flex().flex_none().items_center().gap(u(4.)).child(self.usage_menu(look, cx)).children(microphone).when(chooses, |row| row.child(self.delivery_menu(look, cx))).children(last))
    }

    /// Dónde empieza un menú: por encima de la caja, para no tapar lo que se escribe.
    pub(super) fn above(&self, window: &Window) -> Pixels { self.height.get() - window.rem_size() / 14. * 49. + px(8.) }
}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &App) -> FocusHandle { self.field.focus_handle(cx) }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let placeholder = self.placeholder(cx);
        if self.field.read(cx).presentation().placeholder() != placeholder { self.field.update(cx, |field, cx| field.set_placeholder(placeholder, window, cx)); }
        let trouble = self.chat.read(cx).trouble.clone();
        let (height, wide, me) = (self.height.clone(), self.wide.clone(), cx.weak_entity());
        let body = match &self.question { Some(question) => question.clone().into_any_element(), None => self.writing(look, window, cx).into_any_element() };
        div().w_full().flex().flex_col().items_center().pb(u(16.)).px(u(24.))
            .child(div().w_full().max_w(u(WIDTH)).flex().flex_col().items_start()
                .children(trouble.map(|trouble| div().id("aviso").role(Role::Alert).w_full().mb(u(8.)).pl(u(12.)).pr(u(6.)).py(u(6.)).flex().items_center().gap(u(8.)).rounded(u(12.)).border_1().border_color(look.warn_tint.edge).bg(look.elevated).text_size(u(12.)).text_color(look.warn).child(icon("alert", 14.))
                    .child(div().flex_1().min_w_0().child(trouble)).child(icon_button("cerrar-aviso", "close", "Cerrar aviso", 24., look).on_click(cx.listener(|composer, _, _, cx| composer.chat.update(cx, |chat, cx| { chat.trouble = None; cx.notify(); }))))))
                .child(self.waiting.clone()))
            .child(div().id("compositor").relative().w_full().max_w(u(WIDTH)).flex().flex_col().rounded(u(22.)).border_1().border_color(look.edge).bg(look.elevated).shadow(low_shadow(look))
                .on_mouse_down(MouseButton::Left, cx.listener(|composer, _, window, cx| if composer.question.is_none() && composer.menu.is_none() { composer.focus(window, cx); window.prevent_default(); }))
                .child(canvas(move |bounds, window, cx| {
                    height.set(bounds.size.height);
                    let now = f32::from(bounds.size.width) / f32::from(window.rem_size()) * 14.;
                    // Solo se vuelve a dibujar si cambia algo del pie: con sitio de sobra da igual el ancho.
                    if (wide.replace(now).min(TIGHT) - now.min(TIGHT)).abs() > 0.5 { let me = me.clone(); cx.defer(move |cx| { let _ = me.update(cx, |_, cx| cx.notify()); }); }
                }, |_, _, _, _| {}).absolute().size_full())
                .children(self.consent(look, window, cx))
                .children(self.suggestions(look, cx))
                .child(body)
                .child(self.controls(look, window, cx)))
    }
}
