//! Cómo se pinta cada elemento del hilo: mensajes, respuestas, razonamiento y herramientas. Medidas de `ChatView.css`.
use std::rc::Rc;

use gpui_kit::base::SelectableText;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;
use trex_engine::chat::content::{answers_of, questions_of, todo_items, TodoStatus};
use trex_engine::chat::describe::{relative_path, ToolIcon};
use trex_engine::chat::format::format_clock;
use trex_engine::chat::references::{base_name, file_kind_label, reference_parts, split_attached_files, ReferenceKind, TextPart};
use trex_engine::chat::repository::parse_edit_conflict;
use trex_engine::chat::state::{ChangeStats, ChatItem, DiffKind, DiffLine, TextItem, ToolItem, ToolStatus, UserItem};
use trex_engine::json::Fields as _;

use super::markdown::{file_badge, literal};
use super::media::Media;
use super::thread::{Thread, Used, Wish};
use super::viewer::{self, Seen};
use crate::far;
use crate::files;
use crate::look::{icon, Look, MONO};
use crate::ui::{button, chevron, copy_button, icon_button, off, press, scratch, tip, u, Kind};

/// Cuántas líneas de una salida se pintan: con más no se lee mejor y se mide peor.
const OUTPUT_LINES: usize = 600;

impl Thread {
    pub(super) fn user(&self, user: &UserItem, editable: bool, first: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(card) = self.relayed(user, look, cx) { return card; }
        let running = self.chat.read(cx).talk.working();
        let (body, files) = split_attached_files(&user.text);
        let there = user.images == user.previews.len();
        let editing = self.editing.as_deref() == Some(&user.id);
        let group = SharedString::from(format!("mensaje-{}", user.id));
        let hint = if !there { "Las imágenes originales no están disponibles" } else if !editable { "No se puede recuperar el punto original de este mensaje" } else { "Editar mensaje" };
        let pictures: Vec<_> = Media::of(cx).update(cx, |media, _| user.previews.iter().enumerate().map(|(at, url)| media.preview(&format!("{}:{at}", user.id), url)).collect());
        let (edit, again) = (user.id.clone(), user.id.clone());
        let (locked, unsendable) = (running || !there || !editable, running || !there);
        let foot = div().flex().items_center().gap(u(8.)).min_h(u(20.)).font_family(MONO).text_size(u(11.)).text_color(look.dim)
            .child(div().min_w_0().truncate().child(["tú".to_string()].into_iter().chain(user.at.map(format_clock)).chain((user.from_queue == Some(true)).then(|| "Recibido desde la cola".into())).collect::<Vec<_>>().join(" · ")))
            .child(div().flex_1())
            .child(div().flex().items_center().gap(u(4.)).px(u(4.)).my(u(-6.)).rounded(u(12.)).when(!editing, |row| row.opacity(0.48)).group_hover(group.clone(), |row| row.opacity(1.).bg(look.hover))
                .child(off(icon_button(SharedString::from(format!("editar-{}", user.id)), "pencil", hint, 28., look), locked).when(editing, |button| button.text_color(look.accent_strong)).when(!locked, |button| button.on_click(cx.listener(move |_, _, _, cx| cx.emit(Wish::Edit(edit.clone()))))))
                .child(off(icon_button(SharedString::from(format!("reenviar-{}", user.id)), "rotate", if there { "Reenviar mensaje" } else { hint }, 28., look), unsendable).when(!unsendable, |button| button.on_click(cx.listener(move |_, _, _, cx| cx.emit(Wish::Resend(again.clone()))))))
                .child(copy_button(SharedString::from(format!("copiar-{}", user.id)), self.text(&user.id, &body), "Copiar mensaje", 28., look, window, cx)));
        div().group(group).relative().when(!first, |card| card.mt(u(20.))).mb(u(12.)).pt(u(14.)).pr(u(16.)).pb(u(10.)).pl(u(40.)).rounded(u(18.)).border_1()
            .border_color(if editing { look.accent.opacity(0.55) } else { look.edge }).bg(look.fill).flex().flex_col().gap(u(4.))
            .child(div().absolute().top(u(14.)).left(u(16.)).font_family(MONO).font_weight(FontWeight::SEMIBOLD).text_size(u(self.size)).line_height(relative(1.65)).text_color(look.accent_strong).child("❯"))
            .when(!pictures.is_empty(), |card| card.child(self.gallery(&user.id, pictures, look)))
            .when(!files.is_empty(), |card| card.child(div().flex().flex_wrap().gap(u(6.)).children(files.iter().enumerate().map(|(at, path)| attached_file(&user.id, at, &far::beside(&self.cwd, path), look)))))
            .when(!body.trim().is_empty(), |card| card.child(self.written(user, &body, &files, look, cx)))
            .when(user.images > 0 && user.previews.is_empty(), |card| card.child(div().flex().items_center().gap(u(6.)).text_size(u(12.)).text_color(look.muted).child(icon("image", 14.)).child(if user.images == 1 { "1 imagen adjunta".to_string() } else { format!("{} imágenes adjuntas", user.images) })))
            .child(foot).into_any_element()
    }

    /// Lo que escribió la persona, tal cual y con las citas de sus adjuntos.
    fn written(&self, user: &UserItem, body: &str, files: &[String], look: Look, cx: &mut Context<Self>) -> AnyElement {
        if body.contains("<!-- trex-handoff:") {
            let key = SharedString::from(format!("contexto-{}", user.id));
            let row = self.rows.iter().position(|row| row.key.as_ref() == user.id).unwrap_or(0);
            let open = self.is_open(&key);
            return div().flex().flex_col().child(press(key.clone(), "Contexto para continuar el trabajo", look).aria_expanded(open).gap(u(8.)).font_weight(FontWeight::MEDIUM).child(chevron(open, 11., look.dim)).child("Contexto para continuar el trabajo").on_click(self.toggler(key, row, cx)))
                .when(open, |card| card.child(div().id("traspaso").max_h(u(280.)).overflow_y_scroll().mt(u(12.)).pt(u(12.)).border_t_1().border_color(look.border).font_family(MONO).text_size(u(11.)).line_height(relative(1.65)).text_color(look.muted).child(body.to_string()))).into_any_element();
        }
        let source: String = reference_parts(body, Some(user.images), Some(files.len())).into_iter().map(|part| match part {
            TextPart::Text(text) => literal(&text),
            TextPart::Reference { kind: ReferenceKind::Image, index, .. } => format!("**Imagen\u{a0}{}**", index + 1),
            TextPart::Reference { kind: ReferenceKind::File, index, .. } => format!("[{}](<{}>)", literal(base_name(&files[index])), files[index]),
        }).collect();
        self.prose.view(SharedString::from(format!("mio-{}", user.id)), source, self.size, look).text_color(look.text).line_height(relative(1.65)).into_any_element()
    }

    fn gallery(&self, id: &str, pictures: Vec<super::media::Picture>, look: Look) -> Div {
        let shown: Vec<_> = pictures.iter().enumerate().filter_map(|(at, picture)| Some(Seen { name: format!("Imagen {}", at + 1).into(), image: picture.ready()?, path: None })).collect();
        div().flex().flex_wrap().items_start().gap(u(6.)).children(pictures.into_iter().enumerate().filter_map(|(at, picture)| {
            let (image, shown) = (picture.ready()?, shown.clone());
            let label = format!("Ver imagen {}", at + 1);
            Some(tip(press(SharedString::from(format!("imagen-{id}-{at}")), label, look), format!("Imagen {}", at + 1)).relative().overflow_hidden().rounded(u(16.)).border_color(look.border).bg(look.inset).hover(move |thumb| thumb.border_color(look.strong))
                .child(img(image).h(u(120.)).max_w(u(240.)).object_fit(ObjectFit::Cover)).child(number(at + 1).absolute().bottom(u(4.)).left(u(4.)))
                .on_click(move |_, window, cx| viewer::show(shown.clone(), at, window, cx)))
        }))
    }

    pub(super) fn reply(&self, text: &TextItem, origin: Option<&str>, actions: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let group = SharedString::from(format!("respuesta-{}", text.id));
        let author = self.labels.get(&text.id).cloned();
        let written = self.text(&text.id, &text.text);
        div().group(group.clone()).py(u(2.)).flex().flex_col()
            .when_some(author, |reply, author| reply.child(div().mt(u(10.)).mb(u(8.)).flex().items_center().gap(u(8.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).child(icon(crate::home::emblem(author.provider), 13.).text_color(look.muted)).child(author.label)))
            .child(self.prose.live(!text.done).view(SharedString::from(format!("texto-{}", text.id)), self.formatted(&text.id, &text.text), self.size, look))
            .when(actions, |reply| {
                let again = origin.map(String::from);
                let running = self.chat.read(cx).talk.working();
                reply.child(div().flex().h(u(24.)).mt(u(2.)).mb(u(-6.)).ml(u(-4.)).opacity(0.).group_hover(group, |row| row.opacity(1.))
                    .child(copy_button(SharedString::from(format!("copiar-{}", text.id)), written, "Copiar respuesta", 24., look, window, cx))
                    .when_some(again.filter(|_| !running), |row, id| row.child(icon_button(SharedString::from(format!("otra-{}", text.id)), "rotate", "Regenerar respuesta", 24., look).text_color(look.dim).on_click(cx.listener(move |_, _, _, cx| cx.emit(Wish::Resend(id.clone())))))))
            }).into_any_element()
    }

    pub(super) fn thinking(&self, at: usize, text: &TextItem, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let open = self.is_open(&text.id);
        div().flex().flex_col().items_start()
            .child(press(SharedString::from(format!("razonamiento-{}", text.id)), "Razonamiento", look).aria_expanded(open).gap(u(6.)).py(u(4.)).pl(u(4.)).pr(u(8.)).rounded(u(10.)).text_size(u(12.)).text_color(look.dim)
                .hover(move |row| row.bg(look.hover).text_color(look.muted)).child(chevron(open, 13., look.dim)).child("Razonamiento").on_click(self.toggler(text.id.clone(), at, cx)))
            .when(open, |fold| fold.child(div().my(u(4.)).ml(u(10.)).pl(u(14.)).border_l_2().border_color(look.border).text_size(u(self.size * 0.93)).line_height(relative(1.6)).text_color(look.muted).child(plain(format!("pensado-{}", text.id), self.text(&text.id, text.text.trim())))))
            .into_any_element()
    }

    // --- Herramientas --------------------------------------------------------------------------------

    /// Una llamada a una herramienta: una rama del árbol que se abre para ver qué pidió y qué salió.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn tool(&self, at: usize, tool: &ToolItem, whole: bool, implement: bool, closes: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if whole && tool.name == "TodoWrite" { return todo_card(&tool.input, look); }
        if whole && tool.name == "ExitPlanMode" { return self.plan_card(tool, implement, look, cx); }
        if let Some(card) = self.errand(tool, look, cx) { return card; }
        if tool.name == "TrexPatch" && tool.status == ToolStatus::Error {
            let files = parse_edit_conflict(tool.output.as_deref());
            if !files.is_empty() { return self.conflict(at, &tool.id, &files, look, cx); }
        }
        let branch = self.branch(at, tool, tool.id.clone().into(), closes, look, window, cx);
        match self.native(tool, look, window, cx) { Some(image) => div().flex().flex_col().child(branch).child(image).into_any_element(), None => branch }
    }

    #[allow(clippy::too_many_arguments)]
    fn branch(&self, at: usize, tool: &ToolItem, key: SharedString, closes: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (used, open) = (self.used(tool), self.is_open(&key));
        let running = tool.status == ToolStatus::Running;
        let group = SharedString::from(format!("rama-{}", tool.id));
        let label = format!("{} {}{}", used.summary.verb, used.summary.target, match tool.status { ToolStatus::Running => ", en curso", ToolStatus::Error => ", con error", ToolStatus::Done => "" });
        let command = matches!(used.summary.icon, ToolIcon::Run | ToolIcon::Search);
        let row = press(SharedString::from(format!("herramienta-{}", tool.id)), label, look).aria_expanded(open).flex_1().min_w_0().gap(u(8.)).min_h(u(30.)).px(u(8.)).py(u(3.)).rounded(u(8.)).text_color(look.muted).hover(move |row| row.bg(look.hover))
            .child(div().flex_none().w(u(14.)).flex().justify_center().child(match tool.status {
                ToolStatus::Running => scratch(SharedString::from(format!("rueda-{}", tool.id)), 11., look.accent_strong, window, cx).into_any_element(),
                ToolStatus::Done => icon("check", 13.).text_color(look.ok_tint.solid).into_any_element(),
                ToolStatus::Error => icon("close", 12.).text_color(look.danger_tint.solid).into_any_element(),
            }))
            .child(div().flex_none().child(used.summary.verb.clone()))
            .when(!used.summary.target.is_empty(), |row| row.child(div().min_w_0().truncate().text_color(look.text).when(command, |target| target.font_family(MONO)).child(used.summary.target.clone())))
            .when_some(used.answer.clone(), |row, answer| { let empty = answer == "Sin respuesta"; row.child(div().flex_none().max_w(relative(0.45)).truncate().px(u(8.)).py(px(1.)).rounded_full().font_weight(FontWeight::MEDIUM).bg(if empty { look.hover } else { look.accent_soft }).text_color(if empty { look.dim } else { look.accent_strong }).child(answer)) })
            .when(used.verified, |row| row.child(div().flex_none().flex().items_center().gap(u(3.)).px(u(6.)).py(px(1.)).rounded_full().bg(look.ok_tint.back).text_color(look.ok).text_size(u(11.)).child(icon("check", 12.)).child("verificado")))
            .when(!running, |row| row.child(counts(used.stats, look)))
            .child(div().flex_1())
            .child(div().flex_none().when(!open, |mark| mark.opacity(0.)).group_hover(group.clone(), |mark| mark.opacity(1.)).child(chevron(open, 13., look.dim)))
            .on_click(self.toggler(key, at, cx));
        let description = tool.input.text("description");
        let row = if tool.name == "Bash" && !description.is_empty() { tip(row, description.to_string()) } else { row };
        // La rama: la línea que baja del todo si hay otra después y hasta la mitad si es la última.
        let line = || div().absolute().left(u(8.)).border_color(look.strong);
        div().group(group).relative().w_full().flex().flex_col().pl(u(30.)).font_family(MONO).text_size(u(12.))
            .child(line().top(u(-2.)).w(u(12.)).h(u(17.)).border_l_1().border_b_1())
            .when(!closes, |branch| branch.child(line().top(u(15.)).bottom(u(-2.)).border_l_1()))
            .child(div().flex().child(row))
            .when(open, |branch| branch.child(div().ml(u(34.)).mt(u(4.)).mb(u(8.)).flex().flex_col().gap(u(8.)).children(self.detail(tool, &used, look))))
            .when_some(tool.artifacts.as_ref().filter(|found| !found.is_empty()), |branch, artifacts| branch.child(div().flex().flex_wrap().gap(u(8.)).pl(u(32.)).pt(u(4.)).pb(u(8.)).children(artifacts.iter().map(|artifact| artifact_chip(artifact, look)))))
            .into_any_element()
    }

    /// Lo que se ve al abrir una herramienta.
    fn detail(&self, tool: &ToolItem, used: &Rc<Used>, look: Look) -> Vec<AnyElement> {
        let (input, failed) = (&tool.input, tool.status == ToolStatus::Error);
        let id = |part: &str| format!("{part}-{}", tool.id);
        let output = tool.output.as_deref().filter(|output| !output.trim().is_empty());
        let shown = |output: &str| block(id("salida"), clipped(output), if failed { look.danger } else { look.muted }, failed.then_some((look.danger_tint.back, look.danger_tint.edge)), look);
        let timing = tool.a11y_events.as_ref().and_then(|events| events.first()?.timing.clone()).map(|timing| block(id("tiempos"), timing.into(), look.dim, None, look));
        let mut parts: Vec<AnyElement> = timing.into_iter().collect();
        if tool.name == "TodoWrite" { parts.push(todo_card(input, look)); return parts; }
        if tool.name == "AskUserQuestion" { parts.push(self.answered(tool, look)); return parts; }
        if let Some(diff) = &used.diff {
            if failed { parts.extend(output.map(shown)); }
            parts.push(diff_view(id("cambios"), diff, look));
            return parts;
        }
        let plan = input.text("plan");
        if tool.name == "ExitPlanMode" && !plan.is_empty() {
            parts.push(div().px(u(16.)).py(u(12.)).rounded(u(16.)).border_1().border_color(look.border).bg(look.surface).child(self.prose.view(SharedString::from(id("plan")), plan.to_string(), self.size, look)).into_any_element());
            return parts;
        }
        let request = match tool.name.as_str() {
            "Bash" => Some(format!("$ {}", input.text("command"))),
            "Task" | "Agent" => Some(input.text("prompt").to_string()).filter(|text| !text.is_empty()),
            "Read" => { parts.push(block(id("ruta"), relative_path(input.text("file_path"), far::bare(&self.cwd)).into(), look.dim, None, look)); None }
            _ if !input.is_empty() => serde_json::to_string_pretty(input).ok(),
            _ => None,
        };
        parts.extend(request.map(|request| block(id("orden"), clipped(&request), look.text, None, look)));
        match output { Some(output) => parts.push(shown(output)), None if tool.status != ToolStatus::Running => parts.push(block(id("nada"), "Sin salida".into(), look.dim, None, look)), None => {} }
        parts
    }

    /// Las preguntas ya contestadas, cada una con lo que se eligió.
    fn answered(&self, tool: &ToolItem, look: Look) -> AnyElement {
        let (questions, answers) = (questions_of(&tool.input), answers_of(&tool.input));
        let response = tool.input.text("response");
        if questions.is_empty() { return block(format!("respuesta-{}", tool.id), tool.output.clone().unwrap_or_else(|| "Sin respuesta".into()).into(), look.muted, None, look); }
        let line = |header: String, question: String, answer: Option<String>| {
            let empty = answer.is_none();
            div().flex().flex_col().gap(u(4.)).child(div().flex().flex_wrap().items_baseline().gap(u(6.)).text_size(u(12.)).text_color(look.muted).when(!header.is_empty(), |row| row.child(tag(header, look))).child(div().min_w_0().child(question)))
                .child(div().text_size(u(self.size)).when(empty, |answer| answer.italic().text_color(look.dim)).when(!empty, |answer| answer.font_weight(FontWeight::MEDIUM).text_color(look.text)).child(answer.unwrap_or_else(|| "Sin respuesta".into())))
        };
        let find = |question: &str| answers.iter().find(|(asked, _)| asked == question).map(|(_, answer)| answer.clone());
        div().font_family(crate::look::SANS).flex().flex_col().gap(u(10.)).px(u(2.)).py(u(4.))
            .children(questions.into_iter().map(|question| { let answer = find(&question.question); line(question.header, question.question, answer) }))
            .when(!response.is_empty(), |list| list.child(line(String::new(), "Tu mensaje".into(), Some(response.into())))).into_any_element()
    }

    /// El plan de Codex, a la vista mientras sea el último.
    fn plan_card(&self, tool: &ToolItem, implement: bool, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let plan = tool.input.text("plan");
        if plan.trim().is_empty() { return div().into_any_element(); }
        card(look).child(card_head("map", "Plan", None, look)).child(div().id("plan").max_h(u(480.)).overflow_y_scroll().child(self.prose.view(SharedString::from(format!("plan-{}", tool.id)), plan.to_string(), self.size, look)))
            .when(implement, |card| card.child(div().flex().mt(u(12.)).pt(u(10.)).border_t_1().border_color(look.border).child(button("implementar", "Implementar el plan", Kind::Primary, look).on_click(cx.listener(|_, _, _, cx| cx.emit(Wish::Implement))))))
            .into_any_element()
    }

    /// Varios comandos seguidos que terminaron bien: una sola fila que se abre.
    pub(super) fn commands(&self, at: usize, items: &[ChatItem], look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(first) = items.first() else { return div().into_any_element() };
        let key = SharedString::from(format!("comandos-{}", first.id()));
        let (open, label) = (self.is_open(&key), format!("{} comandos completados", items.len()));
        let tools: Vec<&ToolItem> = items.iter().filter_map(ChatItem::as_tool).collect();
        let last = tools.len().saturating_sub(1);
        div().my(u(2.)).flex().flex_col().items_start()
            .child(press(key.clone(), label.clone(), look).aria_expanded(open).gap(u(8.)).px(u(3.)).py(u(7.)).rounded(u(8.)).text_size(u(13.)).text_color(look.muted).hover(move |row| row.text_color(look.text)).child(icon("terminal", 15.)).child(label).child(chevron(open, 10., look.muted)).on_click(self.toggler(key, at, cx)))
            .when(open, |fold| fold.child(div().w_full().ml(u(4.)).children(tools.into_iter().enumerate().map(|(index, tool)| self.branch(at, tool, tool.id.clone().into(), index == last, look, window, cx)))))
            .into_any_element()
    }
}

// --- Piezas --------------------------------------------------------------------------------------

/// Texto que se puede seleccionar, sin formato.
pub fn plain(id: impl Into<SharedString>, text: impl Into<SharedString>) -> SelectableText { SelectableText::new(ElementId::Name(id.into()), text) }

/// El principio y el final de un texto muy largo; lo de en medio se cuenta.
fn clipped(text: &str) -> SharedString {
    let lines = text.lines().count();
    if lines <= OUTPUT_LINES { return text.trim_end().to_string().into(); }
    let (head, tail) = (OUTPUT_LINES * 3 / 4, OUTPUT_LINES / 4);
    let part = |skip: usize, take: usize| text.lines().skip(skip).take(take).collect::<Vec<_>>().join("\n");
    format!("{}\n\n… {} líneas más …\n\n{}", part(0, head), lines - head - tail, part(lines - tail, tail)).into()
}

/// Un recuadro de letra fija que se desplaza si es alto. `tint`: su fondo y su borde.
pub fn block(id: String, text: SharedString, ink: Hsla, tint: Option<(Hsla, Hsla)>, look: Look) -> AnyElement {
    let (back, edge) = tint.unwrap_or((look.inset, look.border));
    div().id(SharedString::from(format!("caja-{id}"))).w_full().max_h(u(320.)).overflow_y_scroll().px(u(12.)).py(u(8.)).rounded(u(18.)).border_1().border_color(edge).bg(back)
        .font_family(MONO).text_size(u(12.)).line_height(relative(1.55)).text_color(ink).child(plain(id, text)).into_any_element()
}

/// Los cambios de un archivo, línea a línea.
pub fn diff_view(id: String, lines: &[DiffLine], look: Look) -> AnyElement {
    let text = |kind: DiffKind| match kind { DiffKind::Add => (look.added, look.added_back, "+"), DiffKind::Del => (look.removed, look.removed_back, "−"), DiffKind::Ctx => (look.muted, transparent_black(), ""), DiffKind::Gap => (look.dim, transparent_black(), "") };
    div().id(SharedString::from(id)).role(Role::Group).aria_label("Cambios").w_full().max_h(u(360.)).overflow_scroll().py(u(6.)).rounded(u(12.)).border_1().border_color(look.border).bg(look.inset).font_family(MONO).text_size(u(12.)).line_height(relative(1.6))
        .child(div().flex().flex_col().min_w_full().children(lines.iter().map(|line| {
            let (ink, back, sign) = text(line.kind);
            div().flex().flex_none().pr(u(12.)).bg(back).text_color(ink).border_l_2().border_color(if back.a > 0. { ink } else { transparent_black() }).whitespace_nowrap()
                .child(div().flex_none().w(u(24.)).text_center().child(sign)).child(div().flex_none().child(if line.text.is_empty() { " ".into() } else { SharedString::from(line.text.replace('\t', "  ")) }))
        }))).into_any_element()
}

pub fn counts(stats: ChangeStats, look: Look) -> Div {
    div().flex_none().flex().gap(u(6.)).font_family(MONO).text_size(u(11.))
        .when(stats.added > 0, |counts| counts.child(div().text_color(look.added).child(format!("+{}", stats.added)))).when(stats.removed > 0, |counts| counts.child(div().text_color(look.removed).child(format!("−{}", stats.removed))))
}

pub fn card(look: Look) -> Div { div().my(u(4.)).px(u(14.)).pt(u(10.)).pb(u(12.)).rounded(u(18.)).border_1().border_color(look.border).bg(look.surface) }

pub fn card_head(mark: &str, title: &'static str, count: Option<String>, look: Look) -> Div {
    div().flex().items_center().gap(u(8.)).mb(u(8.)).text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).text_color(look.muted).child(icon(mark, 16.)).child(title).child(div().flex_1()).children(count.map(|count| div().font_weight(FontWeight::MEDIUM).text_color(look.dim).child(count)))
}

/// La lista de tareas que lleva el asistente.
pub fn todo_card(input: &trex_engine::json::Json, look: Look) -> AnyElement {
    let todos = todo_items(input);
    if todos.is_empty() { return div().into_any_element(); }
    let done = todos.iter().filter(|todo| todo.status == TodoStatus::Completed).count();
    let total = todos.len();
    card(look).font_family(crate::look::SANS).child(card_head("list", "Tareas", Some(format!("{done} de {total}")), look)).child(div().flex().flex_col().gap(u(6.)).text_size(u(14.)).line_height(relative(1.45)).children(todos.into_iter().map(|todo| {
        let mark = div().flex_none().size(u(16.)).mt(u(2.)).flex().items_center().justify_center().rounded_full().border_2();
        let (mark, ink) = match todo.status {
            TodoStatus::Completed => (mark.border_color(look.ok_tint.solid).bg(look.ok_tint.solid).child(icon("check", 11.).text_color(look.app)), look.dim),
            TodoStatus::InProgress => (mark.border_color(look.accent).child(div().size(u(7.)).rounded_full().bg(look.accent)), look.text),
            TodoStatus::Pending => (mark.border_color(look.strong), look.muted),
        };
        let text = todo.active_form.filter(|_| todo.status == TodoStatus::InProgress).unwrap_or(todo.content);
        div().flex().items_start().gap(u(10.)).text_color(ink).child(mark).child(div().min_w_0().when(todo.status == TodoStatus::InProgress, |text| text.font_weight(FontWeight::SEMIBOLD)).when(todo.status == TodoStatus::Completed, |text| text.line_through()).child(text))
    }))).into_any_element()
}

pub fn tag(text: String, look: Look) -> Div { div().flex_none().px(u(6.)).py(px(1.)).rounded(u(8.)).bg(look.accent.opacity(0.26)).text_color(look.accent_strong).text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).child(text) }

/// El número de una imagen, que es como se la cita.
pub fn number(at: usize) -> Div {
    div().min_w(u(18.)).h(u(18.)).px(u(4.)).flex().items_center().justify_center().rounded(u(8.)).border_1().border_color(white().opacity(0.25)).bg(Hsla::from(rgb(0x101012)).opacity(0.85)).text_color(white()).text_size(u(11.)).line_height(relative(1.)).font_weight(FontWeight::SEMIBOLD).child(at.to_string())
}

/// Un archivo que adjuntó la persona.
fn attached_file(id: &str, at: usize, path: &str, look: Look) -> impl IntoElement {
    let open = path.to_string();
    tip(press(SharedString::from(format!("adjunto-{id}-{at}")), format!("Abrir archivo {}: {}", at + 1, base_name(path)), look), far::bare(path).to_string()).gap(u(10.)).max_w(u(260.)).h(u(56.)).pl(u(10.)).pr(u(14.)).rounded(u(16.)).border_color(look.border).bg(look.elevated).hover(move |card| card.border_color(look.strong))
        .child(div().relative().flex_none().child(file_badge(path, false, look)).child(number(at + 1).absolute().right(u(-6.)).bottom(u(-5.)).min_w(u(16.)).h(u(16.))))
        .child(div().min_w_0().flex().flex_col().gap(u(2.)).child(div().truncate().text_size(u(12.)).font_weight(FontWeight::MEDIUM).child(base_name(path).to_string())).child(div().truncate().text_size(u(11.)).text_color(look.dim).child(file_kind_label(path))))
        .on_click(move |_, _, cx| files::open(&open, cx))
}

/// Lo que devolvió una herramienta y se guardó en el equipo: una captura, un vídeo, una traza.
fn artifact_chip(artifact: &Value, look: Look) -> Div {
    let kind = artifact["mimeType"].as_str().unwrap_or_default();
    let label = if artifact["kind"] == "capture" || kind.starts_with("image/") { "Captura" } else if kind.starts_with("video/") { "Vídeo" } else if artifact["kind"] == "trace" { "Traza" } else { "Diagnóstico" };
    let detail = match (artifact["width"].as_u64(), artifact["height"].as_u64(), artifact["sizeBytes"].as_f64()) { (Some(width), Some(height), _) => format!("{width} × {height}"), (_, _, Some(bytes)) => format!("{} kB", (bytes / 1024.).round().max(1.)), _ => String::new() };
    div().flex().items_center().gap(u(8.)).px(u(12.)).py(u(8.)).rounded(u(12.)).border_1().border_color(look.border).font_family(crate::look::SANS).text_size(u(12.)).text_color(look.muted).child(icon("image", 15.)).child(label).child(div().text_size(u(11.)).text_color(look.dim).child(detail))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_very_long_output_keeps_its_beginning_and_its_end() {
        let text = (0..2000).map(|line| line.to_string()).collect::<Vec<_>>().join("\n");
        let shown = super::clipped(&text);
        assert!(shown.starts_with("0\n1\n") && shown.ends_with("\n1998\n1999") && shown.contains("… 1400 líneas más …"));
        assert_eq!(super::clipped("uno\ndos\n").as_ref(), "uno\ndos");
    }
}
