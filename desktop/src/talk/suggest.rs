//! Lo que se ofrece mientras se escribe: órdenes con `/`, archivos y ayudantes con `@` y skills con `$`.
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Map, Value};
use trex_engine::chat::commands::{apply_suggestion, build_suggestions, find_trigger, Suggestion, SuggestionKind, SuggestionSources, Trigger};
use trex_engine::chat::state::SkillInfo;

use super::composer::Composer;
use crate::look::{icon, Look, MONO};
use crate::ui::{floating, press, u};

/// Cuánto vale lo que se leyó del proyecto antes de volver a mirarlo.
const FRESH: Duration = Duration::from_secs(20);

/// Algo que se lee del servidor y se repite solo si hace falta.
struct Shelf<T> { items: Rc<Vec<T>>, read: Option<Instant>, loading: bool, folder: String }

impl<T> Default for Shelf<T> { fn default() -> Self { Self { items: Rc::default(), read: None, loading: false, folder: String::new() } } }

impl<T> Shelf<T> {
    /// Hay que leerlo: nunca se hizo, pasó el tiempo o el chat trabaja en otra carpeta.
    fn wants(&mut self, folder: &str) -> bool {
        if self.folder != folder { *self = Self { folder: folder.into(), ..Self::default() }; }
        if self.loading || self.read.is_some_and(|read| read.elapsed() < FRESH) { return false; }
        self.loading = true;
        true
    }

    fn put(&mut self, folder: &str, items: Option<Vec<T>>) {
        if self.folder != folder { return; }
        if let Some(items) = items { self.items = Rc::new(items); }
        (self.read, self.loading) = (Some(Instant::now()), false);
    }
}

#[derive(Default)]
pub struct Hints {
    trigger: Option<Trigger>,
    list: Vec<Suggestion>,
    at: usize,
    /// Se cerró con Escape: no vuelve hasta que se escriba otra palabra.
    closed: Option<(char, usize)>,
    files: Shelf<String>,
    shared: Shelf<SkillInfo>,
    asked_skills: Option<Instant>,
    scroll: ScrollHandle,
}

impl Hints {
    /// Pasa a la siguiente o a la anterior. `false` si no hay nada que recorrer.
    pub fn step(&mut self, by: isize) -> bool {
        if self.trigger.is_none() || self.list.is_empty() { return false; }
        self.at = (self.at as isize + by).rem_euclid(self.list.len() as isize) as usize;
        self.show();
        true
    }

    fn show(&self) { self.scroll.scroll_to_item(self.at + sections(&self.list).iter().filter(|(first, _)| *first <= self.at).count()); }

    pub fn dismiss(&mut self) -> bool {
        let Some(trigger) = self.trigger.take() else { return false };
        self.closed = Some((trigger.char, trigger.start));
        true
    }

    pub fn reopen(&mut self) { self.closed = None; }

    fn follow(&mut self, trigger: Option<Trigger>) {
        if let (Some((char, start)), Some(now)) = (self.closed, &trigger) { if (char, start) == (now.char, now.start) { self.trigger = None; return; } }
        self.closed = None;
        if self.trigger != trigger { self.at = 0; self.scroll.scroll_to_item(0); }
        self.trigger = trigger;
    }
}

/// Dónde empieza cada grupo y cómo se llama.
fn sections(list: &[Suggestion]) -> Vec<(usize, &'static str)> {
    let name = |kind| match kind { SuggestionKind::Agent => "Subagentes", SuggestionKind::File | SuggestionKind::Folder => "Archivos y carpetas", SuggestionKind::Command => "Comandos", SuggestionKind::Skill => "Skills" };
    let mut found: Vec<(usize, &'static str)> = Vec::new();
    for (at, suggestion) in list.iter().enumerate() { if found.last().is_none_or(|(_, last)| *last != name(suggestion.kind)) { found.push((at, name(suggestion.kind))); } }
    found
}

/// Las skills que Trex comparte con todos los asistentes. Una del proyecto tapa a la global del mismo nombre.
fn shared_skills(overview: &Value) -> Vec<SkillInfo> {
    if overview["mode"].as_str().is_none_or(|mode| mode == "off") { return Vec::new(); }
    let none = Map::new();
    let (project, global) = (overview["project"].as_object().unwrap_or(&none), overview["global"].as_object().unwrap_or(&none));
    let of = |scope: &'static str, skills: &Map<String, Value>, hidden: &Map<String, Value>| skills.iter().filter(|(name, skill)| skill["paused"] != true && skill["current"].is_object() && !hidden.contains_key(*name))
        .map(|(name, skill)| SkillInfo { name: format!("trex:{name}"), description: format!("{scope} · {}", skill["current"]["description"].as_str().unwrap_or_default()), path: String::new() }).collect::<Vec<_>>();
    [of("Proyecto", project, &none), of("Global", global, project)].concat()
}

impl Composer {
    /// Mira qué hay bajo el cursor y prepara lo que se puede elegir.
    pub(super) fn suggest(&mut self, cx: &mut Context<Self>) {
        let trigger = if self.asks() { None } else {
            let field = self.field.read(cx);
            let selection = field.selected_range();
            if selection.is_empty() { find_trigger(&field.value(), selection.start, "@/$") } else { None }
        };
        if trigger.is_none() && self.hints.trigger.is_none() { self.hints.closed = None; return; }
        self.hints.follow(trigger);
        if let Some(char) = self.hints.trigger.as_ref().map(|trigger| trigger.char) { self.gather(char, cx); }
        self.build(cx);
        cx.notify();
    }

    fn build(&mut self, cx: &App) {
        let Some(trigger) = &self.hints.trigger else { self.hints.list.clear(); return };
        let chat = self.chat.read(cx);
        let state = &chat.talk.state;
        let shared = self.hints.shared.items.iter().filter(|skill| !state.skills.iter().any(|own| own.name == skill.name));
        let skills: Vec<SkillInfo> = shared.chain(&state.skills).cloned().collect();
        self.hints.list = build_suggestions(trigger, &SuggestionSources { provider: chat.provider, files: &self.hints.files.items, agents: &state.agents, commands: &state.commands, skills: &skills });
        self.hints.at = self.hints.at.min(self.hints.list.len().saturating_sub(1));
    }

    fn gather(&mut self, char: char, cx: &mut Context<Self>) {
        let folder = { let id = self.chat.read(cx).id.clone(); self.home.read(cx).folder(&id).to_string_lossy().into_owned() };
        if folder.is_empty() { return; }
        if char == '@' && self.hints.files.wants(&folder) {
            let answer = self.chat.read(cx).run("list_project_files", json!({ "cwd": folder }));
            cx.spawn(async move |composer, cx| {
                let files = answer.await.ok().and_then(Result::ok).and_then(|files| serde_json::from_value(files).ok());
                let _ = composer.update(cx, |composer, cx| { composer.hints.files.put(&folder, files); composer.build(cx); cx.notify(); });
            }).detach();
        } else if char != '@' {
            if self.hints.asked_skills.is_none_or(|asked| asked.elapsed() >= FRESH) { self.hints.asked_skills = Some(Instant::now()); drop(self.chat.read(cx).ask(json!({ "do": "refreshSkills" }))); }
            if !self.hints.shared.wants(&folder) { return; }
            let answer = self.chat.read(cx).run("skill_overview", json!({ "project": folder }));
            cx.spawn(async move |composer, cx| {
                let skills = answer.await.ok().and_then(Result::ok).map(|overview| shared_skills(&overview));
                let _ = composer.update(cx, |composer, cx| { composer.hints.shared.put(&folder, skills); composer.build(cx); cx.notify(); });
            }).detach();
        }
    }

    /// Elige una sugerencia (la resaltada, si no se dice cuál). `drill`: en una carpeta, sigue dentro de ella.
    pub(super) fn pick(&mut self, at: Option<usize>, drill: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(trigger) = self.hints.trigger.clone() else { return false };
        let Some(chosen) = self.hints.list.get(at.unwrap_or(self.hints.at)).cloned() else { return false };
        if chosen.run == Some(true) && !drill { self.hints.trigger = None; self.send(Some(chosen.insert.trim().into()), window, cx); return true; }
        let insert = if chosen.kind == SuggestionKind::Folder && !drill { format!("{} ", chosen.insert) } else { chosen.insert };
        let next = apply_suggestion(&self.text(cx), &trigger, &insert);
        self.write(&next.text, next.caret..next.caret, window, cx);
        self.focus(window, cx);
        self.suggest(cx);
        true
    }

    pub(super) fn suggestions(&self, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let hints = &self.hints;
        let trigger = hints.trigger.as_ref()?;
        let list = &hints.list;
        let empty = match trigger.char {
            '@' if hints.files.loading => "Buscando archivos…",
            '$' if hints.shared.loading => "Cargando skills…",
            '$' if !trigger.query.is_empty() => "No hay skills que coincidan con tu búsqueda.",
            '$' => "No hay skills disponibles en esta sesión.",
            _ => "Sin resultados",
        };
        let groups = sections(list);
        let mut rows: Vec<AnyElement> = Vec::new();
        for (at, suggestion) in list.iter().enumerate() {
            if let Some((_, name)) = groups.iter().find(|(first, _)| *first == at) { rows.push(div().px(u(8.)).pt(u(6.)).pb(u(4.)).text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).text_color(look.dim).child(*name).into_any_element()); }
            let lit = at == hints.at;
            let mark = match suggestion.kind { SuggestionKind::File => "file", SuggestionKind::Folder => "folder", SuggestionKind::Agent => "spark", SuggestionKind::Command => "terminal", SuggestionKind::Skill => "star" };
            let coded = matches!(suggestion.kind, SuggestionKind::Command | SuggestionKind::Skill);
            // El foco se queda en el texto: se recorre con las flechas.
            rows.push(press(("sugerencia", at), suggestion.label.clone(), look).tab_stop(false).role(Role::ListBoxOption).aria_selected(lit).w_full().min_h(u(32.)).px(u(8.)).gap(u(10.)).rounded(u(10.)).when(lit, |row| row.bg(look.selected))
                .on_hover(cx.listener(move |composer, over: &bool, _, cx| if *over && composer.hints.at != at { composer.hints.at = at; cx.notify(); }))
                .on_mouse_down(MouseButton::Left, |_, window, cx| { window.prevent_default(); cx.stop_propagation(); })
                .on_click(cx.listener(move |composer, _, window, cx| { composer.pick(Some(at), false, window, cx); }))
                .child(div().w(u(18.)).flex_none().flex().justify_center().text_color(if lit { look.accent_strong } else { look.muted }).child(icon(mark, 14.)))
                .child(div().flex_none().max_w(relative(0.62)).truncate().font_weight(FontWeight::MEDIUM).when(coded, |label| label.font_family(MONO).text_size(u(12.))).child(suggestion.label.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(u(12.)).text_color(look.dim).child(suggestion.detail.clone())).into_any_element());
        }
        let current = list.get(hints.at);
        let key = |key: &'static str, what: &'static str| div().flex().items_center().gap(u(5.)).child(div().px(u(5.)).rounded(u(5.)).border_1().border_color(look.border).font_family(MONO).text_color(look.muted).child(key)).child(what);
        Some(floating(look).absolute().bottom(relative(1.)).left_0().mb(u(8.)).w_full().max_w(u(580.)).p_0().rounded(u(14.)).occlude()
            .child(div().id("sugerencias").role(Role::ListBox).aria_label("Sugerencias").track_scroll(&hints.scroll).max_h(u(320.)).overflow_y_scroll().p(u(6.)).flex().flex_col().children(rows).when(list.is_empty(), |list| list.child(div().px(u(8.)).py(u(10.)).text_size(u(12.)).text_color(look.dim).child(empty))))
            .when_some(current, |popup, current| popup.child(div().flex().flex_wrap().gap(u(14.)).px(u(14.)).py(u(8.)).border_t_1().border_color(look.border).text_size(u(11.)).text_color(look.dim).child(key("↑↓", "elegir")).child(key("Enter", if current.run == Some(true) { "ejecutar" } else { "insertar" }))
                .when(current.kind == SuggestionKind::Folder, |keys| keys.child(key("Tab", "abrir carpeta"))).child(key("Esc", "cerrar")))))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn suggestion(kind: SuggestionKind) -> Suggestion { Suggestion { id: String::new(), kind, label: String::new(), detail: String::new(), insert: String::new(), run: None } }
    fn trigger(start: usize) -> Trigger { Trigger { char: '@', query: String::new(), start, end: start + 1 } }

    #[test]
    fn closing_the_list_lasts_until_another_word() {
        let mut hints = Hints { list: vec![suggestion(SuggestionKind::File), suggestion(SuggestionKind::File)], ..Hints::default() };
        assert!(!hints.step(1) && !hints.dismiss(), "sin nada abierto, las teclas siguen su camino");
        hints.follow(Some(trigger(0)));
        assert!(hints.step(-1));
        assert_eq!(hints.at, 1);
        assert!(hints.dismiss());
        hints.follow(Some(Trigger { query: "src".into(), ..trigger(0) }));
        assert_eq!(hints.trigger, None, "sigue siendo la misma palabra");
        hints.follow(Some(trigger(5)));
        assert_eq!((hints.trigger.is_some(), hints.at), (true, 0));
    }

    #[test]
    fn files_and_folders_share_a_heading() {
        let list = [SuggestionKind::Agent, SuggestionKind::Folder, SuggestionKind::File, SuggestionKind::Skill].map(suggestion);
        assert_eq!(sections(&list), [(0, "Subagentes"), (1, "Archivos y carpetas"), (3, "Skills")]);
    }

    #[test]
    fn shared_skills_come_from_the_project_first() {
        let skill = |description: &str| json!({ "paused": false, "current": { "kind": "procedure", "description": description, "body": "…" } });
        let mut overview = json!({ "mode": "auto", "project": { "publicar": skill("Publica la tienda"), "vieja": { "paused": true, "current": { "description": "No" } } }, "global": { "publicar": skill("Publica"), "revisar": skill("Revisa") } });
        assert_eq!(shared_skills(&overview).iter().map(|skill| (skill.name.as_str(), skill.description.as_str())).collect::<Vec<_>>(), [("trex:publicar", "Proyecto · Publica la tienda"), ("trex:revisar", "Global · Revisa")]);
        overview["mode"] = json!("off");
        assert!(shared_skills(&overview).is_empty());
    }
}
