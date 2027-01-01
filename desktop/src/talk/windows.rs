//! Las ventanas del equipo que un chat lee y controla por accesibilidad: lo que hizo en cada una y cuáles puede tocar. De
//! `src/components/chat/WindowActivityDialog.tsx` y `WindowScopeDialog.tsx`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Value};
use trex_engine::chat::describe::{a11y_window_history, A11yWindowHistory};
use trex_engine::chat::state::A11yOutcome;

use crate::chat::Chat;
use crate::link::run;
use crate::look::Look;
use crate::over::{self, Sheet};
use crate::ui::{button, chevron, off, press, scratch, switch, u, Kind, Pressable};

const WIDTH: f32 = 520.;

// --- Lo que hizo -----------------------------------------------------------------------------------

struct Activity { windows: Vec<A11yWindowHistory>, open: Vec<bool> }

/// Lo que ha hecho el chat en cada ventana, lo último primero.
pub fn activity(chat: &Entity<Chat>, cx: &mut App) {
    let windows = a11y_window_history(&chat.read(cx).talk.state.items);
    let view = cx.new(|_| Activity { open: (0..windows.len()).map(|at| at == 0).collect(), windows });
    over::open(Sheet::titled("Actividad de acceso", WIDTH), view, None, cx);
}

fn operation(tool: &str) -> &str {
    match tool {
        "snapshot" => "Leer ventana", "find" => "Buscar control", "get" => "Leer control", "wait" => "Esperar condición", "status" => "Diagnosticar ventana", "click" => "Pulsar", "set_value" => "Cambiar valor",
        "toggle" => "Cambiar casilla", "expand" => "Cambiar despliegue", "select" => "Seleccionar", "scroll" => "Desplazar", "scroll_to" => "Ir al control", "window" => "Cambiar estado de la ventana", "press" => "Enviar atajo", "screenshot" => "Capturar", other => other,
    }
}

fn outcome(outcome: &A11yOutcome) -> &'static str { match outcome { A11yOutcome::Done => "Completado", A11yOutcome::Verified => "Verificado", A11yOutcome::Error => "Error", A11yOutcome::Pending => "Pendiente en la aplicación" } }

fn area(area: &str) -> String {
    if area == "window" { return "Ventana completa".into(); }
    [("element", "Control"), ("region", "Región")].into_iter().find_map(|(from, to)| Some(format!("{to}{}", area.strip_prefix(from)?))).unwrap_or_else(|| area.into())
}

impl Render for Activity {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let small = |text: String| div().text_size(u(12.)).text_color(look.muted).child(text);
        let windows = self.windows.iter().enumerate().map(|(at, window)| {
            let name = [&window.title, &window.app, &window.window_id].into_iter().find(|name| !name.is_empty()).cloned().unwrap_or_default();
            let head = press(("ventana", at), format!("{name}, {} acciones", window.events.len()), look).aria_expanded(self.open[at]).w_full().gap(u(8.)).py(u(9.)).px(u(8.)).rounded(u(12.)).hover(move |row| row.bg(look.hover))
                .child(chevron(self.open[at], 11., look.dim)).child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name)).child(small(window.events.len().to_string()))
                .on_click(cx.listener(move |activity, _, _, cx| { activity.open[at] = !activity.open[at]; cx.notify(); }));
            let events = self.open[at].then(|| div().ml(u(13.)).mb(u(8.)).pl(u(14.)).border_l_1().border_color(look.border).flex().flex_col().children(window.events.iter().map(|event| {
                let where_to = [event.control.clone(), event.reference.clone(), area(&event.area)].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" · ");
                div().py(u(8.)).flex().flex_col().gap(u(2.)).child(div().flex().justify_between().gap(u(12.)).child(div().font_weight(FontWeight::SEMIBOLD).child(operation(&event.tool).to_string())).child(small(outcome(&event.outcome).into()).when(event.outcome == A11yOutcome::Error, |text| text.text_color(look.danger))))
                    .when(!where_to.is_empty(), |row| row.child(small(where_to)))
            })));
            div().flex_none().flex().flex_col().child(head).children(events)
        }).collect::<Vec<_>>();
        div().id("actividad-de-acceso").min_h_0().overflow_y_scroll().flex().flex_col().px(u(12.)).py(u(12.)).text_size(u(13.))
            .when(windows.is_empty(), |page| page.child(div().id("sin-actividad").role(Role::Status).px(u(8.)).py(u(8.)).text_color(look.muted).child("Aún no hay actividad en este chat."))).children(windows)
    }
}

// --- Las que comparte --------------------------------------------------------------------------------

#[derive(Deserialize)]
struct Shown { token: String, title: String, app: String }
#[derive(Deserialize)]
struct Shared { windows: Vec<Shown>, selected: Option<Vec<String>> }

struct Scope { chat: String, windows: Option<Vec<Shown>>, chosen: Option<Vec<String>>, saving: bool, error: Option<SharedString>, stops: [FocusHandle; 2] }

/// Qué ventanas puede leer y controlar este chat en su próxima acción.
pub fn scope(chat: &str, cx: &mut App) {
    let answer = run("trex_a11y_windows", json!({ "sessionId": chat }), cx);
    let view = cx.new(|cx: &mut Context<Scope>| {
        cx.spawn(async move |scope, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into())).and_then(|shared| serde_json::from_value::<Shared>(shared).map_err(|error| error.to_string()));
            let _ = scope.update(cx, |scope, cx| { match answer { Ok(shared) => (scope.windows, scope.chosen) = (Some(shared.windows), shared.selected), Err(why) => scope.error = Some(why.into()) } cx.notify(); });
        }).detach();
        Scope { chat: chat.into(), windows: None, chosen: None, saving: false, error: None, stops: [cx.focus_handle(), cx.focus_handle()] }
    });
    over::open(Sheet::titled("Ventanas compartidas", WIDTH), view, None, cx);
}

impl Scope {
    fn save(&mut self, cx: &mut Context<Self>) {
        let answer = run("trex_a11y_save_scope", json!({ "sessionId": self.chat, "selected": self.chosen }), cx);
        (self.saving, self.error) = (true, None);
        cx.spawn(async move |scope, cx| {
            let answer: Result<Value, String> = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into()));
            let _ = scope.update(cx, |scope, cx| { scope.saving = false; match answer { Ok(_) => cx.defer(over::close), Err(why) => scope.error = Some(why.into()) } cx.notify(); });
        }).detach();
        cx.notify();
    }

    /// «Todas las ventanas» o «Solo las seleccionadas».
    fn way(&self, at: usize, label: &'static str, look: Look, cx: &mut Context<Self>) -> Pressable {
        let on = (at == 1) == self.chosen.is_some();
        let dot = div().flex_none().size(u(14.)).rounded_full().border_1().flex().items_center().justify_center().border_color(if on { look.accent_strong } else { look.strong }).when(on, |dot| dot.child(div().size(u(7.)).rounded_full().bg(look.accent_strong)));
        press(("reparto", at), label, look).track_focus(&self.stops[at].clone().tab_stop(on)).role(Role::RadioButton).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).w_full().gap(u(10.)).px(u(8.)).py(u(8.)).rounded(u(12.)).child(dot).child(label)
            .when(!self.saving && !on, |row| row.hover(move |row| row.bg(look.hover)).on_click(cx.listener(move |scope, _, _, cx| { scope.chosen = (at == 1).then(Vec::new); cx.notify(); })))
    }
}

impl Render for Scope {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let saving = self.saving;
        let quiet = |text: &'static str| div().px(u(8.)).py(u(8.)).text_size(u(12.)).text_color(look.muted).child(text);
        let body = self.windows.as_ref().map(|windows| {
            let ways = div().id("acceso-por-accesibilidad").role(Role::RadioGroup).aria_label("Acceso por accesibilidad").flex().flex_col().child(self.way(0, "Todas las ventanas", look, cx)).child(self.way(1, "Solo las seleccionadas", look, cx))
                .when(!saving, |group| group.on_key_down(cx.listener(|scope, event: &KeyDownEvent, window, cx| if matches!(&*event.keystroke.key, "up" | "down" | "left" | "right") {
                    cx.stop_propagation();
                    scope.chosen = if scope.chosen.is_some() { None } else { Some(Vec::new()) };
                    window.focus(&scope.stops[usize::from(scope.chosen.is_some())], cx);
                    cx.notify();
                })));
            let list = self.chosen.as_ref().map(|chosen| div().mt(u(10.)).pt(u(6.)).border_t_1().border_color(look.subtle).flex().flex_col()
                .when(!chosen.is_empty(), |list| list.child(div().flex().child(off(button("desmarcar", "Desmarcar todas", Kind::Ghost, look), saving).when(!saving, |button| button.on_click(cx.listener(|scope, _, _, cx| { scope.chosen = Some(Vec::new()); cx.notify(); }))))))
                .when(windows.is_empty(), |list| list.child(quiet("No hay ventanas disponibles.")))
                .children(windows.iter().enumerate().map(|(at, shown)| {
                    let (on, token) = (chosen.contains(&shown.token), shown.token.clone());
                    let row = press(("compartida", at), format!("{}, {}", shown.title, shown.app), look).role(Role::Switch).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).w_full().justify_between().gap(u(12.)).px(u(8.)).py(u(8.)).rounded(u(12.))
                        .child(div().min_w_0().flex().flex_col().gap(u(3.)).child(div().truncate().child(shown.title.clone())).child(div().text_size(u(12.)).text_color(look.muted).child(shown.app.clone()))).child(switch(on, look));
                    row.when(!saving, |row| row.hover(move |row| row.bg(look.hover)).on_click(cx.listener(move |scope, _, _, cx| {
                        let Some(chosen) = &mut scope.chosen else { return };
                        if on { chosen.retain(|known| *known != token); } else { chosen.push(token.clone()); }
                        cx.notify();
                    })))
                }))
                .when(chosen.iter().any(|token| !windows.iter().any(|shown| shown.token == *token)), |list| list.child(quiet("Algunas ventanas compartidas ya no están abiertas."))));
            div().flex().flex_col().child(ways).children(list)
        });
        let ready = self.windows.is_some() && !saving;
        let act = |button: Pressable| button.h(u(34.)).px(u(14.)).text_size(u(13.));
        div().min_h_0().w_full().flex().flex_col()
            .child(div().id("ventanas-del-equipo").min_h_0().overflow_y_scroll().flex().flex_col().gap(u(8.)).px(u(12.)).py(u(14.)).text_size(u(13.))
                .child(div().px(u(8.)).line_height(relative(1.6)).text_color(look.muted).child("El agente podrá leer y controlar estas ventanas en su próxima acción."))
                .children(self.error.clone().map(|why| div().id("fallo-de-ventanas").role(Role::Alert).px(u(8.)).text_size(u(12.)).text_color(look.danger).child(why)))
                .when(self.windows.is_none() && self.error.is_none(), |page| page.child(div().id("buscando-ventanas").role(Role::Status).flex().items_center().gap(u(8.)).px(u(8.)).text_color(look.muted).child(scratch("buscando", 14., look.muted, window, cx)).child("Buscando ventanas abiertas…")))
                .children(body))
            .child(div().flex_none().flex().justify_end().gap(u(8.)).px(u(20.)).py(u(12.)).border_t_1().border_color(look.border).bg(look.surface).rounded_b(u(21.))
                .child(off(act(button("cancelar-ventanas", "Cancelar", Kind::Plain, look)), saving).when(!saving, |button| button.on_click(|_, _, cx| over::close(cx))))
                .child(off(act(button("guardar-ventanas", "Guardar", Kind::Primary, look)), !ready).when(ready, |button| button.on_click(cx.listener(|scope, _, _, cx| scope.save(cx))))))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn what_it_touched_is_said_in_plain_words() {
        assert_eq!([area("window"), area("element 3"), area("region 10,20"), area("otra")], ["Ventana completa", "Control 3", "Región 10,20", "otra"]);
        assert_eq!((operation("set_value"), operation("nuevo")), ("Cambiar valor", "nuevo"));
    }
}
