//! Los menús del compositor: adjuntar y más, el modelo, los permisos con el esfuerzo y la velocidad, y cuándo se entrega.
use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::models::{current_model, effort_label, effort_level, fast_speed, model_description, model_label, model_name, split_models, supported_efforts};
use trex_engine::chat::state::{ChatItem, ModelInfo};
use trex_engine::session::{Provider, SessionExtras};

use super::composer::{Composer, When};
use super::studio::{Start, Studio};
use super::{handoff, setup, windows};
use crate::chat::Chat;
use crate::home::emblem;
use crate::look::{icon, Icon, Look, MONO};
use crate::shelf::is_general;
use crate::ui::{arrows, entry, floating, heading, icon_button, leads, menu_head, off, option, press, rule, tip, tip_closed, u, Opener, Pressable};

/// Lo que se abre desde el compositor. Varios comparten sitio: son páginas del mismo menú.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu { More, Model, Settings, Effort, Usage, Context, Plan, Tokens, Branches, Delivery }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mode { pub value: String, pub label: String, pub detail: String }

fn mode(value: &str, label: &str, detail: &str) -> Mode { Mode { value: value.into(), label: label.into(), detail: detail.into() } }

/// El modo con el que empieza un chat si no se elige otro.
pub fn usual_mode(provider: Provider) -> &'static str { match provider { Provider::Claude => "default", Provider::Codex => "auto", Provider::Trex | Provider::Antigravity => "ask" } }

/// Los modos de trabajo que se pueden elegir: los que anuncia el asistente o los que se le conocen. El que está puesto sale siempre.
pub fn modes(provider: Provider, extras: &SessionExtras, current: &str) -> Vec<Mode> {
    let mut modes: Vec<Mode> = match (&extras.modes, provider) {
        (Some(modes), _) => modes.iter().map(|choice| mode(&choice.value, &choice.label, choice.description.as_deref().unwrap_or_default())).collect(),
        (None, Provider::Claude) => vec![mode("default", "Preguntar", "Pide permiso antes de editar o ejecutar"), mode("acceptEdits", "Aceptar ediciones", "Edita sin preguntar; pide permiso para comandos"),
            mode("plan", "Planificar", "Investiga y propone un plan sin cambiar nada"), mode("bypassPermissions", "Acceso total", "Edita y ejecuta sin pedir permiso.")],
        (None, Provider::Codex) => vec![mode("read-only", "Solo lectura", "Lee el proyecto y pide permiso para editar o ejecutar"), mode("auto", "Automático", "Edita y ejecuta dentro del proyecto; pregunta antes de salir"),
            mode("plan", "Planificar", "Investiga y propone un plan sin cambiar nada"), mode("full", "Acceso total", "Edita y ejecuta sin pedir permiso.")],
        (None, Provider::Trex) => vec![mode("ask", "Preguntar", "Pide permiso para editar y ejecutar comandos"), mode("plan", "Planificar", "Lee e investiga el proyecto sin modificar archivos"), mode("full", "Acceso total", "Edita y ejecuta sin pedir permiso.")],
        (None, Provider::Antigravity) => Vec::new(),
    };
    if !modes.iter().any(|mode| mode.value == current) {
        let label = match (provider, current) { (Provider::Claude, "auto") => "Automático", (Provider::Claude, "dontAsk") => "No preguntar", (_, "auto" | "ask") => "Preguntar", (_, other) => other };
        modes.push(mode(current, label, ""));
    }
    modes
}

/// Lo que puede hacer un modo sin preguntar: de menos a más, para su icono y su color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk { Read, Ask, Edit, Full }

pub fn risk(mode: &str) -> Risk {
    match mode { "full" | "bypassPermissions" | "dontAsk" => Risk::Full, "acceptEdits" | "auto" => Risk::Edit, "plan" | "read-only" => Risk::Read, _ => Risk::Ask }
}

fn risk_color(risk: Risk, look: Look) -> Hsla { match risk { Risk::Read => look.ok, Risk::Ask => look.muted, Risk::Edit => look.warn, Risk::Full => look.danger.blend(look.warn.opacity(0.65)) } }

fn badge(mode: &str, look: Look) -> Icon {
    let risk = risk(mode);
    icon(match risk { Risk::Full => "shield-alert", _ if mode == "plan" => "map", Risk::Edit => "pencil", _ => "shield" }, 16.).text_color(risk_color(risk, look))
}

/// El modo de permisos en el que está un chat.
pub fn current_mode(chat: &Chat) -> &str { match chat.talk.state.permission_mode.as_deref() { Some("manual") => "default", Some(mode) => mode, None => usual_mode(chat.provider) } }

/// Una fila del menú con lo que hace, o por qué no se puede, debajo.
fn noted(id: impl Into<ElementId>, mark: &'static str, label: &'static str, detail: Option<&'static str>, look: Look) -> Pressable {
    press(id, label, look).role(Role::MenuItem).when_some(detail, |row, detail| row.aria_description(detail)).w_full().min_h(u(37.)).px(u(10.)).py(u(7.)).gap(u(10.)).rounded(u(12.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).hover(move |row| row.bg(look.hover)).child(icon(mark, 16.).text_color(look.muted))
        .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.)).child(label).children(detail.map(|detail| div().text_size(u(11.)).line_height(relative(1.4)).font_weight(FontWeight::NORMAL).text_color(look.muted).child(detail))))
}

type Page = fn(&mut Composer, Look, &mut Window, &mut Context<Composer>) -> AnyElement;

impl Composer {
    pub(super) fn open(&mut self, menu: Menu, cx: &mut Context<Self>) { self.menu = Some(menu); cx.notify(); }

    /// Lo que se elige cierra el menú y se sigue escribiendo.
    pub(super) fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.menu = None; self.focus(window, cx); cx.notify(); }

    pub(super) fn mode(&self, cx: &App) -> String { current_mode(self.chat.read(cx)).into() }

    /// Un menú sobre la caja, con el botón que lo abre. `pages` son las suyas: la primera es la que se abre.
    #[expect(clippy::too_many_arguments, reason = "todo sale de dibujar una vez")]
    pub(super) fn popover(&self, id: &'static str, pages: &'static [Menu], width: f32, trigger: Pressable, right: bool, page: Page, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let composer = cx.entity();
        let open = self.menu.is_some_and(|menu| pages.contains(&menu));
        let changed = cx.listener(move |composer, open: &bool, window, cx| {
            if *open { composer.menu = Some(pages[0]); } else if composer.menu.is_some_and(|menu| pages.contains(&menu)) { composer.done(window, cx); }
            cx.notify();
        });
        Above { composer: composer.clone(), popover: Popover::new(id).anchor(if right { Anchor::BottomRight } else { Anchor::BottomLeft }).appearance(false).open(open).on_open_change(changed).trigger(Opener::new(trigger, look))
            .content(move |_, window, cx| { let page = composer.update(cx, |composer, cx| page(composer, look, window, cx)); floating(look).w(u(width)).max_h(window.viewport_size().height * 0.8).on_key_down(arrows).child(page) }) }
    }

    pub(super) fn close_button(&self, id: &'static str, label: &'static str, look: Look, cx: &mut Context<Self>) -> Pressable {
        icon_button(id, "close", label, 28., look).on_click(cx.listener(|composer, _, window, cx| composer.done(window, cx)))
    }

    pub(super) fn back_button(&self, id: &'static str, to: Menu, look: Look, cx: &mut Context<Self>) -> Pressable {
        press(id, "Volver", look).size(u(28.)).justify_center().rounded(u(8.)).text_color(look.muted).hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("chevron", 14.).with_transformation(Transformation::rotate(percentage(0.5))))
            .on_click(cx.listener(move |composer, _, _, cx| composer.open(to, cx)))
    }

    // --- Adjuntar y más ---------------------------------------------------------------------

    pub(super) fn more_menu(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.menu == Some(Menu::More);
        let mark = icon("plus", 20.).when(open, |mark| mark.with_transformation(Transformation::rotate(percentage(0.125))));
        let trigger = tip_closed(press("adjuntar", "Adjuntar y más acciones", look), "Adjuntar y más acciones", open).size(u(34.)).justify_center().rounded_full().border_color(look.border).bg(look.text.opacity(0.06)).text_color(look.text).hover(move |button| button.bg(look.hover).border_color(look.strong)).child(mark);
        self.popover("mas", &[Menu::More], 288., trigger, false, Self::more_page, look, cx)
    }

    fn more_page(&mut self, look: Look, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let asked = self.asks();
        let writing = !self.text(cx).trim().is_empty();
        let mut rows: Vec<AnyElement> = vec![off(entry("adjuntar-archivo", Some("paperclip"), "Adjuntar archivo", look), asked).when(!asked, |row| row.on_click(cx.listener(|composer, _, window, cx| { composer.done(window, cx); composer.choose_files(window, cx); }))).into_any_element()];
        if let Some(studio) = self.studio.clone().filter(|studio| studio.read(cx).enabled()) {
            rows.push(off(noted("imagenes", "image", "Imágenes con Codex", Some("Generar, editar y abrir la biblioteca"), look), asked).when(!asked, |row| row.on_click(cx.listener(move |composer, _, window, cx| {
                composer.done(window, cx);
                let start = Start { prompt: composer.text(cx), ..Start::default() };
                let studio = studio.clone();
                // El estudio mira qué hay adjunto: se abre cuando el compositor ya está libre.
                window.defer(cx, move |window, cx| Studio::open(&studio, start, window, cx));
            }))).into_any_element());
        }
        for (char, label, mark) in [('/', "Comandos", "terminal"), ('$', "Skills", "spark"), ('@', "Archivos del proyecto", "folder")] {
            let stuck = asked || (char == '/' && writing);
            let row = noted(SharedString::from(format!("disparador-{char}")), mark, label, (char == '/' && writing).then_some("Los comandos se inician con el mensaje vacío."), look)
                .child(div().px(u(6.)).py(px(1.)).rounded(u(8.)).bg(look.hover).font_family(MONO).text_size(u(11.)).text_color(look.muted).child(char.to_string()));
            rows.push(off(row, stuck).when(!stuck, |row| row.on_click(cx.listener(move |composer, _, window, cx| { composer.menu = None; composer.trigger(char, window, cx); }))).into_any_element());
        }
        rows.push(entry("ver-uso", Some("gauge"), if self.repo.read(cx).branch.is_some() { "Uso y rama" } else { "Uso y contexto" }, look).on_click(cx.listener(|composer, _, _, cx| composer.open(Menu::Usage, cx))).into_any_element());
        if !self.draft(cx).empty() && !asked && !self.is_dictating(cx) {
            rows.push(entry("dictar-menu", Some("mic"), "Dictar por voz", look).on_click(cx.listener(|composer, _, window, cx| { composer.done(window, cx); composer.dictate(window, cx); })).into_any_element());
        }
        let (ways, interrupts) = self.deliveries(cx);
        if self.can_choose_when(cx) && ways.len() > 1 {
            let now = self.delivery(cx);
            rows.push(rule(look).into_any_element());
            for way in ways.into_iter().filter(|way| *way != now) {
                let label = if way == When::Now && interrupts { "Interrumpir y enviar".to_string() } else { format!("Entrega · {}", way_name(way).0) };
                rows.push(entry(SharedString::from(format!("entrega-{way:?}")), Some("history"), label, look).on_click(cx.listener(move |composer, _, window, cx| { composer.when = Some(way); composer.done(window, cx); })).into_any_element());
            }
        }
        rows.extend(self.elsewhere(look, cx));
        div().id("Más acciones").role(Role::Menu).aria_label("Más acciones").flex().flex_col().children(rows).into_any_element()
    }

    /// Las ventanas que toca este chat y los otros chats que pueden salir de él.
    fn elsewhere(&self, look: Look, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (chat, home) = (self.chat.read(cx), self.home.read(cx));
        let reaches = home.settings_of(&chat.id).a11y_enabled;
        let touched = reaches || chat.talk.state.items.iter().any(|item| item.as_tool().is_some_and(|tool| tool.a11y_events.as_ref().is_some_and(|events| !events.is_empty())));
        let alone = chat.group.is_none();
        let plans = alone && chat.provider != Provider::Antigravity && home.chat(&chat.id).is_some_and(|open| !is_general(&open.tab.project_id));
        let (id, reason) = (chat.id.clone(), self.stays(cx));
        let mut rows = Vec::new();
        if touched { rows.push(entry("actividad-por-ventana", Some("list"), "Actividad por ventana", look).on_click(cx.listener(|composer, _, window, cx| { composer.done(window, cx); windows::activity(&composer.chat, cx); })).into_any_element()); }
        if reaches { rows.push(entry("ventanas-compartidas", Some("sessions"), "Ventanas compartidas", look).on_click(cx.listener({ let id = id.clone(); move |composer, _, window, cx| { composer.done(window, cx); windows::scope(&id, cx); } })).into_any_element()); }
        let mut leave = |key: &'static str, mark: &'static str, label: &'static str, detail: &'static str, open: fn(&str, &mut Window, &mut App)| {
            let id = id.clone();
            let row = noted(key, mark, label, Some(reason.unwrap_or(detail)), look);
            rows.push(off(row, reason.is_some()).when(reason.is_none(), |row| row.on_click(cx.listener(move |composer, _, window, cx| { composer.done(window, cx); let id = id.clone(); window.defer(cx, move |window, cx| open(&id, window, cx)); }))).into_any_element());
        };
        if plans { leave("planear-aqui", "map", "Planear aquí", "Prepara un plan con otro agente sin salir de este chat.", setup::from_chat); }
        if alone { leave("continuar-con-otro", "rotate", "Continuar con otro agente", "Continúa este trabajo con otro perfil y conserva el contexto.", handoff::open); }
        rows
    }

    /// Por qué el trabajo no puede pasar todavía a otro chat.
    fn stays(&self, cx: &App) -> Option<&'static str> {
        let chat = self.chat.read(cx);
        let (talk, queue) = (&chat.talk, &chat.talk.queue);
        Some(match () {
            _ if talk.working() => "Disponible al terminar la respuesta. También puedes detenerla con Esc.",
            _ if self.resending() => "Espera a que termine de enviarse la edición.",
            _ if !queue.ready => "Cargando los mensajes pendientes de esta conversación.",
            _ if !queue.snapshot.messages.is_empty() || queue.snapshot.receipt.is_some() || !queue.snapshot.outbox.is_empty() => "Lee o cancela los mensajes en cola antes de cambiar de asistente.",
            _ if !talk.state.items.iter().any(|item| matches!(item, ChatItem::User(_) | ChatItem::Text(_))) => "Envía un mensaje para poder continuar este trabajo con otro asistente.",
            _ if chat.carried.is_some() => "Espera a que termine de entregarse el contexto.",
            _ => return None,
        })
    }

    // --- El modelo --------------------------------------------------------------------------

    pub(super) fn model_menu(&self, room: f32, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.chat.read(cx).talk.state;
        let name = match current_model(&state.models, state.model.as_deref(), state.model_choice.as_deref()) {
            Some(model) if model.value == "default" => model_description(model, &state.models).replace("Recomendado · ", ""),
            Some(model) => model.display_name.clone(),
            None => model_label(state.model.as_deref()).to_string(),
        };
        let open = self.menu == Some(Menu::Model);
        let label = format!("Modelo: {name}");
        let trigger = tip_closed(press("modelo", label.clone(), look), label, open).h(u(34.)).min_w_0().max_w(u(room)).px(u(if room < 80. { 4. } else { 9. })).gap(u(7.)).rounded(u(12.)).text_size(u(14.5)).font_weight(FontWeight::MEDIUM).text_color(look.text).hover(move |chip| chip.bg(look.hover))
            .child(div().min_w_0().truncate().child(name)).when(room >= 80., |chip| chip.child(icon("chevron", 12.).text_color(look.dim).with_transformation(Transformation::rotate(percentage(if open { 0.75 } else { 0.25 })))));
        self.popover("menu-modelo", &[Menu::Model], 316., trigger, false, Self::model_page, look, cx)
    }

    fn model_page(&mut self, look: Look, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (models, model, choice, effort, provider) = { let chat = self.chat.read(cx); let state = &chat.talk.state; (state.models.clone(), state.model.clone(), state.model_choice.clone(), state.effort.clone(), chat.provider) };
        let current = current_model(&models, model.as_deref(), choice.as_deref()).map(|model| model.value.clone());
        let (main, others) = split_models(&models);
        let row = |item: &ModelInfo, cx: &mut Context<Self>| {
            let (chosen, value) = (current.as_ref() == Some(&item.value), item.value.clone());
            let mark = icon(if item.value == "default" { "rotate" } else { emblem(provider) }, 16.).text_color(if chosen { look.accent_strong } else { look.muted });
            tip(option(SharedString::from(format!("modelo-{}", item.value)), Some(mark), model_name(item), None, chosen, look), model_description(item, &models))
                .on_click(cx.listener(move |composer, _, window, cx| { composer.done(window, cx); if !chosen { composer.act(json!({ "do": "model", "value": value }), cx); } })).into_any_element()
        };
        let mut rows: Vec<AnyElement> = main.iter().map(|item| row(item, cx)).collect();
        rows.extend(others.iter().filter(|item| current.as_ref() == Some(&item.value)).map(|item| row(item, cx)));
        if models.is_empty() { rows.push(div().px(u(10.)).py(u(8.)).text_size(u(12.)).text_color(look.muted).child("Esperando modelos…").into_any_element()); }
        let rest: Vec<_> = others.into_iter().filter(|item| current.as_ref() != Some(&item.value)).collect();
        if !rest.is_empty() {
            let shown = self.others;
            rows.push(press("otros-modelos", "Otros modelos", look).aria_expanded(shown).w_full().min_h(u(37.)).px(u(10.)).gap(u(10.)).rounded(u(12.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).hover(move |row| row.bg(look.hover))
                .child(icon("chevron", 14.).with_transformation(Transformation::rotate(percentage(if shown { 0.75 } else { 0.25 })))).child("Otros modelos").on_click(cx.listener(|composer, _, _, cx| { composer.others = !composer.others; cx.notify(); })).into_any_element());
            if shown { rows.extend(rest.into_iter().map(|item| row(item, cx))); }
        }
        let efforts = !supported_efforts(&models, model.as_deref(), choice.as_deref()).is_empty();
        div().id("Modelo").role(Role::Menu).aria_label("Modelo").flex().flex_col().child(menu_head("Modelo", None, vec![], self.close_button("cerrar-modelo", "Cerrar modelo", look, cx), look))
            .child(div().id("modelos").max_h(u(380.)).overflow_y_scroll().flex().flex_col().children(rows))
            .when(efforts, |menu| menu.child(rule(look)).child(entry("ir-a-esfuerzo", Some("gauge"), "Esfuerzo", look).child(leads(effort.as_deref().map_or("Predeterminado".to_string(), |effort| effort_label(effort).to_string()), look)).on_click(cx.listener(|composer, _, _, cx| composer.open(Menu::Effort, cx)))))
            .into_any_element()
    }

    // --- Permisos, esfuerzo y velocidad ------------------------------------------------------

    pub(super) fn settings_menu(&self, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.mode(cx);
        let chat = self.chat.read(cx);
        let label = modes(chat.provider, &chat.talk.extras, &mode).into_iter().find(|option| option.value == mode).map_or(mode.clone(), |option| option.label);
        let level = risk(&mode);
        let said = match level { Risk::Read => "Lectura", Risk::Ask => "Con aprobación", Risk::Edit => "Edición", Risk::Full => "Acceso total" };
        let (mark, ink) = match level { Risk::Full => (risk_color(level, look), risk_color(level, look)), Risk::Read | Risk::Edit => (risk_color(level, look), look.muted), Risk::Ask => (look.dim, look.muted) };
        let open = matches!(self.menu, Some(Menu::Settings | Menu::Effort));
        let trigger = tip_closed(press("ajustes", format!("Ajustes del agente: {label} · {said}"), look), format!("Permisos, esfuerzo y velocidad · {label}"), open).h(u(34.)).px(u(9.)).gap(u(7.)).rounded(u(12.)).text_size(u(14.)).text_color(ink).hover(move |chip| chip.bg(look.hover))
            .child(icon(if level == Risk::Full { "shield-alert" } else { "shield" }, 17.).text_color(mark)).when(self.wide.get() >= super::composer::TIGHT, |chip| chip.child(div().max_w(u(160.)).truncate().child(label)));
        self.popover("menu-ajustes", &[Menu::Settings, Menu::Effort], 316., trigger, false, Self::settings_page, look, cx)
    }

    fn settings_page(&mut self, look: Look, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mode = self.mode(cx);
        let (options, efforts, effort, speed, fast) = {
            let chat = self.chat.read(cx);
            let state = &chat.talk.state;
            let (model, choice) = (state.model.as_deref(), state.model_choice.as_deref());
            (modes(chat.provider, &chat.talk.extras, &mode), supported_efforts(&state.models, model, choice).into_iter().map(String::from).collect::<Vec<_>>(), state.effort.clone(), fast_speed(&state.models, model, choice).cloned(), state.fast)
        };
        let close = self.close_button("cerrar-ajustes", "Cerrar ajustes del agente", look, cx);
        if self.menu == Some(Menu::Effort) && !efforts.is_empty() {
            let rows: Vec<_> = efforts.iter().filter_map(|value| effort_level(value)).map(|level| {
                let chosen = effort.as_deref() == Some(level.value);
                option(SharedString::from(format!("esfuerzo-{}", level.value)), None, level.label, chosen.then(|| level.hint.into()), chosen, look).tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(level.hint).build(window, cx))
                    .when(!chosen, |row| row.on_click(cx.listener(move |composer, _, _, cx| composer.act(json!({ "do": "effort", "value": level.value }), cx))))
            }).collect();
            return div().id("Esfuerzo").role(Role::Dialog).aria_label("Esfuerzo").flex().flex_col().child(menu_head("Esfuerzo", Some(self.back_button("volver-a-ajustes", Menu::Settings, look, cx)), vec![], close, look)).children(rows).into_any_element();
        }
        let rows: Vec<_> = options.into_iter().map(|choice| {
            let (chosen, full) = (choice.value == mode, risk(&choice.value) == Risk::Full);
            let detail = (!choice.detail.is_empty() && (chosen || full)).then(|| choice.detail.clone().into());
            option(SharedString::from(format!("permiso-{}", choice.value)), Some(badge(&choice.value, look)), choice.label, detail, chosen, look).when(full, |row| row.text_color(risk_color(Risk::Full, look)))
                .when(!chosen, |row| row.on_click(cx.listener(move |composer, _, _, cx| composer.act(json!({ "do": "mode", "value": choice.value }), cx))))
        }).collect();
        div().id("Ajustes del agente").role(Role::Dialog).aria_label("Ajustes del agente").flex().flex_col().child(menu_head("Ajustes del agente", None, vec![], close, look)).child(heading("Permisos", look)).children(rows)
            .when(!efforts.is_empty() || speed.is_some(), |menu| menu.child(rule(look)))
            .when(!efforts.is_empty(), |menu| menu.child(entry("esfuerzo", Some("gauge"), "Esfuerzo", look).child(leads(effort.as_deref().map_or("Predeterminado".to_string(), |effort| effort_label(effort).to_string()), look)).on_click(cx.listener(|composer, _, _, cx| composer.open(Menu::Effort, cx)))))
            .when_some(speed, |menu, speed| menu.child(press("rapido", "Modo rápido", look).role(Role::Switch).aria_toggled(if fast { accesskit::Toggled::True } else { accesskit::Toggled::False }).w_full().min_h(u(37.)).px(u(10.)).py(u(7.)).gap(u(10.)).rounded(u(12.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).hover(move |row| row.bg(look.hover))
                .child(icon("bolt", 16.).text_color(if fast { look.accent_strong } else { look.muted }))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.)).child("Modo rápido").child(div().text_size(u(12.)).font_weight(FontWeight::NORMAL).text_color(look.muted).child(speed.hint)))
                .child(crate::ui::switch(fast, look)).on_click(cx.listener(move |composer, _, _, cx| composer.act(json!({ "do": "fast", "value": !fast }), cx)))))
            .into_any_element()
    }

    // --- Cuándo se entrega -------------------------------------------------------------------

    pub(super) fn delivery_menu(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let ((ways, _), now) = (self.deliveries(cx), self.delivery(cx));
        let text = match now { When::Now => "Ahora", When::Queue => "En cola", When::Auto => "Auto", When::After => "Después" };
        let chip = |id: &'static str| press(id, format!("Entrega del mensaje · {}", way_name(now).0), look).h(u(34.)).px(u(9.)).gap(u(6.)).rounded(u(12.)).text_size(u(12.)).text_color(look.muted).child(text);
        if ways.len() < 2 { return tip(chip("en-cola"), "El agente consulta tus mensajes en cola cuando llega a un punto adecuado").cursor_default().into_any_element(); }
        let trigger = chip("entrega").hover(move |chip| chip.bg(look.hover).text_color(look.text)).child(icon("chevron", 11.).text_color(look.dim).with_transformation(Transformation::rotate(percentage(0.25))));
        self.popover("menu-entrega", &[Menu::Delivery], 300., trigger, true, Self::delivery_page, look, cx).into_any_element()
    }

    fn delivery_page(&mut self, look: Look, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ((ways, interrupts), now) = (self.deliveries(cx), self.delivery(cx));
        div().id("Entrega del mensaje").role(Role::Menu).aria_label("Entrega del mensaje").flex().flex_col().children(ways.into_iter().map(|way| {
            let (label, detail) = way_name(way);
            let detail = if way == When::Now && interrupts { "Interrumpe la tarea actual para enviar el mensaje" } else { detail };
            option(SharedString::from(format!("entregar-{way:?}")), None, label, Some(detail.into()), way == now, look).on_click(cx.listener(move |composer, _, window, cx| { composer.when = Some(way); composer.done(window, cx); }))
        })).into_any_element()
    }
}

fn way_name(way: When) -> (&'static str, &'static str) {
    match way {
        When::Auto => ("Automático", "Incorpora tu indicación durante la tarea, sin detenerla"),
        When::After => ("Después", "Guarda este mensaje para el siguiente turno"),
        When::Queue => ("En cola", "El agente decide cuándo leer el mensaje"),
        When::Now => ("Enviar ahora", "Entrega el mensaje durante el trabajo en curso"),
    }
}

/// Un menú que se abre por encima de toda la caja: su alto solo se sabe al dibujarla.
#[derive(IntoElement)]
struct Above { composer: Entity<Composer>, popover: Popover }

impl RenderOnce for Above {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement { let offset = self.composer.read(cx).above(window); self.popover.offset(offset) }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use trex_engine::session::ModeChoice;

    use super::*;

    #[test]
    fn the_mode_in_use_is_always_among_the_options() {
        let names = |provider, extras: &SessionExtras, current: &str| modes(provider, extras, current).into_iter().map(|mode| mode.label).collect::<Vec<_>>();
        let none = SessionExtras::default();
        assert_eq!(names(Provider::Claude, &none, "plan"), ["Preguntar", "Aceptar ediciones", "Planificar", "Acceso total"]);
        assert_eq!(names(Provider::Claude, &none, "dontAsk").last().unwrap(), "No preguntar");
        assert_eq!(names(Provider::Antigravity, &none, "ask"), ["Preguntar"]);
        let told = SessionExtras { modes: Some(vec![ModeChoice { value: "code".into(), label: "Código".into(), description: None }]), ..SessionExtras::default() };
        assert_eq!(names(Provider::Antigravity, &told, "code"), ["Código"], "manda lo que anuncia el asistente");
    }

    #[test]
    fn what_a_mode_can_do_alone_decides_its_colour() {
        assert_eq!(["plan", "default", "acceptEdits", "bypassPermissions", "read-only", "auto", "full", "code"].map(risk), [Risk::Read, Risk::Ask, Risk::Edit, Risk::Full, Risk::Read, Risk::Edit, Risk::Full, Risk::Ask]);
    }
}
