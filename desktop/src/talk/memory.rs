//! La memoria: lo que recuerdan todos los agentes de este proyecto y de la persona. Aquí se revisa lo que guardan, se corrige, se
//! lleva a lo global, se olvida y se recupera de la papelera.
use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Value};
use trex_engine::chat::format::{format_date_time, format_day_month, get_time_format};

use super::items::plain;
use crate::chat::{Changed, Chat};
use crate::git::{answer, Repo, Seen};
use crate::look::{icon, Look, MONO};
use crate::shelf::fold;
use crate::ui::{button, chevron, field, icon_button, off, press, select, tip, u, Choice, Kind, Pressable};

/// Cada cuánto se mira si otro agente guardó algo, y lo que tarda el servidor en ordenar lo que dejó un turno.
const BEAT: Duration = Duration::from_secs(10);
const SETTLE: Duration = Duration::from_millis(2500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Scope { Project, Global }

impl Scope {
    fn name(self) -> &'static str { match self { Scope::Project => "project", Scope::Global => "global" } }
    fn other(self) -> Self { match self { Scope::Project => Scope::Global, Scope::Global => Scope::Project } }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry { scope: Scope, name: String, description: String, kind: String, version: String, modified_ms: u64, flagged: bool, source: Option<String>, project_overview: Option<String> }

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Problem { file: String, reason: String }

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trashed { scope: Scope, file: String, name: String, description: String, deleted_ms: u64 }

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Overview { enabled: bool, memories: Vec<Entry>, problems: Vec<Problem>, trash: Vec<Trashed>, project_dir: String }

#[derive(Deserialize)]
struct Body { body: String }

/// Los tipos de recuerdo: cómo se llaman y para qué son.
const KINDS: [(&str, &str, &str); 4] = [
    ("user", "Persona", "Quién eres y cómo trabajas"),
    ("feedback", "Preferencia", "Correcciones y forma de trabajar"),
    ("project", "Proyecto", "Decisiones y su porqué"),
    ("reference", "Referencia", "Dónde está algo fuera del proyecto"),
];

fn kind_label(kind: &str) -> &str { KINDS.iter().find(|(value, ..)| *value == kind).map_or(kind, |(_, label, _)| label) }

/// El nombre de archivo de un título libre: «Estilo de commits» → «estilo-de-commits».
fn memory_name(title: &str) -> String {
    let mut name = String::new();
    for letter in fold(title).chars() {
        if letter.is_ascii_alphanumeric() || letter == '_' { name.push(letter); } else if !name.is_empty() && !name.ends_with('-') { name.push('-'); }
    }
    name.trim_end_matches('-').chars().take(64).collect()
}

/// Con la primera letra en mayúscula.
fn titled(text: &str) -> String { let mut letters = text.chars(); letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect()) }

fn matches(text: &str, query: &str) -> bool { let text = fold(text); fold(query).split_whitespace().all(|word| text.contains(word)) }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shelf { Of(Scope), Trash }

/// Un recuerdo que se escribe: nuevo si no tiene de dónde salió.
struct Draft { scope: Scope, kind: SharedString, from: Option<Entry>, title: Entity<InputState>, summary: Entity<InputState>, body: Entity<TextareaState> }

pub struct Memory {
    repo: Entity<Repo>,
    search: Entity<InputState>,
    overview: Option<Overview>,
    trouble: Option<SharedString>,
    busy: bool,
    shelf: Shelf,
    /// El recuerdo desplegado, por ámbito y nombre.
    open: Option<(Scope, String)>,
    bodies: HashMap<(Scope, String), SharedString>,
    draft: Option<Draft>,
    asked: u64,
    working: bool,
}

impl Memory {
    pub fn new(chat: &Entity<Chat>, repo: Entity<Repo>, seen: Seen, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar en memoria"));
        cx.subscribe(&search, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify(); }).detach();
        // Los agentes guardan durante sus turnos: el panel se pone al día solo.
        cx.subscribe(chat, |memory, chat, _: &Changed, cx| {
            let working = chat.read(cx).talk.working();
            if !std::mem::replace(&mut memory.working, working) || working { return; }
            cx.spawn(async move |memory, cx| { cx.background_executor().timer(SETTLE).await; let _ = memory.update(cx, |memory: &mut Memory, cx| memory.refresh(cx)); }).detach();
        }).detach();
        cx.spawn(async move |memory, cx| loop {
            cx.background_executor().timer(BEAT).await;
            if memory.update(cx, |memory: &mut Memory, cx| if seen(cx) && !memory.busy { memory.refresh(cx); }).is_err() { return; }
        }).detach();
        let working = chat.read(cx).talk.working();
        let mut memory = Self { repo, search, overview: None, trouble: None, busy: false, shelf: Shelf::Of(Scope::Project), open: None, bodies: HashMap::new(), draft: None, asked: 0, working };
        memory.refresh(cx);
        memory
    }

    fn project(&self, cx: &App) -> String { self.repo.read(cx).cwd.clone() }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let (asked, read) = (self.asked, crate::link::run("memory_overview", json!({ "project": self.project(cx) }), cx));
        cx.spawn(async move |memory, cx| {
            let read = answer::<Overview>(read).await;
            let _ = memory.update(cx, |memory, cx| {
                if memory.asked != asked { return; }
                match read {
                    Ok(next) => {
                        // Lo leído de uno que cambió ya no vale.
                        let same = |at: &(Scope, String)| { let version = |all: &Overview| all.memories.iter().find(|entry| (entry.scope, &entry.name) == (at.0, &at.1)).map(|entry| entry.version.clone()); memory.overview.as_ref().and_then(version) == version(&next) };
                        let stale: Vec<_> = memory.bodies.keys().filter(|at| !same(at)).cloned().collect();
                        if memory.overview.as_ref() == Some(&next) { return; }
                        for at in stale { memory.bodies.remove(&at); }
                        memory.overview = Some(next);
                        if let Some(at) = memory.open.clone().filter(|at| !memory.bodies.contains_key(at)) { memory.read(at, cx); }
                    }
                    Err(why) => memory.trouble = Some(format!("No se pudo leer la memoria: {why}").into()),
                }
                cx.notify();
            });
        }).detach();
    }

    fn read(&mut self, at: (Scope, String), cx: &mut Context<Self>) {
        let read = crate::link::run("memory_read", json!({ "project": self.project(cx), "scope": at.0.name(), "name": at.1 }), cx);
        cx.spawn(async move |memory, cx| {
            let read = answer::<Body>(read).await;
            let _ = memory.update(cx, |memory, cx| {
                match read { Ok(read) => { memory.bodies.insert(at, read.body.into()); } Err(why) => memory.trouble = Some(format!("No se pudo leer «{}»: {why}", at.1).into()) }
                cx.notify();
            });
        }).detach();
    }

    /// Una orden que cambia la memoria. `after` se hace si salió bien.
    fn act(&mut self, command: &str, args: Value, cx: &mut Context<Self>, after: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        (self.busy, self.trouble) = (true, None);
        let mut all = json!({ "project": self.project(cx) });
        if let (Some(all), Value::Object(args)) = (all.as_object_mut(), args) { all.extend(args); }
        let done = crate::link::run(command, all, cx);
        cx.spawn(async move |memory, cx| {
            let done = answer::<Value>(done).await;
            let _ = memory.update(cx, |memory, cx| {
                memory.busy = false;
                match done { Ok(_) => { after(memory, cx); memory.refresh(cx); } Err(why) => memory.trouble = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn toggle(&mut self, at: (Scope, String), cx: &mut Context<Self>) {
        if self.open.as_ref() == Some(&at) { self.open = None; } else { self.open = Some(at.clone()); self.read(at, cx); }
        cx.notify();
    }

    fn write(&mut self, scope: Scope, from: Option<Entry>, window: &mut Window, cx: &mut Context<Self>) {
        let (kind, summary, body) = match &from {
            Some(entry) => (entry.kind.clone(), entry.description.clone(), self.bodies.get(&(entry.scope, entry.name.clone())).map(ToString::to_string).unwrap_or_default()),
            None => (if scope == Scope::Global { "user" } else { "project" }.to_string(), String::new(), String::new()),
        };
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Estilo de commits"));
        let summary = cx.new(|cx| InputState::new(window, cx).default_value(summary));
        let body = cx.new(|cx| TextareaState::new(window, cx).placeholder("El hecho y su porqué.\n**Why:** …\n**How to apply:** …").auto_grow(6, 14).default_value(body));
        for line in [&title, &summary] { cx.subscribe_in(line, window, |memory, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::PressEnter { .. }) { memory.save(window, cx); }).detach(); }
        let first = if from.is_none() { title.focus_handle(cx) } else { summary.focus_handle(cx) };
        window.focus(&first, cx);
        self.draft = Some(Draft { scope, kind: kind.into(), from, title, summary, body });
        self.trouble = None;
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.as_ref().filter(|_| !self.busy) else { return };
        let name = draft.from.as_ref().map_or_else(|| memory_name(&draft.title.read(cx).value()), |entry| entry.name.clone());
        let (summary, body) = (draft.summary.read(cx).value().to_string(), draft.body.read(cx).value().to_string());
        let missing = if name.is_empty() { Some("Pon un título con letras o números.") } else if summary.trim().is_empty() { Some("Escribe el resumen.") } else if body.trim().is_empty() { Some("Escribe el contenido.") } else { None };
        if let Some(why) = missing { self.trouble = Some(why.into()); cx.notify(); return; }
        let (scope, at) = (draft.scope, (draft.scope, name.clone()));
        let args = json!({ "scope": scope.name(), "name": name, "kind": draft.kind, "description": summary, "body": body, "version": draft.from.as_ref().map(|entry| &entry.version) });
        // Lo guardado puede no casar con lo que se buscaba.
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        self.act("memory_write", args, cx, move |memory, _| {
            (memory.draft, memory.shelf, memory.open) = (None, Shelf::Of(scope), Some(at.clone()));
            memory.bodies.insert(at, body.into());
        });
    }

    // --- Lo que se ve -----------------------------------------------------------------------

    fn form(&self, draft: &Draft, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let label = move |text: &'static str| div().flex().flex_col().gap(u(4.)).text_size(u(11.)).text_color(look.muted).child(text);
        let (fresh, page, body) = (draft.from.is_none(), cx.entity(), draft.body.focus_handle(cx).contains_focused(window, cx));
        let kinds = KINDS.map(|(value, label, hint)| Choice::new(value, label).detail(hint)).to_vec();
        let scopes = vec![Choice::new("project", "Este proyecto"), Choice::new("global", "Global (todos los proyectos)")];
        let to = page.clone();
        div().flex().flex_col().gap(u(8.)).px(u(8.)).pt(u(4.)).pb(u(10.))
            .when(fresh, |form| form.child(label("Título").child(field(&draft.title, "Título", look, window, cx).text_color(look.text))))
            .child(label("Resumen (una línea: decide cuándo es relevante)").child(field(&draft.summary, "Resumen", look, window, cx).text_color(look.text)))
            .child(div().flex().gap(u(8.))
                .when(draft.from.as_ref().is_none_or(|entry| entry.project_overview.is_none()), |row| row.child(label("Tipo").flex_1().min_w_0().child(select("tipo-de-recuerdo", "Tipo", kinds, &draft.kind, 0., look, move |kind, _, cx| page.update(cx, |memory, cx| { if let Some(draft) = &mut memory.draft { draft.kind = kind; } cx.notify(); })))))
                .when(fresh, |row| row.child(label("Ámbito").flex_1().min_w_0().child(select("ambito-de-recuerdo", "Ámbito", scopes, draft.scope.name(), 0., look, move |scope, _, cx| to.update(cx, |memory, cx| { if let Some(draft) = &mut memory.draft { draft.scope = if scope == "global" { Scope::Global } else { Scope::Project }; } cx.notify(); }))))))
            .child(label("Contenido").child(div().min_h(u(96.)).rounded(u(12.)).border_1().border_color(if body { look.accent_strong } else { look.border }).bg(look.surface).text_color(look.text)
                .child(Textarea::new(&draft.body).appearance(false).bordered(false).p_0().font_family(MONO).text_size(u(11.)).line_height(relative(1.5)).aria_label("Contenido"))))
            .child(div().flex().flex_wrap().gap(u(6.)).child(off(button("guardar-recuerdo", "Guardar", Kind::Primary, look), self.busy).when(!self.busy, |button| button.on_click(cx.listener(|memory, _, window, cx| memory.save(window, cx)))))
                .child(button("cancelar-recuerdo", "Cancelar", Kind::Plain, look).on_click(cx.listener(|memory, _, _, cx| { (memory.draft, memory.trouble) = (None, None); cx.notify(); }))))
    }

    fn detail(&self, entry: &Entry, at: &(Scope, String), look: Look, cx: &mut Context<Self>) -> Div {
        let (body, busy) = (self.bodies.get(at), self.busy);
        let own = json!({ "scope": entry.scope.name(), "name": entry.name, "version": entry.version });
        let action = |id: &str, mark: &str, label: &'static str| off(press(SharedString::from(format!("{id}-{}-{}", entry.scope.name(), entry.name)), label, look), busy)
            .gap(u(4.)).min_h(u(28.)).px(u(10.)).rounded(u(12.)).border_color(look.border).bg(look.surface).text_size(u(12.)).font_weight(FontWeight::MEDIUM).hover(move |button| button.bg(look.hover).border_color(look.strong)).child(icon(mark, 13.)).child(label);
        let send = |button: Pressable, command: &'static str, args: Value, after: fn(&mut Memory, Scope), cx: &mut Context<Self>| { let scope = entry.scope; button.when(!busy, |button| button.on_click(cx.listener(move |memory, _, _, cx| memory.act(command, args.clone(), cx, move |memory, _| after(memory, scope))))) };
        let mut moving = own.clone();
        moving["to"] = json!(entry.scope.other().name());
        let editing = entry.clone();
        let when = [entry.source.as_ref().map(|source| format!("Guardado por {source}")), Some(format_date_time(entry.modified_ms, get_time_format()))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        div().flex().flex_col().gap(u(8.)).px(u(8.)).pt(u(4.)).pb(u(10.)).text_size(u(11.)).line_height(relative(1.5))
            .when(entry.flagged, |detail| detail.child(div().flex().gap(u(6.)).text_color(look.warn).child(icon("alert", 13.).mt(u(2.))).child(div().min_w_0().child("Posibles instrucciones. Los agentes no podrán leerlas hasta que las apruebes."))))
            .child(div().text_color(look.muted).child(entry.description.clone()))
            .child(div().id("contenido-del-recuerdo").max_h(u(260.)).overflow_y_scroll().px(u(10.)).py(u(8.)).rounded(u(10.)).bg(look.inset).child(match body { Some(body) => plain(format!("recuerdo-{}-{}", at.0.name(), at.1), body.clone()).into_any_element(), None => div().child("Cargando…").into_any_element() }))
            .child(div().text_color(look.dim).child(when))
            .child(div().flex().flex_wrap().gap(u(6.))
                .when(entry.flagged, |row| row.child(send(action("aprobar", "check", "Aprobar"), "memory_approve", own.clone(), |_, _| {}, cx)))
                .child(off(action("editar", "pencil", "Editar"), body.is_none() && !busy).when(!busy && body.is_some(), |button| button.on_click(cx.listener(move |memory, _, window, cx| memory.write(editing.scope, Some(editing.clone()), window, cx)))))
                .when(!entry.flagged && entry.project_overview.is_none(), |row| row.child(send(action("mover", "globe", if entry.scope == Scope::Project { "Hacer global" } else { "Solo este proyecto" }), "memory_move", moving, |memory, scope| { memory.open = None; memory.shelf = Shelf::Of(scope.other()); }, cx)))
                .child(send(action("olvidar", "trash", "Olvidar"), "memory_forget", own, |memory, _| memory.open = None, cx)))
    }

    fn item(&self, entry: &Entry, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let at = (entry.scope, entry.name.clone());
        let (open, locked) = (self.open.as_ref() == Some(&at), self.draft.is_some());
        let title = entry.project_overview.clone().unwrap_or_else(|| titled(&entry.name.split(['-', '_']).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")));
        let kind = format!("{} · {}", if entry.project_overview.is_some() { "Ficha del proyecto" } else { kind_label(&entry.kind) }, format_day_month(entry.modified_ms));
        let own = self.draft.as_ref().filter(|draft| draft.from.as_ref().is_some_and(|from| (from.scope, &from.name) == (at.0, &at.1)));
        let inside = open.then(|| match own { Some(draft) => self.form(draft, look, window, cx), None => self.detail(entry, &at, look, cx) });
        let over = look.text.opacity(0.05);
        div().relative().flex().flex_col()
            .child(press(SharedString::from(format!("recuerdo-de-{}-{}", at.0.name(), at.1)), format!("{title}, {kind}"), look).aria_expanded(open).w_full().min_h(u(56.)).gap(u(10.)).p(u(8.)).rounded(u(12.)).when(open, |row| row.bg(over)).when(locked, |row| row.cursor_default())
                .when(!locked, |row| row.hover(move |row| row.bg(over)).on_click(cx.listener(move |memory, _, _, cx| memory.toggle(at.clone(), cx))))
                .when(entry.flagged, |row| row.child(icon("alert", 15.).text_color(look.muted)))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.)).child(div().truncate().font_weight(FontWeight::MEDIUM).child(title)).child(div().truncate().text_size(u(11.)).text_color(look.dim).child(kind))).child(chevron(open, 12., look.muted)))
            .children(inside)
            // La marca de lo que está por revisar recorre todo el recuerdo.
            .when(entry.flagged, |row| row.child(div().absolute().left_0().top_0().bottom_0().w(u(2.)).bg(look.warn)))
    }
}

fn section(title: &'static str, count: usize, look: Look) -> Div {
    div().mt(u(8.)).mb(u(12.)).flex().flex_col().child(div().mx(u(8.)).mb(u(6.)).flex().items_baseline().gap(u(8.)).text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).text_color(look.muted).child(title)
        .when(count > 0, |head| head.child(div().font_weight(FontWeight::MEDIUM).text_color(look.dim).child(count.to_string()))))
}

fn nothing(text: &'static str, look: Look) -> AnyElement { div().id("memoria-vacia").role(Role::Status).aria_label(text).mx(u(8.)).text_size(u(11.)).text_color(look.dim).child(text).into_any_element() }

/// Lo que no es un recuerdo que se abre: un archivo que no se leyó o algo de la papelera.
fn line(name: &str, text: &str, under: Option<String>, look: Look) -> Div {
    div().flex_1().min_w_0().text_color(look.muted).child(StyledText::new(format!("{name} {text}")).with_highlights([(0..name.len(), HighlightStyle { color: Some(look.text), font_weight: Some(FontWeight::MEDIUM), ..Default::default() })]))
        .children(under.map(|under| div().text_color(look.dim).child(under)))
}

impl Render for Memory {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (query, writing, busy) = (self.search.read(cx).value().to_string(), self.draft.is_some(), self.busy);
        let overview = self.overview.clone();
        let found: Vec<Entry> = overview.iter().flat_map(|all| &all.memories)
            .filter(|entry| matches(&format!("{} {} {}", entry.project_overview.as_ref().unwrap_or(&entry.name), entry.description, self.bodies.get(&(entry.scope, entry.name.clone())).map_or("", |body| body)), &query)).cloned().collect();
        let trash: Vec<Trashed> = overview.iter().flat_map(|all| &all.trash).filter(|entry| matches(&format!("{} {}", entry.name, entry.description), &query)).cloned().collect();
        let count = |scope| found.iter().filter(|entry| !entry.flagged && entry.scope == scope).count();
        let (here, everywhere, gone) = (count(Scope::Project), count(Scope::Global), trash.len());

        let folder = overview.as_ref().filter(|_| crate::far::server_of(&self.project(cx)).is_none()).map(|all| all.project_dir.clone());
        let add = if self.shelf == Shelf::Of(Scope::Global) { Scope::Global } else { Scope::Project };
        let bar = div().flex_none().flex().items_center().gap(u(4.)).px(u(12.)).pt(u(4.)).pb(u(8.))
            .child(div().flex_1().min_w_0().child(field(&self.search, "Buscar en la memoria", look, window, cx).h(u(35.)).gap(u(6.)).pl(u(9.)).when(writing, |field| field.opacity(0.55)).child(div())))
            .child(off(icon_button("nuevo-recuerdo", "plus", "Nuevo recuerdo", 28., look), busy || writing).when(!busy && !writing, |button| button.on_click(cx.listener(move |memory, _, window, cx| { (memory.open, memory.shelf) = (None, Shelf::Of(add)); memory.write(add, None, window, cx); }))))
            .children(folder.map(|folder| off(icon_button("carpeta-de-memoria", "folder", "Abrir carpeta de memoria", 28., look), busy).when(!busy, |button| button.on_click(move |_, _, cx| crate::files::open(&folder, cx)))));

        let tab = |id: &'static str, label: String, shelf: Shelf, inside: Vec<AnyElement>, cx: &mut Context<Self>| {
            let on = self.shelf == shelf;
            press(id, label, look).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).gap(u(6.)).min_h(u(32.)).px(u(10.)).py(u(4.)).rounded(u(10.)).text_color(if on { look.text } else { look.muted }).when(on, |tab| tab.bg(look.selected)).when(writing, |tab| tab.cursor_default())
                .when(!writing, |tab| tab.hover(move |tab| tab.bg(look.selected).text_color(look.text)).on_click(cx.listener(move |memory, _, _, cx| { memory.shelf = shelf; cx.notify(); }))).children(inside)
        };
        let small = |count: usize| div().font_family(MONO).text_size(u(11.)).text_color(look.muted).child(count.to_string()).into_any_element();
        let scopes = div().id("ambito-de-memoria").role(Role::Group).aria_label("Ámbito de memoria").flex_none().flex().gap(u(3.)).px(u(12.)).pt(u(2.)).pb(u(6.))
            .child(tab("memoria-proyecto", format!("Proyecto {here}"), Shelf::Of(Scope::Project), vec!["Proyecto".into_any_element(), small(here)], cx))
            .child(tab("memoria-global", format!("Global {everywhere}"), Shelf::Of(Scope::Global), vec!["Global".into_any_element(), small(everywhere)], cx))
            .child(tip(tab("memoria-papelera", format!("Papelera, {gone} recuerdos"), Shelf::Trash, std::iter::once(icon("trash", 15.).into_any_element()).chain((gone > 0).then(|| small(gone))).collect(), cx), "Papelera"));

        let mut inside: Vec<AnyElement> = Vec::new();
        let none = if query.trim().is_empty() { None } else { Some("Sin coincidencias.") };
        match self.shelf {
            Shelf::Of(scope) => {
                if let Some(draft) = self.draft.as_ref().filter(|draft| draft.from.is_none()) { inside.push(section("Nuevo recuerdo", 0, look).child(self.form(draft, look, window, cx)).into_any_element()); }
                let rows: Vec<_> = found.iter().filter(|entry| !entry.flagged && entry.scope == scope).map(|entry| self.item(entry, look, window, cx).into_any_element()).collect();
                if rows.is_empty() { inside.extend(overview.is_some().then(|| nothing(none.unwrap_or("Sin recuerdos en este ámbito."), look))); } else { inside.extend(rows); }
                let flagged: Vec<_> = found.iter().filter(|entry| entry.flagged).map(|entry| self.item(entry, look, window, cx)).collect();
                if !flagged.is_empty() { inside.push(section("Por revisar", flagged.len(), look).children(flagged).into_any_element()); }
            }
            // Lo tirado va después de lo que no se pudo leer.
            Shelf::Trash => {}
        }
        if let Some(problems) = overview.as_ref().map(|all| &all.problems).filter(|problems| !problems.is_empty()) {
            inside.push(section("No se pudieron leer", problems.len(), look).children(problems.iter().map(|problem| div().flex().items_start().gap(u(8.)).px(u(8.)).py(u(6.)).text_size(u(11.)).child(icon("alert", 13.).mt(u(2.)).text_color(look.warn)).child(line(&problem.file, &problem.reason, None, look)))).into_any_element());
        }
        if self.shelf == Shelf::Trash {
            if trash.is_empty() { inside.push(nothing(none.unwrap_or("Papelera vacía."), look)); }
            for entry in &trash {
                let under = format!("{}{}", format_date_time(entry.deleted_ms, get_time_format()), if entry.scope == Scope::Global { " · global" } else { "" });
                let args = json!({ "scope": entry.scope.name(), "file": entry.file });
                inside.push(div().flex().items_start().gap(u(8.)).px(u(8.)).py(u(6.)).text_size(u(11.)).child(line(&entry.name, &entry.description, Some(under), look))
                    .child(off(press(SharedString::from(format!("recuperar-{}-{}", entry.scope.name(), entry.file)), format!("Recuperar {}", entry.name), look), busy).flex_none().gap(u(4.)).min_h(u(28.)).px(u(10.)).rounded(u(12.)).border_color(look.border).bg(look.surface).text_size(u(12.)).font_weight(FontWeight::MEDIUM)
                        .hover(move |button| button.bg(look.hover)).child(icon("rotate", 13.)).child("Recuperar").when(!busy, |button| button.on_click(cx.listener(move |memory, _, _, cx| memory.act("memory_restore", args.clone(), cx, |_, _| {}))))).into_any_element());
            }
        }

        let scroll = match self.shelf { Shelf::Of(Scope::Project) => "memoria-del-proyecto", Shelf::Of(Scope::Global) => "memoria-de-todos", Shelf::Trash => "memoria-tirada" };
        div().flex_initial().min_h_0().min_w_0().flex().flex_col().text_size(u(13.)).line_height(relative(1.45)).text_color(look.text).child(bar)
            .when(overview.as_ref().is_some_and(|all| !all.enabled), |panel| panel.child(div().flex_none().mx(u(16.)).mb(u(8.)).px(u(10.)).py(u(8.)).rounded(u(10.)).border_1().border_color(look.warn_tint.edge).bg(look.warn_tint.back).text_size(u(11.)).line_height(relative(1.5)).text_color(look.warn).child("La memoria está desactivada en Configuración → Asistentes → Memoria.")))
            .children(self.trouble.clone().map(|why| div().id("fallo-de-memoria").role(Role::Alert).aria_label(why.clone()).flex_none().mx(u(16.)).mb(u(8.)).text_size(u(11.)).line_height(relative(1.5)).text_color(look.danger).child(why)))
            .child(scopes).child(div().id(scroll).flex_initial().min_h_0().overflow_y_scroll().px(u(8.)).pb(u(8.)).flex().flex_col().children(inside))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_title_becomes_a_file_name_without_accents_or_odd_marks() {
        assert_eq!(["Estilo de commits", "  ¡Años y Ñandúes!  ", "snake_case 2", "¿?", &"a".repeat(80)].map(memory_name), ["estilo-de-commits".to_string(), "anos-y-nandues".into(), "snake_case-2".into(), String::new(), "a".repeat(64)]);
    }

    #[test]
    fn searching_asks_for_every_word_and_ignores_accents() {
        assert!(matches("Decisión del servidor", "SERVIDOR decision"));
        assert!(!matches("Decisión del servidor", "servidor web"));
        assert!(matches("lo que sea", "  "));
    }

    #[test]
    fn a_name_is_read_as_a_title() { assert_eq!((titled("estilo de commits"), titled("ñu"), titled("")), ("Estilo de commits".into(), "Ñu".into(), String::new())); }
}
