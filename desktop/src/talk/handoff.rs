//! «Continuar con otro asistente»: el contexto de un chat, para seguir el trabajo en otro con otra cuenta. El original se queda
//! como está. De `src/components/HandoffDialog.tsx`; el contexto lo prepara y lo entrega el servidor.
use std::collections::HashMap;

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chats::Packed;
use trex_engine::handoff::DEFAULT_HANDOFF_INSTRUCTION;
use trex_engine::launch::profiles::target_reason;

use super::stage::{chooser, model_choices, Catalog, Catalogs, Target};
use crate::home::{agent_name, emblem, Home};
use crate::link::ask;
use crate::look::{icon, Look, MONO};
use crate::nav;
use crate::over::{self, Sheet};
use crate::ui::{button, chevron, off, press, scratch, u, Kind, Pressable, BASE};

const LOST: &str = "Se perdió la conexión con el servidor.";

pub struct Handoff {
    home: Entity<Home>,
    chat: String,
    /// Las cuentas de cuando se abrió, y dónde está el teclado en cada una.
    targets: Vec<(Target, FocusHandle)>,
    at: Option<usize>,
    catalogs: Entity<Catalogs>,
    /// El modelo elegido en cada cuenta.
    models: HashMap<String, String>,
    words: Entity<TextareaState>,
    /// El contexto guardado, o por qué no se pudo. `None` mientras se prepara.
    packed: Option<Result<Packed, SharedString>>,
    peek: bool,
    sending: bool,
    error: Option<SharedString>,
}

/// Prepara la continuación de un chat.
pub fn open(chat: &str, window: &mut Window, cx: &mut App) {
    let Some(home) = nav::whole(cx) else { return };
    let Some(source) = home.read(cx).chat(chat) else { return };
    let (from, project) = (source.tab.launch.as_ref().and_then(|launch| launch.profile_id.clone()), source.tab.project_id.clone());
    let known = home.read(cx);
    let targets: Vec<Target> = known.agents_of(&project).map(|profile| Target { reason: target_reason(profile, from.as_deref(), known.settings_of(&project)), profile: profile.clone() }).collect();
    let free = |usual: bool| targets.iter().position(|target| target.reason.is_none() && (!usual || target.profile.id == known.settings_of(&project).default_profile_id));
    let at = free(true).or_else(|| free(false));
    let targets: Vec<(Target, FocusHandle)> = targets.into_iter().map(|target| (target, cx.focus_handle())).collect();
    let first = at.map(|at| targets[at].1.clone());
    let packing = ask("chat.pack", json!({ "chat": chat }), cx);
    let chat = chat.to_string();
    let view = cx.new(|cx| {
        let words = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8).placeholder(DEFAULT_HANDOFF_INSTRUCTION).default_value(DEFAULT_HANDOFF_INSTRUCTION));
        let catalogs = cx.new(|_| Catalogs::new(&project));
        cx.observe(&catalogs, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |handoff, cx| {
            let packed = packing.await.unwrap_or_else(|_| Err(LOST.into())).and_then(|packed| serde_json::from_value(packed).map_err(|error| error.to_string())).map_err(Into::into);
            let _ = handoff.update(cx, |handoff: &mut Handoff, cx| { handoff.packed = Some(packed); cx.notify(); });
        }).detach();
        let mut handoff = Handoff { home, chat, targets, at: None, catalogs, models: HashMap::new(), words, packed: None, peek: false, sending: false, error: None };
        if let Some(at) = at { handoff.pick(at, cx); }
        handoff
    });
    over::open(Sheet::titled("Continuar con otro asistente", 680.), view, first, cx);
}

impl Handoff {
    fn target(&self) -> Option<&Target> { self.at.map(|at| &self.targets[at].0) }

    fn pick(&mut self, at: usize, cx: &mut Context<Self>) {
        self.at = Some(at);
        let profile = self.targets[at].0.profile.id.clone();
        self.catalogs.update(cx, |catalogs, cx| catalogs.want(&profile, cx));
        cx.notify();
    }

    /// Con las flechas se pasa por las que se pueden elegir.
    fn turn(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.targets.len() as isize;
        let from = self.at.map_or(0, |at| at as isize);
        let Some(to) = (1..=count).map(|step| (from + by * step).rem_euclid(count) as usize).find(|at| self.targets[*at].0.reason.is_none()) else { return };
        window.focus(&self.targets[to].1, cx);
        self.pick(to, cx);
    }

    fn model(&self) -> &str { self.target().and_then(|target| self.models.get(&target.profile.id)).map_or("", |model| model) }

    fn ready(&self, cx: &App) -> bool {
        let Some(target) = self.target() else { return false };
        let known = match self.catalogs.read(cx).of(&target.profile.id) { Catalog::Loading => false, Catalog::Failed(_) => self.model().is_empty(), Catalog::Ready(models) => self.model().is_empty() || models.iter().any(|model| model.value == self.model()) };
        known && !self.sending && matches!(self.packed, Some(Ok(_)))
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (true, Some(target), Some(Ok(packed))) = (self.ready(cx), self.target(), &self.packed) else { return };
        let words = self.words.read(cx).value().trim().to_string();
        let answer = ask("chat.handoff", json!({ "chat": self.chat, "package": packed.id, "profile": target.profile.id, "model": Some(self.model()).filter(|model| !model.is_empty()), "instruction": if words.is_empty() { DEFAULT_HANDOFF_INSTRUCTION } else { &words } }), cx);
        (self.sending, self.error) = (true, None);
        cx.spawn_in(window, async move |handoff, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err(LOST.into()));
            let _ = handoff.update_in(cx, |handoff, window, cx| {
                handoff.sending = false;
                match answer { Ok(id) => { let id = id.as_str().unwrap_or_default().to_string(); over::then(window, cx, move |_, cx| nav::expect(id, cx)); } Err(why) => handoff.error = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn choice(&self, at: usize, from: Option<&str>, look: Look, cx: &mut Context<Self>) -> Pressable {
        let (Target { profile, reason }, focus) = &self.targets[at];
        let (on, idle, product) = (self.at == Some(at), reason.is_some() || self.sending, agent_name(profile.provider));
        let ink = if reason.is_some() { look.dim } else { look.text };
        let radio = div().flex_none().size(u(14.)).rounded_full().border_1().flex().items_center().justify_center().border_color(if on { look.accent_strong } else { look.strong }).when(on, |dot| dot.child(div().size(u(7.)).rounded_full().bg(look.accent_strong)));
        let row = press(SharedString::from(format!("destino-{}", profile.id)), profile.name.clone(), look).track_focus(&focus.clone().tab_stop(on)).role(Role::RadioButton).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False })
            .when_some(*reason, |row, reason| row.aria_description(reason).cursor_default()).min_w_0().gap(u(8.)).px(u(10.)).py(u(9.)).rounded(u(16.)).when(on, |row| row.bg(look.selected)).when(!idle && !on, |row| row.hover(move |row| row.bg(look.hover)))
            .child(radio).child(icon(emblem(profile.provider), 19.).flex_none().text_color(if reason.is_some() { look.dim } else { look.muted }))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(u(4.)).text_size(u(11.)).child(div().text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(ink).child(profile.name.clone()))
                .when(profile.name != product, |text| text.child(div().text_color(look.dim).child(product))).children(reason.map(|reason| div().line_height(relative(1.5)).text_color(look.muted).child(reason))))
            .when(from == Some(&profile.id), |row| row.child(div().flex_none().self_start().px(u(4.)).py(u(2.)).rounded(u(6.)).bg(look.selected).text_size(u(11.)).text_color(look.dim).child("Actual")));
        row.when(!idle, |row| row.on_click(cx.listener(move |handoff, _, _, cx| handoff.pick(at, cx))))
    }

    /// El modelo de la cuenta elegida y lo que se sabe de su catálogo.
    fn models(&self, target: &Target, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let id = target.profile.id.clone();
        let hint = |text: SharedString| div().id("ayuda-del-modelo").role(Role::Status).flex_1().min_w_0().flex().items_center().gap(u(6.)).text_size(u(11.)).line_height(relative(1.6)).text_color(look.dim).child(div().min_w_0().child(text));
        let (models, loading, note) = match self.catalogs.read(cx).of(&id) {
            Catalog::Ready(models) => (models.clone(), false, hint("Se usará desde el primer mensaje de esta continuación.".into()).into_any_element()),
            Catalog::Loading => (std::rc::Rc::from([]), true, div().flex().items_center().gap(u(6.)).child(scratch("leyendo-modelos", 13., look.dim, window, cx)).child(hint(format!("Cargando modelos de {}…", target.profile.name).into())).into_any_element()),
            Catalog::Failed(why) => {
                let (catalogs, id) = (self.catalogs.clone(), id.clone());
                let retry = div().flex().items_start().gap(u(10.)).child(hint(format!("No se pudieron cargar los modelos: {why} Puedes usar el predeterminado del perfil.").into()))
                    .child(off(button("reintentar-modelos", "Reintentar modelos", Kind::Ghost, look), self.sending).when(!self.sending, |button| button.on_click(move |_, _, cx| catalogs.update(cx, |catalogs, cx| catalogs.read(&id, cx)))));
                (std::rc::Rc::from([]), false, retry.into_any_element())
            }
        };
        let (me, choices) = (cx.entity(), model_choices(&models, ("Predeterminado del perfil", "Usa el modelo configurado en este perfil."), "Recomendado por el asistente"));
        div().flex().flex_col().gap(u(8.)).child(label("Modelo para continuar", look))
            .child(chooser("modelo-para-continuar".into(), "Modelo para continuar".into(), choices, self.model(), loading || self.sending, None, look, move |model, _, cx| me.update(cx, |handoff, cx| { handoff.models.insert(id.clone(), model.into()); cx.notify(); }))).child(note)
    }
}

fn label(text: &'static str, look: Look) -> Div { div().text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).child(text) }

/// «3 mensajes disponibles · historial local.»
fn summary(packed: &Packed) -> String {
    let plural = |count: usize, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
    let images = if packed.images_omitted > 0 { format!(" · {}", plural(packed.images_omitted, "imagen omitida", "imágenes omitidas")) } else { String::new() };
    format!("{} · {}{images}.", plural(packed.message_count, "mensaje disponible", "mensajes disponibles"), if packed.truncated { "contexto acotado" } else { "historial local" })
}

impl Render for Handoff {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let narrow = window.viewport_size().width / window.rem_size() * BASE < 540.;
        let (from, source) = {
            let home = self.home.read(cx);
            let open = home.chat(&self.chat);
            let launch = open.and_then(|open| open.tab.launch.as_ref());
            let line = |size: f32, ink: Hsla, text: String| div().text_size(u(size)).text_color(ink).child(text);
            (launch.and_then(|launch| launch.profile_id.clone()), open.map(|open| div().flex_none().flex().items_center().gap(u(12.)).py(u(4.))
                .child(div().flex_none().size(u(42.)).flex().items_center().justify_center().text_color(look.accent_strong).child(icon(open.mark(), 21.)))
                .child(div().min_w_0().flex().flex_col().gap(u(4.)).child(line(11., look.muted, launch.and_then(|launch| launch.profile_name.clone()).unwrap_or_else(|| agent_name(open.provider).into())))
                    .child(line(14., look.text, Some(open.title.clone()).filter(|title| !title.is_empty()).unwrap_or_else(|| "Conversación".into())).font_weight(FontWeight::MEDIUM)).children(home.project_of(open).map(|project| line(11., look.dim, project.name.clone()))))))
        };
        let all: Vec<_> = (0..self.targets.len()).map(|at| self.choice(at, from.as_deref(), look, cx)).collect();
        let mut rows: Vec<Div> = Vec::new();
        let mut all = all.into_iter().peekable();
        while all.peek().is_some() { rows.push(div().flex().gap(u(8.)).children(all.by_ref().take(if narrow { 1 } else { 2 }).map(|one| one.flex_1())).when(!narrow && all.peek().is_none() && self.targets.len() % 2 == 1, |row| row.child(div().flex_1()))); }
        let status = |text: SharedString, ink: Hsla, role: Role| div().id("estado-del-contexto").role(role).flex_none().flex().items_center().gap(u(6.)).text_size(u(11.)).line_height(relative(1.6)).text_color(ink).child(div().min_w_0().child(text));
        let state = match (&self.error, &self.packed) {
            (Some(why), _) | (_, Some(Err(why))) => status(why.clone(), look.danger, Role::Alert).into_any_element(),
            (_, Some(Ok(packed))) => status(summary(packed).into(), look.muted, Role::Status).into_any_element(),
            _ => div().flex_none().flex().items_center().gap(u(6.)).child(scratch("preparando", 13., look.muted, window, cx)).child(status("Preparando contexto…".into(), look.muted, Role::Status)).into_any_element(),
        };
        let here = self.words.focus_handle(cx).contains_focused(window, cx);
        let content = match &self.packed { Some(Ok(packed)) => Some(SharedString::from(packed.content.clone())), _ => None };
        let peek = content.map(|content| div().flex_none().flex().flex_col().rounded(u(16.)).border_1().border_color(look.border).overflow_hidden()
            .child(press("contexto-compartido", "Contexto compartido", look).aria_expanded(self.peek).w_full().gap(u(6.)).px(u(12.)).py(u(9.)).rounded(u(15.)).text_size(u(13.)).hover(move |row| row.bg(look.hover)).child(chevron(self.peek, 11., look.dim)).child("Contexto compartido").on_click(cx.listener(|handoff, _, _, cx| { handoff.peek = !handoff.peek; cx.notify(); })))
            .when(self.peek, |fold| fold.child(div().border_t_1().border_color(look.border).child(div().id("texto-del-contexto").role(Role::Group).aria_label("Contexto para el nuevo asistente").max_h(u(240.)).overflow_y_scroll().p(u(12.)).bg(look.sidebar).font_family(MONO).text_size(u(11.)).line_height(relative(1.7)).text_color(look.muted).child(content)))));
        let ready = self.ready(cx);
        let go = if self.sending { "Abriendo conversación…".to_string() } else { self.target().map_or("Continuar".into(), |target| format!("Continuar con {}", target.profile.name)) };
        let act = |button: Pressable| button.h(u(34.)).px(u(14.)).text_size(u(13.));
        let sending = self.sending;
        div().min_h_0().w_full().flex().flex_col()
            .child(div().id("contenido-de-la-continuacion").min_h_0().overflow_y_scroll().flex().flex_col().gap(u(16.)).px(u(if narrow { 16. } else { 20. })).py(u(16.)).children(source)
                .child(div().flex_none().text_size(u(12.)).line_height(relative(1.7)).text_color(look.muted).child("El asistente elegido recibirá el contexto de esta conversación."))
                .child(div().id("destinos").role(Role::RadioGroup).aria_label("Asistente de destino").flex_none().flex().flex_col().gap(u(8.)).child(label("Continuar con", look)).children(rows)
                    .on_key_down(cx.listener(|handoff, event: &KeyDownEvent, window, cx| { let by = match &*event.keystroke.key { "down" | "right" => 1, "up" | "left" => -1, _ => return }; cx.stop_propagation(); if !handoff.sending { handoff.turn(by, window, cx); } }))
                    .when(self.at.is_none(), |group| group.child(status("Añade otro perfil compatible en Ajustes para continuar el trabajo.".into(), look.muted, Role::Status))))
                .children(self.target().cloned().map(|target| self.models(&target, look, window, cx).flex_none()))
                .child(div().flex_none().flex().flex_col().gap(u(8.)).child(label("Siguiente paso", look).flex().items_center().gap(u(4.)).child(div().text_size(u(11.)).font_weight(FontWeight::NORMAL).text_color(look.dim).child("Opcional")))
                    .child(div().px(u(12.)).py(u(9.)).rounded(u(12.)).border_1().border_color(if here { look.accent_strong } else { look.border }).bg(look.surface).child(Textarea::new(&self.words).appearance(false).bordered(false).p_0().text_size(u(12.)).aria_label("Siguiente paso, opcional"))))
                .child(state).children(peek))
            .child(div().flex_none().flex().flex_wrap().items_center().justify_end().gap(u(8.)).px(u(20.)).py(u(12.)).border_t_1().border_color(look.border).bg(look.surface).rounded_b(u(21.))
                .child(div().map(|hint| if narrow { hint.w_full() } else { hint.flex_1() }).text_size(u(12.)).text_color(look.dim).child("La conversación original queda guardada."))
                .child(off(act(button("cancelar-continuacion", "Cancelar", Kind::Ghost, look)), sending).when(!sending, |button| button.on_click(|_, _, cx| over::close(cx))))
                .child(off(act(button("continuar-con", go, Kind::Primary, look)), !ready).flex_row_reverse().child(if sending { scratch("abriendo-continuacion", 14., look.app, window, cx).into_any_element() } else { icon("arrow-right", 14.).into_any_element() })
                    .when(ready, |button| button.on_click(cx.listener(|handoff, _, window, cx| handoff.send(window, cx))))))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn it_says_what_the_other_assistant_will_get() {
        let packed = |count, truncated, images| summary(&Packed { id: String::new(), content: String::new(), message_count: count, truncated, images_omitted: images });
        assert_eq!(packed(1, false, 0), "1 mensaje disponible · historial local.");
        assert_eq!(packed(12, true, 2), "12 mensajes disponibles · contexto acotado · 2 imágenes omitidas.");
        assert_eq!(packed(2, false, 1), "2 mensajes disponibles · historial local · 1 imagen omitida.");
    }
}
