//! Skills: lo que los asistentes aprenden y comparten, con sus propuestas por revisar. De `SkillSettings.tsx`. Se guarda en el momento.
use std::collections::BTreeMap;

use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use trex_engine::chat::format::{format_date_time, TimeFormat};

use super::draft::Draft;
use super::parts::{self, action, input, labelled, Name};
use crate::link;
use crate::look::{icon, Look, MONO};
use crate::over::{self, Ask};
use crate::ui::{chevron, icon_button, off, press, select, u, Choice, Kind};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Revision { kind: String, description: String, body: String, reason: String, #[serde(default)] source: String, #[serde(default)] created_ms: u64 }

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Entry { version: String, #[serde(default)] paused: bool, current: Option<Revision>, pending: Option<Revision>, previous: Option<Revision> }

#[derive(Debug, Default, Deserialize)]
struct Shelf { mode: String, #[serde(default)] project: BTreeMap<String, Entry>, #[serde(default)] global: BTreeMap<String, Entry> }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Scope { Project, Global }

impl Scope {
    fn label(self) -> &'static str { match self { Self::Project => "Proyecto", Self::Global => "Global" } }
    fn word(self) -> &'static str { match self { Self::Project => "project", Self::Global => "global" } }
}

#[derive(Clone)]
struct Row { name: String, scope: Scope, entry: Entry }

impl Row { fn key(&self) -> String { format!("{}/{}", self.scope.word(), self.name) } }

fn kind_of(kind: &str) -> &'static str { if kind == "rule" { "Regla" } else { "Procedimiento" } }

impl Shelf {
    fn rows(&self) -> Vec<Row> { [(Scope::Project, &self.project), (Scope::Global, &self.global)].into_iter().flat_map(|(scope, all)| all.iter().map(move |(name, entry)| Row { name: name.clone(), scope, entry: entry.clone() })).collect() }

    /// Las que casan con lo escrito; primero las que esperan una decisión.
    fn matching(&self, query: &str) -> Vec<Row> {
        let query = query.trim().to_lowercase();
        let about = |revision: &Option<Revision>| revision.as_ref().map(|revision| revision.description.clone()).unwrap_or_default();
        let mut rows: Vec<Row> = self.rows().into_iter().filter(|row| [&row.name, &about(&row.entry.current), &about(&row.entry.pending), row.scope.label()].join(" ").to_lowercase().contains(&query)).collect();
        rows.sort_by_key(|row| row.entry.pending.is_none());
        rows
    }

    /// Una global con otra igual en el proyecto: manda la del proyecto.
    fn shadowed(&self, row: &Row) -> bool { row.scope == Scope::Global && self.project.get(&row.name).is_some_and(|local| local.current.is_some() && !local.paused) }
}

/// El archivo con el que otros programas leen una skill.
fn markdown(name: &str, revision: &Revision) -> String { format!("---\nname: {}\ndescription: {}\n---\n\n{}\n", json!(name), json!(revision.description.trim()), revision.body.trim()) }

/// Minúsculas sin acentos, números y guiones entre palabras.
fn valid_name(name: &str) -> bool { name.len() <= 64 && !name.is_empty() && name.split('-').all(|word| !word.is_empty() && word.chars().all(|letter| letter.is_ascii_lowercase() || letter.is_ascii_digit())) }

struct Editor { version: Option<String>, scope: Scope, rule: bool, name: Entity<InputState>, when: Entity<InputState>, body: Entity<TextareaState>, why: Entity<InputState> }

pub struct Skills { project: String, shelf: Option<Shelf>, busy: bool, trouble: Option<SharedString>, told: Option<&'static str>, open: String, old: bool, search: Entity<InputState>, editor: Option<Editor>, asked: u64, shown: bool }

impl Skills {
    pub fn new(draft: Entity<Draft>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar por nombre o descripción"));
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self { project: draft.read(cx).folder(cx), shelf: None, busy: false, trouble: None, told: None, open: String::new(), old: false, search, editor: None, asked: 0, shown: false }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.asked += 1;
        let (asked, answer) = (self.asked, link::run("skill_overview", json!({ "project": self.project }), cx));
        cx.spawn(async move |page, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into())).and_then(|shelf| serde_json::from_value(shelf).map_err(|error| error.to_string()));
            let _ = page.update(cx, |page, cx| {
                if page.asked != asked { return; }
                match answer { Ok(shelf) => { page.shelf = Some(shelf); page.trouble = None; } Err(why) => page.trouble = Some(why.into()) }
                cx.notify();
            });
        }).detach();
    }

    /// Guarda algo y vuelve a leer la biblioteca. Si falla, lo que se estaba escribiendo sigue ahí.
    fn keep(&mut self, order: &'static str, args: Value, told: &'static str, cx: &mut Context<Self>) {
        if self.busy { return; }
        (self.busy, self.trouble, self.told) = (true, None, None);
        self.asked += 1;
        let answer = link::run(order, args, cx);
        cx.spawn(async move |page, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into()));
            let _ = page.update(cx, |page, cx| {
                page.busy = false;
                match answer { Ok(_) => { (page.editor, page.told) = (None, Some(told)); page.open.clear(); page.read(cx); } Err(why) => page.trouble = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn mode(&mut self, mode: &'static str, told: &'static str, cx: &mut Context<Self>) { self.keep("skill_set_mode", json!({ "mode": mode }), told, cx); }

    fn act(&mut self, row: &Row, what: &'static str, cx: &mut Context<Self>) { self.keep("skill_change", json!({ "project": self.project, "input": { "action": what, "name": row.name, "scope": row.scope, "version": row.entry.version } }), "Cambios guardados para las próximas sesiones.", cx); }

    fn edit(&mut self, row: Option<&Row>, window: &mut Window, cx: &mut Context<Self>) {
        self.told = None;
        let from = row.and_then(|row| row.entry.pending.as_ref().or(row.entry.current.as_ref())).cloned();
        let line = |hint: &'static str, text: String, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text));
        let of = |part: fn(&Revision) -> &String| from.as_ref().map(|from| part(from).clone()).unwrap_or_default();
        let rule = from.as_ref().is_some_and(|from| from.kind == "rule");
        let editor = Editor {
            version: row.map(|row| row.entry.version.clone()), rule, scope: row.map_or(if self.project.is_empty() { Scope::Global } else { Scope::Project }, |row| row.scope),
            name: line("revisar-interfaz", row.map(|row| row.name.clone()).unwrap_or_default(), window, cx),
            when: line("Al cambiar un panel de Ajustes", of(|from| &from.description), window, cx),
            why: line("Qué se corrigió o cómo se verificó", of(|from| &from.reason), window, cx),
            body: { let text = of(|from| &from.body); cx.new(|cx| TextareaState::new(window, cx).auto_grow(if rule { 2 } else { 5 }, 16).placeholder("Comprueba la navegación con teclado y revisa el panel en una ventana estrecha.").default_value(text)) },
        };
        if editor.version.is_none() { let first = editor.name.focus_handle(cx); window.focus(&first, cx); }
        self.editor = Some(editor);
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_string();
        let (name, when, why, body) = (text(&editor.name), text(&editor.when), text(&editor.why), editor.body.read(cx).value().trim().to_string());
        let (long, most) = (body.chars().count(), if editor.rule { 240 } else { 8_000 });
        let wrong = if !valid_name(&name) { Some(("Escribe el nombre en minúsculas sin acentos, con números o guiones entre palabras.".to_string(), editor.name.focus_handle(cx))) }
            else if when.is_empty() || when.chars().count() > 300 { Some(("Escribe cuándo usarla, en 300 caracteres como mucho.".into(), editor.when.focus_handle(cx))) }
            else if long == 0 || long > most { Some((if long == 0 { "Escribe lo que hay que hacer.".into() } else { format!("Tiene {long} caracteres y caben {most}.") }, editor.body.focus_handle(cx))) }
            else if why.is_empty() || why.chars().count() > 400 { Some(("Escribe por qué se aprendió, en 400 caracteres como mucho.".into(), editor.why.focus_handle(cx))) } else { None };
        if let Some((why, field)) = wrong { self.trouble = Some(why.into()); window.focus(&field, cx); cx.notify(); return; }
        let mut change = json!({ "action": "save", "name": name, "scope": editor.scope, "draft": { "kind": if editor.rule { "rule" } else { "procedure" }, "description": when, "body": body, "reason": why } });
        if let Some(version) = &editor.version { change["version"] = version.clone().into(); }
        self.keep("skill_change", json!({ "project": self.project, "input": change }), "Cambios guardados para las próximas sesiones.", cx);
    }

    fn remove(&mut self, row: Row, at: Point<Pixels>, cx: &mut Context<Self>) {
        let ask = Ask::new(format!("Eliminar {}", row.name)).message(format!("Se eliminarán todas sus versiones {}", if row.scope == Scope::Global { "para todos los proyectos." } else { "en este proyecto." })).confirm("Eliminar").danger();
        let sure = over::confirm(ask, Some(at), cx);
        cx.spawn(async move |page, cx| if sure.await.unwrap_or(false) { let _ = page.update(cx, |page, cx| page.act(&row, "delete", cx)); }).detach();
    }

    // --- Lo que se ve ----------------------------------------------------------------------------

    fn switches(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (mode, still) = (self.shelf.as_ref().map_or("off", |shelf| shelf.mode.as_str()), self.busy || self.shelf.is_none() || self.editor.is_some());
        let page = cx.entity();
        let mut rows = vec![{
            let page = page.clone();
            parts::toggle("skills-compartidas", Name::new("Skills compartidas").hint("Codex, Claude, Antigravity y Trex CLI aprenden de tus correcciones y proponen mejoras para que las revises."), mode != "off", look, window, cx, move |on, _, cx| page.update(cx, |page, cx| if !still { if on { page.mode("review", "Abre un chat nuevo para empezar a usarlas.", cx) } else { page.mode("off", "Skills desactivadas. Se conserva la biblioteca.", cx) } }))
        }];
        if mode != "off" { rows.push(parts::toggle("aprendizaje-automatico", Name::new("Aprendizaje automático").hint("Los agentes pueden publicar y actualizar procedimientos del proyecto sin revisión. Las reglas y los cambios globales siempre pasan por ti."), mode == "auto", look, window, cx, move |on, _, cx| page.update(cx, |page, cx| if !still { page.mode(if on { "auto" } else { "review" }, "Cambios guardados para las próximas sesiones.", cx) }))); }
        parts::rows(rows.into_iter().map(IntoElement::into_any_element), look).when(still, |all| all.opacity(0.6))
    }

    fn form(&self, editor: &Editor, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (new, page) = (editor.version.is_none(), cx.entity());
        let fixed = |text: SharedString| div().w_full().h(u(38.)).px(u(10.)).flex().items_center().rounded(u(12.)).border_1().border_color(look.border).bg(look.surface).opacity(0.55).text_size(u(13.)).child(text);
        let name = if new { input(&editor.name, "Nombre", false, false, look, window, cx) } else { fixed(editor.name.read(cx).value()) };
        let kind = { let page = page.clone(); select("tipo-skill", "Tipo", vec![Choice::new("procedure", "Procedimiento"), Choice::new("rule", "Regla")], if editor.rule { "rule" } else { "procedure" }, 0., look, move |kind, window, cx| page.update(cx, |page, cx| if let Some(editor) = &mut page.editor {
            editor.rule = kind == "rule";
            let hint = if editor.rule { "Conserva las esquinas redondeadas." } else { "Comprueba la navegación con teclado y revisa el panel en una ventana estrecha." };
            editor.body.update(cx, |body, cx| body.set_placeholder(hint, window, cx));
            cx.notify();
        })) };
        let scope = if new && !self.project.is_empty() {
            select("ambito-skill", "Ámbito", vec![Choice::new("project", "Este proyecto"), Choice::new("global", "Todos los proyectos")], editor.scope.word(), 0., look, move |scope, _, cx| page.update(cx, |page, cx| if let Some(editor) = &mut page.editor { editor.scope = if scope == "global" { Scope::Global } else { Scope::Project }; cx.notify(); })).into_any_element()
        } else { fixed(if editor.scope == Scope::Global { "Todos los proyectos" } else { "Este proyecto" }.into()).into_any_element() };
        let here = editor.body.focus_handle(cx).contains_focused(window, cx);
        // El campo de varias líneas trae su propio margen.
        let body = div().min_h(u(66.)).rounded(u(12.)).border_1().border_color(if here { look.accent_strong } else { look.border }).bg(look.surface).child(Textarea::new(&editor.body).appearance(false).bordered(false).p_0().text_size(u(13.)).line_height(relative(1.5)).aria_label(if editor.rule { "Regla" } else { "Pasos y comprobaciones" }));
        parts::surface(look).py(u(18.)).gap(u(13.)).child(labelled("Nombre", "", name, look)).child(div().flex().gap(u(10.)).child(div().flex_1().min_w_0().child(kind)).child(div().flex_1().min_w_0().child(scope)))
            .child(labelled("Cuándo usarla", "", input(&editor.when, "Cuándo usarla", false, false, look, window, cx), look))
            .child(labelled(if editor.rule { "Regla para cada sesión · hasta 240 caracteres" } else { "Pasos y comprobaciones · Markdown" }, "", body, look))
            .child(labelled("Por qué se aprendió", "", input(&editor.why, "Por qué se aprendió", false, false, look, window, cx), look))
            .child(div().flex().justify_end().gap(u(7.))
                .child(off(action("cancelar-skill", None, "Cancelar", Kind::Ghost, look), self.busy).when(!self.busy, |button| button.on_click(cx.listener(|page, _, _, cx| { (page.editor, page.trouble) = (None, None); cx.notify(); }))))
                .child(off(action("guardar-skill", None, if new { "Crear skill" } else { "Guardar cambios" }, Kind::Primary, look), self.busy).when(!self.busy, |button| button.on_click(cx.listener(|page, _, window, cx| page.save(window, cx))))))
    }

    fn revision(&self, id: &str, label: &str, revision: &Revision, look: Look) -> Div {
        let day = format_date_time(revision.created_ms, TimeFormat::Hours24);
        let small = |text: String| div().text_size(u(11.)).line_height(relative(1.55)).text_color(look.dim).child(text);
        div().min_w_0().flex().flex_col().gap(u(8.)).p(u(12.)).rounded(u(12.)).border_1().border_color(look.edge).bg(look.fill)
            .child(div().flex().flex_wrap().items_center().justify_between().gap(u(7.)).child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{label} · {}", kind_of(&revision.kind)))).child(small(format!("{} · {}", revision.source.split(" · sesión ").next().unwrap_or_default(), day.split(',').next().unwrap_or_default()))))
            .child(div().line_height(relative(1.55)).child(revision.description.clone()))
            .child(div().id(SharedString::from(id.to_string())).max_h(u(220.)).overflow_y_scroll().font_family(MONO).text_size(u(12.)).line_height(relative(1.6)).child(revision.body.clone()))
            .child(small(revision.reason.clone()))
    }

    fn detail(&self, row: &Row, look: Look, cx: &mut Context<Self>) -> Div {
        let Entry { pending, current, previous, paused, .. } = &row.entry;
        let act = |id: &'static str, label: &'static str, kind: Kind, what: &'static str, cx: &mut Context<Self>| {
            let row = row.clone();
            off(action(id, None, label, kind, look), self.busy).when(!self.busy, |button| button.on_click(cx.listener(move |page, _, _, cx| page.act(&row, what, cx))))
        };
        let mut tools: Vec<AnyElement> = Vec::new();
        if pending.is_some() { tools.push(act("aprobar", "Aprobar", Kind::Primary, "approve", cx).into_any_element()); tools.push(act("rechazar", "Descartar", Kind::Plain, "reject", cx).into_any_element()); }
        let own = row.clone();
        tools.push(off(action("editar-skill", None, if pending.is_some() { "Editar propuesta" } else { "Editar" }, Kind::Plain, look), self.busy).when(!self.busy, |button| button.on_click(cx.listener(move |page, _, window, cx| page.edit(Some(&own), window, cx)))).into_any_element());
        if let Some(current) = current {
            tools.push(if *paused { act("reactivar", "Reactivar", Kind::Plain, "resume", cx) } else { act("pausar", "Pausar", Kind::Plain, "pause", cx) }.into_any_element());
            let text = markdown(&row.name, current);
            tools.push(action("copiar-skill", Some("copy"), "Copiar SKILL.md", Kind::Ghost, look).on_click(cx.listener(move |page, _, _, cx| { cx.write_to_clipboard(ClipboardItem::new_string(text.clone())); page.told = Some("SKILL.md copiado."); cx.notify(); })).into_any_element());
            if pending.is_none() { let row = row.clone(); tools.push(off(action("eliminar-skill", None, "Eliminar", Kind::Ghost, look), self.busy).when(!self.busy, |button| button.on_click(cx.listener(move |page, event: &ClickEvent, _, cx| page.remove(row.clone(), event.position(), cx)))).into_any_element()); }
        }
        div().min_w_0().flex().flex_col().gap(u(14.)).pt(px(2.)).pb(u(17.)).pl(u(23.))
            .children(pending.as_ref().map(|pending| self.revision("skill-propuesta", "Propuesta", pending, look)))
            .children(current.as_ref().map(|current| self.revision("skill-actual", if *paused { "Pausada" } else { "Versión actual" }, current, look)))
            .children(previous.as_ref().filter(|_| pending.is_none()).map(|previous| div().flex().flex_col().gap(u(9.))
                .child(div().flex().child(press("version-anterior", "Versión anterior", look).aria_expanded(self.old).gap(u(6.)).text_color(look.muted).child(chevron(self.old, 12., look.dim)).child("Versión anterior").on_click(cx.listener(|page, _, _, cx| { page.old = !page.old; cx.notify(); }))))
                .when(self.old, |all| all.child(self.revision("skill-anterior", "Anterior", previous, look)).child(div().flex().child(act("recuperar", "Recuperar versión", Kind::Plain, "restore", cx))))))
            .child(div().flex().flex_wrap().gap(u(7.)).children(tools))
    }

    fn row(&self, row: &Row, shelf: &Shelf, look: Look, cx: &mut Context<Self>) -> Div {
        let (key, open) = (row.key(), self.open == row.key());
        let Some(revision) = row.entry.pending.as_ref().or(row.entry.current.as_ref()) else { return div() };
        let state = if row.entry.pending.is_some() { if row.entry.current.is_some() { "Mejora propuesta" } else { "Por revisar" } } else if row.entry.paused { "Pausada" } else if shelf.shadowed(row) { "Prioridad local" } else { kind_of(&revision.kind) };
        let small = |text: SharedString| div().truncate().text_size(u(11.)).line_height(relative(1.55)).text_color(look.dim).child(text);
        div().min_w_0().child(press(SharedString::from(format!("skill-{key}")), format!("{}: {state}", row.name), look).aria_expanded(open).w_full().min_h(u(62.)).py(u(11.)).gap(u(10.)).child(chevron(open, 14., look.muted))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(row.name.clone())).child(small(revision.description.clone().into())))
            .child(div().flex_none().flex().flex_col().items_end().gap(px(2.)).text_size(u(11.)).text_color(if row.entry.pending.is_some() { look.accent_strong } else { look.muted }).child(state).child(small(row.scope.label().into())))
            .on_click(cx.listener(move |page, _, _, cx| { page.open = if page.open == key { String::new() } else { key.clone() }; (page.told, page.old) = (None, false); cx.notify(); })))
            .when(open, |all| all.child(self.detail(row, look, cx)))
    }

    fn list(&self, shelf: &Shelf, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let query = self.search.read(cx).value();
        let (count, rows) = (shelf.rows().len(), shelf.matching(&query));
        let mut all: Vec<AnyElement> = Vec::new();
        if count > 5 || !query.is_empty() { all.push(input(&self.search, "Buscar skills", false, false, look, window, cx).into_any_element()); }
        if count == 0 {
            all.push(parts::surface(look).py(u(12.)).gap(u(10.)).child(div().line_height(relative(1.55)).child("Una regla se incluye en cada sesión. Un procedimiento se consulta cuando la tarea lo requiere."))
                .child(div().text_size(u(11.)).text_color(look.dim).child("Prueba a decirle al agente"))
                .child(div().pl(u(12.)).border_l_2().border_color(look.accent_strong).line_height(relative(1.55)).child("“Cuando termines de revisar el panel, guarda como skill los pasos que funcionaron para que los demás puedan repetirlos.”")).into_any_element());
        } else if rows.is_empty() { all.push(parts::note("No se encontraron skills.", look).into_any_element()); }
        else { all.push(parts::rows(rows.iter().map(|row| self.row(row, shelf, look, cx).into_any_element()).collect::<Vec<_>>(), look).into_any_element()); }
        if shelf.mode != "off" { all.push(div().text_size(u(11.)).line_height(relative(1.55)).text_color(look.dim).child("Escribe $trex: en el chat para elegir una skill. Las del proyecto tienen prioridad sobre las globales del mismo nombre.").into_any_element()); }
        all
    }
}

impl Render for Skills {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        // Un asistente pudo proponer algo mientras no se veía: al volver se lee otra vez.
        parts::left("skills-a-la-vista", window, cx, |page, _| page.shown = false);
        if !self.shown { self.shown = true; if self.editor.is_none() && !self.busy { self.read(cx); } }
        let waiting = self.shelf.as_ref().map_or(0, |shelf| shelf.rows().iter().filter(|row| row.entry.pending.is_some()).count());
        let place = self.project.rsplit(['/', '\\']).find(|part| !part.is_empty()).map_or("Globales".to_string(), |name| format!("{name} y globales"));
        let title = match &self.editor { Some(editor) if editor.version.is_some() => "Editar skill", Some(_) => "Nueva skill", None => "Biblioteca" };
        let idle = self.busy || self.shelf.is_none();
        let head = div().flex().flex_wrap().items_center().justify_between().gap(u(7.))
            .child(div().min_w_0().child(div().text_size(u(16.)).font_weight(FontWeight::SEMIBOLD).child(title)).child(div().text_size(u(11.)).line_height(relative(1.55)).text_color(look.dim).child(if waiting > 0 { format!("{place} · {waiting} por revisar") } else { place })))
            .when(self.editor.is_none(), |head| head.child(div().flex().items_center().gap(u(7.))
                .child(off(icon_button("leer-skills", "refresh", "Actualizar biblioteca", 30., look), self.busy).when(!self.busy, |button| button.on_click(cx.listener(|page, _, _, cx| page.read(cx)))))
                .child(off(action("nueva-skill", Some("plus"), "Nueva skill", Kind::Plain, look), idle).when(!idle, |button| button.on_click(cx.listener(|page, _, window, cx| page.edit(None, window, cx)))))));
        let body: Vec<AnyElement> = match (&self.editor, &self.shelf) {
            (Some(editor), _) => vec![self.form(editor, look, window, cx).into_any_element()],
            (None, Some(shelf)) => self.list(shelf, look, window, cx),
            (None, None) if self.trouble.is_none() => vec![div().flex().items_center().gap(u(8.)).text_color(look.dim).child(icon("search", 14.)).child("Leyendo la biblioteca…").into_any_element()],
            _ => Vec::new(),
        };
        div().min_w_0().flex().flex_col().gap(u(24.)).child(self.switches(look, window, cx))
            .child(div().min_w_0().flex().flex_col().gap(u(12.)).text_size(u(13.)).child(head).children(self.told.map(|text| div().id("skills-aviso").role(Role::Status).child(parts::note(text, look))))
                .children(self.trouble.clone().map(|why| div().id("skills-fallo").role(Role::Alert).text_color(look.danger).child(why))).children(body))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn shelf() -> Shelf {
        let revision = |kind: &str, about: &str| json!({ "kind": kind, "description": about, "body": " Pasos ", "reason": "r", "source": "Claude · sesión 1", "createdMs": 1 });
        serde_json::from_value(json!({ "mode": "review",
            "project": { "revisar": { "version": "1", "paused": false, "current": revision("procedure", "Al cambiar un panel"), "pending": null, "previous": null }, "nueva": { "version": "2", "paused": false, "current": null, "pending": revision("rule", "Siempre"), "previous": null } },
            "global": { "revisar": { "version": "3", "paused": false, "current": revision("rule", "Otra"), "pending": null, "previous": null } } })).unwrap()
    }

    #[test]
    fn what_waits_for_a_decision_comes_first_and_the_local_one_wins() {
        let shelf = shelf();
        let names = |query| shelf.matching(query).iter().map(Row::key).collect::<Vec<_>>();
        assert_eq!(names(""), ["project/nueva", "project/revisar", "global/revisar"]);
        assert_eq!((names("PANEL"), names("global"), names("nada")), (vec!["project/revisar".into()], vec!["global/revisar".into()], vec![]));
        assert_eq!(shelf.rows().iter().map(|row| shelf.shadowed(row)).collect::<Vec<_>>(), [false, false, true]);
    }

    #[test]
    fn a_skill_can_be_taken_to_other_programs() {
        let revision = shelf().project["revisar"].current.clone().unwrap();
        assert_eq!(markdown("a \"b\"", &revision), "---\nname: \"a \\\"b\\\"\"\ndescription: \"Al cambiar un panel\"\n---\n\nPasos\n");
        assert_eq!(["revisar-interfaz", "a1", "-a", "a--b", "Ñu", "", "a b"].map(valid_name), [true, true, false, false, false, false, false]);
    }
}
