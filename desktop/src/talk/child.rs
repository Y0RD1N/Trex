//! Un subagente que lanzó el asistente por su cuenta: qué se le encargó, qué hace y qué ha dicho. Se ve en el sitio de su chat y solo se
//! lee. De `src/components/NativeSubagents.tsx`. Los de un equipo de Trex se ven con [`super::seat`].
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::format::format_clock;
use trex_engine::chat::subagents::{NativeChild, NativeEntry, NativeEntryKind, NativeHistoryPage, NativeStatus};

use super::markdown::Prose;
use crate::chat::Chat;
use crate::home::agent_name;
use crate::look::{icon, Look, MONO};
use crate::nav::{self, Inside};
use crate::ui::{chevron, press, scratch, u};

const WIDTH: f32 = 780.;
const SIDE: f32 = 28.;
/// Un encargo más largo que esto empieza plegado.
const LONG: (usize, usize) = (280, 4);
/// Lo que se ve de él plegado.
const LINES: usize = 3;

pub fn told(status: NativeStatus) -> &'static str {
    match status {
        NativeStatus::Starting => "Iniciando", NativeStatus::Running => "En curso", NativeStatus::Waiting => "Espera una respuesta", NativeStatus::Idle => "En reposo",
        NativeStatus::Completed => "Finalizado", NativeStatus::Failed => "Falló", NativeStatus::Interrupted => "Interrumpido", NativeStatus::Unknown => "Estado sin confirmar",
    }
}

pub fn works(status: NativeStatus) -> bool { matches!(status, NativeStatus::Starting | NativeStatus::Running) }

pub fn ink(status: NativeStatus, look: Look) -> Hsla {
    match status {
        NativeStatus::Starting | NativeStatus::Running => look.accent_strong, NativeStatus::Waiting => look.warn, NativeStatus::Completed => look.ok, NativeStatus::Failed => look.danger,
        NativeStatus::Idle | NativeStatus::Interrupted | NativeStatus::Unknown => look.dim,
    }
}

/// Cómo va, con forma y color: nunca solo con color.
pub fn glyph(id: impl Into<ElementId>, status: NativeStatus, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let color = ink(status, look);
    let ring = move |size: f32| div().size(u(size)).rounded_full().border_1().border_color(color);
    div().flex_none().w(u(14.)).h(u(18.)).flex().items_center().justify_center().child(match status {
        NativeStatus::Starting | NativeStatus::Running => scratch(id, 11., color, window, cx).into_any_element(),
        NativeStatus::Completed => icon("check", 12.).text_color(color).into_any_element(),
        NativeStatus::Failed => icon("close", 11.).text_color(color).into_any_element(),
        NativeStatus::Interrupted => icon("minus", 11.).text_color(color).into_any_element(),
        NativeStatus::Waiting => icon("question", 12.).text_color(color).into_any_element(),
        NativeStatus::Idle => ring(6.).into_any_element(),
        NativeStatus::Unknown => ring(8.).border_dashed().into_any_element(),
    })
}

/// Llamadas seguidas con el mismo texto: «Bash», «Bash» y «Bash» son «Bash ×3».
#[derive(Debug, PartialEq)]
struct Run<'a> { text: &'a str, count: usize, first: Option<u64>, last: Option<u64> }

fn runs<'a>(entries: impl IntoIterator<Item = &'a NativeEntry>) -> Vec<Run<'a>> {
    let mut runs: Vec<Run> = Vec::new();
    for entry in entries {
        match runs.last_mut().filter(|run| run.text == entry.text) {
            Some(run) => (run.count, run.last) = (run.count + 1, entry.at.or(run.last)),
            None => runs.push(Run { text: &entry.text, count: 1, first: entry.at, last: entry.at }),
        }
    }
    runs
}

/// Las primeras líneas con algo escrito. Si la primera ya es un párrafo largo, basta con ella.
fn beginning(text: &str) -> impl Iterator<Item = &str> {
    let mut left = LONG.0;
    text.lines().filter(|line| !line.trim().is_empty()).take(LINES).take_while(move |line| { let fits = left > 0; left = left.saturating_sub(line.chars().count()); fits })
}

fn first_line(text: &str) -> &str { text.lines().next().unwrap_or_default() }

/// Lo leído de su conversación y, encima, lo que se está viendo en directo.
fn together<'a>(read: &'a [NativeEntry], live: &'a [NativeEntry]) -> Vec<&'a NativeEntry> {
    let mut all: Vec<&NativeEntry> = Vec::with_capacity(read.len() + live.len());
    for entry in read.iter().chain(live) {
        match all.iter().position(|known| known.kind == entry.kind && known.id == entry.id) { Some(at) => all[at] = entry, None => all.push(entry) }
    }
    all
}

/// Al principio puede conocerse solo la llamada que lo pidió: cuando aparece el de verdad, tiene el mismo encargo y el mismo padre.
fn became<'a>(gone: &NativeChild, now: &'a [NativeChild]) -> Option<&'a NativeChild> {
    now.iter().find(|child| child.parent == gone.parent && child.title == gone.title && (child.prompt == gone.prompt || child.prompt.is_empty()))
}

/// Lo que se ha leído de la conversación de uno. `of` es de cuál: quién y con qué id se pide.
struct Page { of: (String, String), entries: Vec<NativeEntry>, next: Option<String>, failed: bool }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown { Activity, Transcript }

pub struct Child {
    chat: Entity<Chat>,
    id: String,
    title: SharedString,
    known: Option<NativeChild>,
    page: Option<Page>,
    /// Se está pidiendo algo de su conversación.
    reading: bool,
    shown: Shown,
    /// El encargo entero, aunque sea largo.
    whole: bool,
    prose: Prose,
    size: f32,
    focus: FocusHandle,
    back: FocusHandle,
    tabs: [FocusHandle; 2],
}

impl Focusable for Child { fn focus_handle(&self, _: &App) -> FocusHandle { self.back.clone() } }

impl Child {
    /// `title` es el nombre del chat del que cuelga.
    pub fn new(chat: Entity<Chat>, id: String, title: SharedString, cwd: &str, size: f32, cx: &mut Context<Self>) -> Self {
        cx.observe(&chat, |child, _, cx| { child.look(cx); cx.notify(); }).detach();
        let stop = |cx: &mut Context<Self>| cx.focus_handle().tab_stop(true);
        let mut child = Self { chat, id, title, known: None, page: None, reading: false, shown: Shown::Activity, whole: false, prose: Prose::new(cwd), size, focus: cx.focus_handle(), back: stop(cx), tabs: [stop(cx), stop(cx)] };
        child.look(cx);
        child
    }

    /// Mira cómo va y, la primera vez que se puede, pide lo que ya había hecho.
    fn look(&mut self, cx: &mut Context<Self>) {
        let now = {
            let all = &self.chat.read(cx).talk.subagents;
            all.iter().find(|child| child.id == self.id).or_else(|| became(self.known.as_ref()?, all)).cloned()
        };
        if let Some(now) = &now { if now.id != self.id { let (chat, id) = (self.chat.read(cx).id.clone(), now.id.clone()); self.id.clone_from(&id); cx.defer(move |cx| nav::look(Inside { chat, id, team: false }, cx)); } }
        self.known = now;
        let wanted = self.known.as_ref().and_then(|child| Some((child.id.clone(), child.transcript_id.clone()?)));
        if let Some(wanted) = wanted { if !self.reading && self.page.as_ref().is_none_or(|page| page.of != wanted) { self.read(wanted, None, cx); } }
    }

    /// Pide una página de su conversación: la última o, con `cursor`, la anterior a las que ya están.
    fn read(&mut self, of: (String, String), cursor: Option<String>, cx: &mut Context<Self>) {
        self.reading = true;
        let asked = self.chat.read(cx).ask(json!({ "do": "readSubagent", "id": of.0, "cursor": cursor }));
        cx.spawn(async move |child, cx| {
            let answer = asked.await.ok().and_then(Result::ok).and_then(|page| serde_json::from_value::<NativeHistoryPage>(page).ok());
            let _ = child.update(cx, |child, cx| {
                child.reading = false;
                match (answer, &mut child.page) {
                    (Some(more), Some(page)) if cursor.is_some() && page.of == of => {
                        page.entries.splice(0..0, more.entries);
                        // Si repite por dónde seguir, no hay nada más.
                        (page.next, page.failed) = (more.next_cursor.filter(|next| Some(next) != cursor.as_ref()), false);
                    }
                    (None, Some(page)) if cursor.is_some() && page.of == of => page.failed = true,
                    (answer, page) => { let failed = answer.is_none(); let found = answer.unwrap_or_default(); *page = Some(Page { of, entries: found.entries, next: found.next_cursor, failed }); }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn earlier(&mut self, cx: &mut Context<Self>) {
        let Some((of, next)) = self.page.as_ref().filter(|_| !self.reading).map(|page| (page.of.clone(), page.next.clone())) else { return };
        if next.is_none() { self.page = None; }
        self.read(of, next, cx);
    }

    /// El subagente del que cuelga, si cuelga de otro.
    fn parent(&self, cx: &App) -> Option<(String, SharedString)> {
        let parent = &self.known.as_ref()?.parent;
        self.chat.read(cx).talk.subagents.iter().find(|child| child.id == *parent).map(|child| (child.id.clone(), child.title.clone().into()))
    }

    fn leave(&self, cx: &mut Context<Self>) {
        match self.parent(cx) { Some((id, _)) => { let chat = self.chat.read(cx).id.clone(); nav::look(Inside { chat, id, team: false }, cx); } None => nav::leave(cx) }
    }

    fn head(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let above = self.parent(cx).map_or_else(|| self.title.clone(), |(_, title)| title);
        let back = press("volver-del-subagente", format!("Volver a {above}"), look).track_focus(&self.back).min_w_0().h(u(28.)).pl(u(6.)).pr(u(8.)).gap(u(6.)).rounded(u(10.)).border_color(look.border).bg(look.surface).text_color(look.muted)
            .hover(move |back| back.border_color(look.strong).text_color(look.text)).child(icon("chevron", 13.).with_transformation(Transformation::rotate(percentage(0.5))))
            .child(div().min_w_0().truncate().child(above)).child(div().flex_none().px(u(4.)).rounded(u(4.)).border_1().border_color(look.border).text_color(look.dim).line_height(u(14.)).child("Esc"))
            .on_click(cx.listener(|child, _, _, cx| child.leave(cx)));
        let way = div().flex().items_center().gap(u(8.)).min_w_0().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(back).child(div().flex_none().child("›")).child(div().flex_none().child(format!("subagente · {}", agent_name(self.chat.read(cx).provider))));
        let inner = div().w_full().max_w(u(WIDTH)).mx_auto().px(u(SIDE)).py(u(12.)).flex().items_start().gap(u(16.));
        div().flex_none().w_full().border_b_1().border_color(look.edge).child(match &self.known {
            None => inner.child(way),
            Some(child) => {
                let (back, edge, tone) = match child.status {
                    NativeStatus::Starting | NativeStatus::Running => (look.accent_soft, look.accent.opacity(0.34), look.accent_strong), NativeStatus::Completed => (look.ok_tint.back, look.ok_tint.edge, look.ok),
                    NativeStatus::Waiting => (look.warn_tint.back, look.warn_tint.edge, look.warn), NativeStatus::Failed => (look.danger_tint.back, look.danger_tint.edge, look.danger),
                    NativeStatus::Idle | NativeStatus::Interrupted => (look.inset, look.border, look.muted), NativeStatus::Unknown => (look.inset, look.strong, look.muted),
                };
                let seen = if child.historical { "Historial recuperado" } else if child.status == NativeStatus::Unknown { "Actividad parcial" } else { "Actividad observada" };
                inner.child(div().flex_1().min_w_0().flex().flex_col().gap(u(8.)).child(way).child(div().id("nombre-del-subagente").role(Role::Heading).aria_label(child.title.clone()).text_size(u(16.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.35)).line_clamp(2).child(child.title.clone())))
                    .child(div().flex_none().flex().flex_col().items_end().gap(u(4.)).font_family(MONO).text_size(u(11.))
                        .child(div().id("estado-del-subagente").role(Role::Status).aria_label(told(child.status)).h(u(26.)).px(u(8.)).flex().items_center().gap(u(6.)).rounded(u(10.)).border_1().border_color(edge).bg(back).text_color(tone).font_weight(FontWeight::MEDIUM)
                            .when(child.status == NativeStatus::Unknown, Styled::border_dashed).child(glyph("como-va", child.status, look, window, cx)).child(told(child.status)))
                        .child(div().text_color(look.dim).child(seen)))
            }
        })
    }

    /// El encargo, como la caja de un mensaje del chat.
    fn errand(&self, text: &str, look: Look, cx: &mut Context<Self>) -> Div {
        let long = text.chars().count() > LONG.0 || text.lines().count() > LONG.1;
        let folded = long && !self.whole;
        boxed(self.size, look).mt(u(16.)).child(if folded { div().children(beginning(text).map(|line| div().line_height(relative(1.65)).line_clamp(LINES).child(line.to_string()))) } else { div().line_height(relative(1.65)).child(text.to_string()) })
            .child(div().mt(u(4.)).min_h(u(24.)).flex().items_center().justify_between().font_family(MONO).text_size(u(11.)).text_color(look.dim).child("encargo").when(long, |foot| foot.child(
                press("plegar-encargo", if folded { "Ver encargo completo" } else { "Plegar" }, look).aria_expanded(!folded).h(u(24.)).px(u(8.)).gap(u(5.)).rounded(u(8.)).text_color(look.muted).hover(move |fold| fold.bg(look.hover).text_color(look.text))
                    .child(if folded { "Ver encargo completo" } else { "Plegar" }).child(chevron(!folded, 11., look.dim)).on_click(cx.listener(|child, _, _, cx| { child.whole = !child.whole; cx.notify(); })))))
    }

    fn tabs(&self, counts: [usize; 2], live: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let tab = |at: usize, shown: Shown, name: &'static str, cx: &mut Context<Self>| {
            let on = self.shown == shown;
            press(name, format!("{name}, {}", counts[at]), look).role(Role::Tab).aria_selected(on).track_focus(&self.tabs[at]).relative().h(u(34.)).gap(u(6.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).text_color(if on { look.text } else { look.dim })
                .hover(move |tab| tab.text_color(if on { look.text } else { look.muted })).child(name).child(div().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(counts[at].to_string()))
                .when(on, |tab| tab.child(div().absolute().left_0().right_0().bottom(px(-1.)).h(px(2.)).rounded_full().bg(look.accent_strong)))
                .on_click(cx.listener(move |child, _, _, cx| { child.shown = shown; cx.notify(); }))
        };
        div().id("contenido-del-subagente").role(Role::TabList).aria_label("Contenido del subagente").mt(u(16.)).flex().items_center().gap(u(16.)).border_b_1().border_color(look.edge)
            .on_key_down(cx.listener(|child, event: &KeyDownEvent, window, cx| if ["left", "right"].contains(&event.keystroke.key.as_str()) {
                let at = usize::from(child.shown == Shown::Activity);
                child.shown = if at == 0 { Shown::Activity } else { Shown::Transcript };
                window.focus(&child.tabs[at], cx);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(tab(0, Shown::Activity, "Actividad", cx)).child(tab(1, Shown::Transcript, "Transcripción", cx))
            .when(live, |tabs| tabs.child(div().flex_1()).child(div().flex().items_center().gap(u(6.)).font_family(MONO).text_size(u(11.)).text_color(look.dim).child(scratch("en-vivo", 11., look.accent_strong, window, cx)).child("en vivo")))
    }

    fn activity(&self, entries: &[&NativeEntry], live: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let runs = runs(entries.iter().copied().filter(|entry| entry.kind == NativeEntryKind::Activity));
        if runs.is_empty() { return none("Todavía no hay actividad registrada.", look).into_any_element(); }
        let last = runs.len() - 1;
        div().id("actividad").role(Role::List).aria_label("Actividad").mt(u(12.)).font_family(MONO).text_size(u(12.)).line_height(relative(1.5)).children(runs.into_iter().enumerate().map(|(at, run)| {
            let now = live && at == last;
            let time = run.first.map(|first| { let (first, last) = (format_clock(first), run.last.map(format_clock)); last.filter(|last| *last != first).map_or(first.clone(), |last| format!("{first}–{last}")) });
            div().flex().items_start().gap(u(8.)).min_h(u(28.)).px(u(8.)).py(u(4.)).rounded(u(8.)).text_color(look.muted).hover(move |row| row.bg(look.hover))
                .child(div().flex_none().text_color(look.strong).child(if at == last { "└─" } else { "├─" }))
                .child(div().flex_none().w(u(12.)).h(u(18.)).flex().items_center().justify_center().text_color(look.dim).child(if now { scratch("en-ello", 10., look.accent_strong, window, cx).into_any_element() } else { "·".into_any_element() }))
                .child(div().min_w_0().text_color(look.text).map(|text| if run.text.contains('\n') { text } else { text.truncate() }).child(run.text.to_string()))
                .when(run.count > 1, |row| row.child(div().flex_none().px(u(6.)).rounded_full().bg(look.inset).text_size(u(11.)).child(format!("×{}", run.count))))
                .children(time.map(|time| div().flex_none().ml_auto().pl(u(12.)).text_size(u(11.)).text_color(look.dim).child(time)))
        })).into_any_element()
    }

    /// Lo que dijo y lo que se le dijo. Las herramientas entre dos mensajes caben en una línea.
    fn transcript(&self, entries: &[&NativeEntry], look: Look) -> AnyElement {
        if entries.iter().all(|entry| entry.kind == NativeEntryKind::Activity) { return none("Todavía no hay transcripción disponible.", look).into_any_element(); }
        let at = |entry: &NativeEntry| entry.at.map(|at| div().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(format_clock(at)));
        let blocks = entries.chunk_by(|a, b| a.kind == NativeEntryKind::Activity && b.kind == NativeEntryKind::Activity).map(|block| match block[0].kind {
            NativeEntryKind::Activity => {
                let all = runs(block.iter().copied()).iter().map(|run| if run.count > 1 { format!("{} ×{}", first_line(run.text), run.count) } else { first_line(run.text).into() }).collect::<Vec<_>>().join(" · ");
                div().mt(u(-8.)).mb(u(12.)).flex().gap(u(8.)).font_family(MONO).text_size(u(12.)).text_color(look.dim).child(div().flex_none().text_color(look.strong).child("└─")).child(div().min_w_0().truncate().child(all))
            }
            NativeEntryKind::Message => boxed(self.size, look).my(u(16.)).child(div().line_height(relative(1.65)).child(block[0].text.clone())).children(at(block[0])),
            NativeEntryKind::Assistant => div().mb(u(16.)).flex().flex_col().gap(u(4.)).children(at(block[0])).child(self.prose.view(SharedString::from(format!("dicho-{}", block[0].id)), block[0].text.clone(), self.size, look)),
        });
        div().id("transcripcion").role(Role::List).aria_label("Transcripción").mt(u(16.)).children(blocks).into_any_element()
    }
}

fn none(text: &'static str, look: Look) -> Div { div().my(u(20.)).text_size(u(13.)).text_color(look.dim).child(text) }

/// La caja de lo que se le pide, con la misma señal que los mensajes del chat.
fn boxed(size: f32, look: Look) -> Div {
    div().relative().pt(u(12.)).pr(u(16.)).pb(u(10.)).pl(u(40.)).rounded(u(18.)).border_1().border_color(look.edge).bg(look.fill).text_size(u(size))
        .child(div().absolute().top(u(12.)).left(u(16.)).font_family(MONO).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.65)).text_color(look.accent_strong).child("❯"))
}

fn notice(id: &'static str, look: Look) -> Stateful<Div> {
    div().id(id).mt(u(16.)).px(u(12.)).py(u(10.)).flex().items_start().gap(u(10.)).rounded(u(12.)).border_1().border_color(look.info_tint.edge).bg(look.info_tint.back).text_size(u(13.)).text_color(look.muted).child(icon("info", 14.).mt(u(3.)).text_color(look.info))
}

impl Render for Child {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let head = self.head(look, window, cx);
        let column = div().w_full().max_w(u(WIDTH)).mx_auto().px(u(SIDE)).pb(u(48.));
        let column = match self.known.clone() {
            None => column.child(none("El subagente ya no está disponible en esta conversación.", look)),
            Some(child) => {
                let page = self.page.as_ref().filter(|page| page.of.0 == child.id);
                let (failed, more) = (page.is_some_and(|page| page.failed), page.is_some_and(|page| page.next.is_some() && !page.failed));
                let all = together(page.map_or(&[], |page| &page.entries), &child.entries);
                let doing = all.iter().filter(|entry| entry.kind == NativeEntryKind::Activity).count();
                let (live, reading) = (works(child.status), self.reading);
                column
                    .when(child.status == NativeStatus::Unknown, |column| column.child(notice("sin-confirmar", look).role(Role::Note).child(div().min_w_0().child("Estado sin confirmar. El proveedor dejó de informar sobre este subagente. Puede haber terminado o haberse interrumpido."))))
                    .when(failed, |column| column.child(notice("historial-a-medias", look).role(Role::Alert).child(div().min_w_0().flex().flex_wrap().items_center().gap(u(6.)).child("El proveedor no devolvió todo el historial.")
                        .child(press("reintentar-historial", "Reintentar", look).underline().text_color(look.info).child("Reintentar").on_click(cx.listener(|child, _, _, cx| child.earlier(cx)))))))
                    .when(!child.prompt.is_empty(), |column| column.child(self.errand(&child.prompt, look, cx)))
                    .child(self.tabs([doing, all.len() - doing], live, look, window, cx))
                    .when(more, |column| column.child(div().mt(u(10.)).flex().child(press("historial-anterior", "Cargar historial anterior", look).h(u(26.)).px(u(10.)).rounded(u(8.)).font_family(MONO).text_size(u(11.)).text_color(look.muted).when(reading, |more| more.opacity(0.55))
                        .hover(move |more| more.bg(look.hover).text_color(look.text)).child("Cargar historial anterior").on_click(cx.listener(|child, _, _, cx| child.earlier(cx))))))
                    .when(reading, |column| column.child(none("Cargando historial…", look)))
                    .child(match self.shown { Shown::Activity => self.activity(&all, live, look, window, cx), Shown::Transcript => self.transcript(&all, look) })
                    .when(live, |column| column.child(div().mt(u(12.)).px(u(10.)).py(u(6.)).flex().items_center().gap(u(10.)).font_family(MONO).text_size(u(12.)).text_color(look.muted).child(scratch("trabajando", 12., look.accent_strong, window, cx)).child("Trabajando…")))
            }
        };
        div().id("subagente").role(Role::Region).aria_label("Detalle de subagente nativo").track_focus(&self.focus).size_full().flex().flex_col()
            .on_key_down(cx.listener(|child, event: &KeyDownEvent, _, cx| if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified() { child.leave(cx); cx.stop_propagation(); }))
            .child(head).child(div().id("hojas-del-subagente").flex_1().min_h_0().overflow_y_scroll().child(column))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn entry(id: &str, kind: NativeEntryKind, text: &str, at: Option<u64>) -> NativeEntry { NativeEntry { id: id.into(), kind, text: text.into(), at } }

    #[test]
    fn the_same_tool_over_and_over_takes_one_row() {
        use NativeEntryKind::Activity;
        let all = [entry("1", Activity, "Bash", Some(10)), entry("2", Activity, "Bash", None), entry("3", Activity, "Bash", Some(30)), entry("4", Activity, "Read", None), entry("5", Activity, "Bash", Some(50))];
        let told: Vec<_> = runs(&all).iter().map(|run| (run.text.to_string(), run.count, run.first, run.last)).collect();
        assert_eq!(told, [("Bash".into(), 3, Some(10), Some(30)), ("Read".into(), 1, None, None), ("Bash".into(), 1, Some(50), Some(50))]);
    }

    #[test]
    fn what_is_seen_live_replaces_what_was_read_without_moving() {
        use NativeEntryKind::{Assistant, Message};
        let read = [entry("a", Message, "Hola", None), entry("b", Assistant, "Bue", None)];
        let live = [entry("b", Assistant, "Buenas", None), entry("c", Assistant, "Listo", None), entry("a", Assistant, "Otra cosa", None)];
        assert_eq!(together(&read, &live).iter().map(|entry| entry.text.as_str()).collect::<Vec<_>>(), ["Hola", "Buenas", "Listo", "Otra cosa"]);
    }

    #[test]
    fn a_folded_errand_shows_how_it_starts() {
        assert_eq!(beginning("Abre el catálogo.\n\nFíjate en:\n- uno\n- otro").collect::<Vec<_>>(), ["Abre el catálogo.", "Fíjate en:", "- uno"]);
        let long = "palabra ".repeat(40);
        assert_eq!(beginning(&format!("{long}\nLo demás")).collect::<Vec<_>>(), [long.as_str()], "un párrafo largo ya llena el hueco");
    }

    #[test]
    fn a_call_is_recognized_when_its_subagent_appears() {
        let child = |id: &str, title: &str, prompt: &str| NativeChild { id: id.into(), parent: "chat".into(), title: title.into(), prompt: prompt.into(), status: NativeStatus::Running, historical: false, entries: Vec::new(), transcript_id: None, run: None, turn: None };
        let now = [child("x1", "Otro", "Mira"), child("x2", "Riego", "Mira si riega")];
        assert_eq!(became(&child("call", "Riego", "Mira si riega"), &now).map(|child| child.id.as_str()), Some("x2"));
        assert!(became(&child("call", "Nada", ""), &now).is_none());
    }
}
