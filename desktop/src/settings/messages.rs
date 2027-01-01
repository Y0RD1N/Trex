//! Mensajes en cola y Resumen automático. De `SettingsPanel.tsx` y `AutoCompactSettings.tsx`.
use std::collections::HashMap;

use gpui_kit::component::input::{InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::format::format_number;

use super::draft::Draft;
use super::parts::{self, Name};
use crate::look::Look;
use crate::ui::{field, u};

pub struct Messages(pub Entity<Draft>);

impl Render for Messages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let name = Name::new("Entrega automática").hint("El agente recibe tus indicaciones mientras trabaja. Elige «Después» para reservar un mensaje o desactiva esta opción para usar la cola de forma habitual.");
        parts::rows([parts::flag("autoDeliverMessages", name, &self.0, look, window, cx).into_any_element()], look)
    }
}

/// Un asistente que sabe resumir solo: el valor propuesto y sus límites, como en `launch::auto_compact`.
struct Rule { id: &'static str, name: &'static str, usual: u64, least: u64, most: u64, info: &'static str, detail: Option<&'static str> }

const RULES: [Rule; 3] = [
    Rule { id: "claude", name: "Claude Code", usual: 400_000, least: 100_000, most: 1_000_000, info: "Sin esta opción, Claude Code elige el momento por su cuenta, cerca del límite del modelo.",
        detail: Some("Claude Code lo toma como tamaño de la ventana y resume unos 33.000 tokens antes, para dejar sitio al resumen.") },
    Rule { id: "codex", name: "Codex", usual: 300_000, least: 50_000, most: 1_000_000, info: "Sin esta opción, Codex resume cuando la ventana del modelo está casi llena.", detail: None },
    Rule { id: "trex", name: "Trex CLI", usual: 128_000, least: 16_000, most: 1_000_000, info: "Sin esta opción se aplica el ajuste del propio Trex CLI (128.000 tokens si no lo has cambiado).", detail: None },
];
/// Lo que sube y baja con las flechas.
const STEP: u64 = 10_000;

impl Rule {
    fn read(&self, all: &Value) -> (bool, u64) {
        let saved = &all[self.id];
        (saved["enabled"] == true, saved["tokens"].as_u64().filter(|tokens| *tokens > 0).map_or(self.usual, |tokens| tokens.clamp(self.least, self.most)))
    }

    fn valid(&self, text: &str) -> Option<u64> { text.trim().parse().ok().filter(|tokens| (self.least..=self.most).contains(tokens)) }
}

pub struct Summary { draft: Entity<Draft>, fields: HashMap<&'static str, Entity<InputState>> }

impl Summary {
    pub fn new(draft: Entity<Draft>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = RULES.iter().map(|rule| {
            let tokens = rule.read(draft.read(cx).get("autoCompact")).1;
            let field = cx.new(|cx| InputState::new(window, cx).default_value(tokens.to_string()));
            cx.subscribe_in(&field, window, move |page, field, event: &InputEvent, window, cx| match event {
                InputEvent::Change => { let typed = rule.valid(&field.read(cx).value()); if let Some(tokens) = typed { page.set(rule, None, Some(tokens), cx); } cx.notify(); }
                // Un valor a medias o fuera de los límites no se guarda: al salir vuelve el último que valía.
                InputEvent::Blur => page.restore(rule, window, cx),
                _ => {}
            }).detach();
            (rule.id, field)
        }).collect();
        cx.observe_in(&draft, window, |page, _, window, cx| for rule in &RULES { if !page.fields[rule.id].focus_handle(cx).is_focused(window) { page.restore(rule, window, cx); } }).detach();
        Self { draft, fields }
    }

    fn set(&mut self, rule: &Rule, on: Option<bool>, tokens: Option<u64>, cx: &mut Context<Self>) {
        self.draft.update(cx, |draft, cx| {
            let mut all = draft.get("autoCompact").clone();
            let (was, had) = rule.read(&all);
            all[rule.id] = json!({ "enabled": on.unwrap_or(was), "tokens": tokens.unwrap_or(had) });
            draft.set("autoCompact", all, cx);
        });
    }

    fn restore(&mut self, rule: &Rule, window: &mut Window, cx: &mut Context<Self>) {
        let good = rule.read(self.draft.read(cx).get("autoCompact")).1.to_string();
        self.fields[rule.id].update(cx, |field, cx| if field.value() != good { field.set_value(good, window, cx); });
    }

    fn step(&mut self, rule: &Rule, up: bool, window: &mut Window, cx: &mut Context<Self>) {
        let now = rule.read(self.draft.read(cx).get("autoCompact")).1;
        self.set(rule, None, Some(if up { now + STEP } else { now.saturating_sub(STEP) }.clamp(rule.least, rule.most)), cx);
        self.restore(rule, window, cx);
        cx.stop_propagation();
    }

    fn rule(&self, rule: &'static Rule, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let on = rule.read(self.draft.read(cx).get("autoCompact")).0;
        let page = cx.entity();
        let head = parts::toggle(SharedString::from(format!("resumen-{}", rule.id)), Name::new(rule.name).info(rule.info), on, look, window, cx, move |on, _, cx| page.update(cx, |page, cx| page.set(rule, Some(on), None, cx)));
        head.when(on, |row| {
            let state = &self.fields[rule.id];
            let bad = rule.valid(&state.read(cx).value()).is_none();
            let input = div().w(u(220.)).flex().items_center().gap(u(8.))
                .capture_action(cx.listener(move |page, _: &MoveUp, window, cx| page.step(rule, true, window, cx))).capture_action(cx.listener(move |page, _: &MoveDown, window, cx| page.step(rule, false, window, cx)))
                .child(div().flex_1().min_w_0().child(field(state, format!("Resumir {} al llegar a", rule.name), look, window, cx).when(bad, |field| field.border_color(look.danger))))
                .child(div().text_size(u(11.)).text_color(look.dim).child("tokens"));
            let mut name = Name::new("Resumir al llegar a").hint(format!("de {} a {} tokens", format_number(rule.least as f64), format_number(rule.most as f64)));
            if let Some(detail) = rule.detail { name = name.info(detail); }
            row.child(parts::row(name, input, look, window, cx).pb(u(16.)))
        })
    }
}

impl Render for Summary {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let rows: Vec<Div> = RULES.iter().enumerate().map(|(at, rule)| self.rule(rule, look, window, cx).when(at > 0, |row| row.border_t_1().border_color(look.edge))).collect();
        let info = "Al superar el umbral, el asistente resume la conversación y cada turno relee menos contexto: suele gastar menos del plan en conversaciones largas. A cambio, un resumen puede perder detalles.";
        parts::block(look).child(parts::head("Resumen automático", Some(info), look, window, cx)).children(rows)
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_threshold_out_of_range_is_not_taken() {
        let codex = &RULES[1];
        assert_eq!(["300000", " 50000 ", "49999", "1000001", "", "1e5", "-5", "12.5"].map(|text| codex.valid(text)), [Some(300_000), Some(50_000), None, None, None, None, None, None]);
        assert_eq!(codex.read(&json!({ "codex": { "enabled": true, "tokens": 0 } })), (true, 300_000));
        assert_eq!(codex.read(&json!({ "codex": { "tokens": 10 } })), (false, 50_000));
        assert_eq!(codex.read(&Value::Null), (false, 300_000));
    }
}
