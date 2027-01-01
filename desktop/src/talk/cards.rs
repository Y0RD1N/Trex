//! Las tarjetas del hilo que no son mensajes: permisos, avisos, subagentes y cómo está la sesión.
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::content::input_diff;
use trex_engine::chat::describe::describe_tool;
use trex_engine::chat::format::{format_clock, format_duration};
use trex_engine::chat::models::effort_label;
use trex_engine::chat::notices::{file_groups, headline, peer_sections, FileNotice, NoticeRow, PeerFiles};
use trex_engine::chat::remote::{remember_label, requested_permissions};
use trex_engine::chat::state::{ChatItem, Decision, PermissionItem, ProcessState, Tone, ToolStatus};
use trex_engine::chat::tasks::ChatAttribution;
use trex_engine::coordination::PeerNoticeView;
use trex_engine::json::Fields as _;
use trex_engine::session::Setup;

use super::items::{block, diff_view, plain};
use super::thread::{tone_color, Thread, Wish};
use crate::clock::now;
use crate::far;
use crate::home::{agent_name, emblem, product};
use crate::look::{icon, Icon, Look, MONO};
use crate::ui::{button, chevron, off, press, scratch, u, Kind};

/// Una orden más larga, o de varias líneas, se enseña en su propia caja.
const SHORT_COMMAND: usize = 68;

impl Thread {
    /// Lo que el asistente quiere hacer y espera tu permiso.
    pub(super) fn permission(&self, item: &PermissionItem, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let (input, agent) = (&item.input, agent_name(self.chat.read(cx).provider));
        let id = |part: &str| format!("{part}-{}", item.id);
        let plan = (item.tool_name == "ExitPlanMode").then(|| input.text("plan")).filter(|plan| !plan.is_empty());
        let diff = item.patch.clone().or_else(|| input_diff(&item.tool_name, input));
        let target = describe_tool(&item.tool_name, input, far::bare(&self.cwd), false).target;
        let (bash, extra) = (item.tool_name == "Bash", item.tool_name == "Permissions");
        let title = if plan.is_some() { format!("{agent} terminó el plan") } else if extra { format!("{agent} necesita más permisos") } else if bash { format!("{agent} quiere ejecutar un comando") }
            else if diff.is_some() { format!("{agent} quiere {} {target}", if item.tool_name == "Write" { "crear" } else { "editar" }) }
            else if item.tool_name == "WebFetch" { format!("{agent} quiere abrir {target}") } else { format!("{agent} quiere usar {}", if target.is_empty() { &item.tool_name } else { &target }) };
        let command = if bash { input.text("command") } else { "" };
        let remember = remember_label(&item.suggestions).filter(|_| plan.is_none());
        let compact = !command.is_empty() && command.chars().count() <= SHORT_COMMAND && !command.contains(['\n', '\r']) && remember.is_none();
        let reply = |part: &str, label: String, kind: Kind, allowed: bool, always: bool| {
            let item = item.id.clone();
            button(SharedString::from(id(part)), label, kind, look).on_click(cx.listener(move |thread, _, _, cx| thread.answer(&item, allowed, always, cx)))
        };
        let buttons = div().flex().flex_none().flex_wrap().justify_end().gap(u(8.))
            .child(reply("denegar", if plan.is_some() { "Seguir planificando" } else { "Denegar" }.into(), Kind::Ghost, false, false))
            .children(remember.map(|label| reply("siempre", label, Kind::Plain, true, true)))
            .child(reply("permitir", if plan.is_some() { "Aprobar plan" } else { "Permitir" }.into(), Kind::Primary, true, false));
        let body = if let Some(plan) = plan {
            Some(div().id(SharedString::from(id("plan"))).max_h(u(420.)).overflow_y_scroll().px(u(16.)).py(u(12.)).rounded(u(16.)).border_1().border_color(look.border).bg(look.surface)
                .child(self.prose.view(SharedString::from(id("texto-plan")), plan.to_string(), self.size, look)).into_any_element())
        } else if extra {
            Some(div().flex().flex_col().gap(u(4.)).px(u(14.)).py(u(10.)).rounded(u(16.)).border_1().border_color(look.border).font_family(MONO).text_size(u(12.))
                .children(requested_permissions(input).into_iter().map(|line| div().flex().gap(u(8.)).child(div().text_color(look.dim).child("•")).child(div().min_w_0().child(line)))).into_any_element())
        } else if bash { Some(block(id("orden"), format!("$ {command}").into(), look.text, None, look)) }
            else if let Some(diff) = &diff { Some(diff_view(id("cambios"), diff, look)) }
            else if input.is_empty() { None }
            else { serde_json::to_string_pretty(input).ok().map(|text| block(id("datos"), text.into(), look.text, None, look)) };
        let sub = (!item.description.is_empty() && plan.is_none() && item.description != command).then(|| item.description.clone());
        let head = div().flex().gap(u(8.)).child(div().flex_none().w(u(18.)).h(u(21.)).flex().items_center().justify_center().child(icon(if plan.is_some() { "map" } else { "shield-alert" }, 16.).text_color(look.warn)))
            .child(div().min_w_0().flex().flex_col().child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.55)).child(title.clone())).children(sub.map(|sub| div().text_size(u(12.)).text_color(look.muted).child(sub))));
        let card = div().id(SharedString::from(id("permiso"))).role(Role::Group).aria_label(title).my(u(4.)).px(u(14.)).py(u(12.)).flex().flex_col().gap(u(8.)).rounded(u(16.)).border_1().border_color(look.border).bg(look.surface).child(head);
        if compact { card.child(div().flex().items_center().gap(u(8.)).child(div().flex_1().min_w_0().flex().child(div().px(u(12.)).py(u(4.)).rounded(u(12.)).border_1().border_color(look.border).bg(look.inset).font_family(MONO).text_size(u(12.)).child(plain(id("orden"), format!("$ {command}"))))).child(buttons)) }
        else { card.children(body).child(buttons) }.into_any_element()
    }

    // --- Avisos --------------------------------------------------------------------------------------

    pub(super) fn notice(&self, at: usize, item: &ChatItem, notice: &NoticeRow, look: Look, cx: &mut Context<Self>) -> AnyElement {
        if let NoticeRow::Peer { notes, at: when } = notice { return self.peers(at, item.id(), notes, *when, look, cx); }
        let ChatItem::Notice(told) = item else { return div().into_any_element() };
        let text = told.text.trim();
        let (title, body, count, more) = match notice {
            NoticeRow::Connections { names, originals } => (if let [name] = names.as_slice() { format!("{name} no disponible") } else { format!("{} conexiones no disponibles", names.len()) },
                [names.join(" · ")].iter().chain(originals).cloned().collect::<Vec<_>>().join("\n\n"), 1, "Ver conexiones"),
            NoticeRow::Standard { count } => { let title = headline(text); let rest = text.strip_prefix(&format!("{title}. ")).unwrap_or(text).to_string(); (title, rest, *count, "Detalles") }
            NoticeRow::Peer { .. } => return div().into_any_element(),
        };
        let folds = matches!(notice, NoticeRow::Connections { .. }) || title != text;
        let key = SharedString::from(format!("aviso-{}", told.id));
        let (open, tint) = (self.is_open(&key), tone_color(told.tone, look));
        let mark = match told.tone { Tone::Error => "error", Tone::Warn => "alert", Tone::Info => "info" };
        let line = press(key.clone(), title.clone(), look).when(!folds, |line| line.role(Role::Status).cursor_default()).w_full().min_h(u(36.)).gap(u(8.)).px(u(8.)).py(u(6.)).rounded(u(12.))
            .child(icon(mark, 16.).text_color(tint))
            .child(div().min_w_0().when(told.tone == Tone::Error, |title| title.text_color(look.danger).font_weight(FontWeight::MEDIUM)).when(told.tone == Tone::Warn, |title| title.text_color(look.text)).child(title))
            .when(count > 1, |line| line.child(div().flex_none().text_size(u(11.)).child(format!("×{count}"))));
        let line = if folds {
            line.aria_expanded(open).hover(move |line| line.bg(look.surface)).child(div().flex_1()).child(div().flex_none().text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(look.accent_strong).child(if open { "Ocultar" } else { more }))
                .child(downward(open, 13., look.dim)).on_click(self.toggler(key, at, cx))
        } else { line };
        div().flex().flex_col().text_size(u(13.)).line_height(relative(1.5)).text_color(look.muted).child(line)
            .when(open && folds, |notice| notice.child(div().pt(u(4.)).pr(u(8.)).pb(u(8.)).pl(u(32.)).text_size(u(12.)).child(plain(format!("detalle-{}", told.id), body)))).into_any_element()
    }

    /// Lo que cuentan otras sesiones del proyecto: sus mensajes y los archivos en los que se pisan.
    fn peers(&self, at: usize, id: &str, notes: &[String], when: Option<u64>, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let found = peer_sections(notes);
        let several = found.peers.len() > 1;
        let letters = found.messages.iter().enumerate().map(|(index, (from, age, text))| {
            div().px(u(14.)).flex().flex_col().child(div().flex().items_center().gap(u(10.)).child(icon("sessions", 17.).text_color(look.info)).child(signature(from, look)).child(div().flex_1())
                .child(div().flex_none().text_size(u(11.)).text_color(look.dim).child(when.map(format_clock).unwrap_or_else(|| age.clone())))).child(self.letter(at, format!("carta-{id}-{index}"), text, look, cx))
        }).collect::<Vec<_>>();
        let batches = found.peers.iter().enumerate().map(|(index, peer)| self.batch(at, format!("lote-{id}-{index}"), peer, several, look, cx)).collect::<Vec<_>>();
        let others = found.other.iter().enumerate().map(|(index, text)| div().px(u(14.)).child(self.letter(at, format!("otro-{id}-{index}"), text, look, cx))).collect::<Vec<_>>();
        div().id(SharedString::from(format!("sesiones-{id}"))).role(Role::Group).aria_label("Otras sesiones del proyecto").my(u(8.)).flex().flex_col().gap(u(16.)).text_size(u(12.)).children(letters).children(batches).children(others).into_any_element()
    }

    /// Un mensaje de otra sesión, plegado a dos líneas si es largo.
    fn letter(&self, at: usize, key: String, text: &str, look: Look, cx: &mut Context<Self>) -> Div {
        let key = SharedString::from(key);
        let (open, long) = (self.is_open(&key), text.lines().count() > 2 || text.chars().count() > 210);
        let shown = div().mt(u(4.)).text_color(look.muted).line_height(relative(1.6));
        let shown = if open || !long { shown.child(plain(format!("{key}-texto"), text.to_string())) } else { shown.line_clamp(2).child(text.to_string()) };
        div().pl(u(27.)).flex().flex_col().items_start().child(shown).when(long, |letter| {
            let label = if open { "Contraer mensaje" } else { "Leer mensaje completo" };
            letter.child(press(key.clone(), label, look).aria_expanded(open).min_h(u(25.)).gap(u(8.)).text_color(look.accent_strong).hover(|link| link.underline()).child(label).child(downward(open, 12., look.accent_strong)).on_click(self.toggler(key, at, cx)))
        })
    }

    fn batch(&self, at: usize, key: String, peer: &PeerFiles, several: bool, look: Look, cx: &mut Context<Self>) -> Div {
        let key = SharedString::from(key);
        let (open, count, reserved) = (self.is_open(&key), peer.files.len(), peer.reserved);
        let title = match (reserved, count) {
            (1, 1) => "1 archivo reservado recibió cambios".to_string(),
            (reserved, count) if reserved == count => format!("{count} archivos reservados recibieron cambios"),
            (0, 1) => "1 archivo editado por dos sesiones".into(),
            (0, count) => format!("{count} archivos editados por dos sesiones"),
            (_, count) => format!("{count} archivos con cambios entre sesiones"),
        };
        div().flex().flex_col().rounded(u(16.)).bg(look.surface)
            .child(press(key.clone(), title.clone(), look).aria_expanded(open).w_full().min_h(u(42.)).gap(u(10.)).px(u(14.)).py(u(10.)).rounded(u(16.)).hover(move |line| line.bg(look.hover))
                .child(icon(if reserved > 0 { "shield-alert" } else { "copy" }, 17.).text_color(look.warn))
                .child(div().min_w_0().flex().flex_wrap().items_baseline().gap(u(8.)).child(div().text_size(u(13.)).font_weight(FontWeight::MEDIUM).child(title))
                    .when(reserved > 0 && reserved < count, |title| title.child(div().text_size(u(11.)).text_color(look.warn).child(format!("{reserved} con reserva"))))
                    .when(several, |title| title.child(div().text_size(u(11.)).text_color(look.muted).truncate().child(peer.label.clone()))))
                .child(div().flex_1()).child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(look.accent_strong).child(if open { "Ocultar" } else if count > 1 { "Ver archivos" } else { "Ver archivo" })).child(downward(open, 14., look.accent_strong))
                .on_click(self.toggler(key.clone(), at, cx)))
            .when(open, |batch| batch.child(div().pt(u(4.)).pr(u(16.)).pb(u(8.)).pl(u(41.)).flex().flex_col().child(signature(&peer.label, look))
                .child(div().mt(u(4.)).mb(u(8.)).text_color(look.muted).child(if reserved > 0 { "Coordina las ediciones antes de continuar. Abre un archivo para consultar la reserva." } else { "Revisa los cambios antes de editar. Abre un archivo para leer el aviso original." }))
                .child(div().pt(u(4.)).border_t_1().border_color(look.border).flex().flex_col().children(file_groups(peer).into_iter().map(|(folder, files)| {
                    if folder.is_empty() { return div().children(files.into_iter().map(|file| self.shared_file(at, &key, file, "", look, cx))); }
                    let inner = SharedString::from(format!("{key}-{folder}"));
                    let open = self.is_open(&inner);
                    div().child(press(inner.clone(), folder.clone(), look).aria_expanded(open).w_full().gap(u(8.)).px(u(4.)).py(u(6.)).rounded(u(8.)).hover(move |line| line.bg(look.hover)).child(icon("folder", 14.).text_color(look.dim))
                        .child(div().min_w_0().truncate().font_family(MONO).text_size(u(11.)).child(folder.clone())).child(div().flex_1()).child(div().flex_none().text_size(u(11.)).text_color(look.dim).child(format!("{} archivos", files.len()))).child(chevron(open, 11., look.dim)).on_click(self.toggler(inner, at, cx)))
                        .when(open, |group| group.child(div().ml(u(12.)).children(files.into_iter().map(|file| self.shared_file(at, &key, file, &folder, look, cx)))))
                })))))
    }

    fn shared_file(&self, at: usize, batch: &str, file: &FileNotice, folder: &str, look: Look, cx: &mut Context<Self>) -> Div {
        let key = SharedString::from(format!("{batch}-archivo-{}", file.path));
        let open = self.is_open(&key);
        let claimed = file.notes.iter().any(|(_, note)| matches!(note, PeerNoticeView::Conflict { claimed: true, .. }));
        let detail = if claimed { "Reserva".to_string() } else if file.notes.len() > 1 { format!("{} avisos", file.notes.len()) } else { match file.notes.first() { Some((_, PeerNoticeView::Conflict { age, .. })) => age.clone(), _ => String::new() } };
        let path = &file.path[folder.len()..];
        let (place, name) = path.split_at(path.rfind(['/', '\\']).map_or(0, |cut| cut + 1));
        div().child(press(key.clone(), file.path.clone(), look).aria_expanded(open).w_full().gap(u(8.)).px(u(4.)).py(u(6.)).rounded(u(8.)).hover(move |line| line.bg(look.hover)).child(icon(if claimed { "shield-alert" } else { "file" }, 14.).text_color(look.dim))
            .child(div().min_w_0().flex().font_family(MONO).text_size(u(11.)).child(div().min_w_0().truncate().text_color(look.dim).child(place.to_string())).child(div().flex_none().child(name.to_string())))
            .child(div().flex_1()).child(div().flex_none().text_size(u(11.)).text_color(look.dim).child(detail)).child(chevron(open, 11., look.dim)).on_click(self.toggler(key.clone(), at, cx)))
            .when(open, |row| row.child(div().mt(u(4.)).mb(u(8.)).pl(u(24.)).text_size(u(11.)).line_height(relative(1.55)).text_color(look.muted)
                .child(plain(format!("{key}-aviso"), file.notes.iter().map(|(raw, _)| raw.as_str()).collect::<Vec<_>>().join("\n\n")))))
    }

    // --- Subagentes y estado de la sesión --------------------------------------------------------------

    /// Lo que hace un subagente: una tarjeta que abre su conversación, para no llenar el hilo con sus pasos.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn worker(&self, _: usize, items: &[ChatItem], author: &ChatAttribution, live: bool, attention: bool, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(first) = items.first() else { return div().into_any_element() };
        let failed = !live && (matches!(items.last(), Some(ChatItem::Notice(notice)) if notice.tone == Tone::Error) || items.iter().rev().find_map(ChatItem::as_tool).is_some_and(|tool| tool.status == ToolStatus::Error));
        let done = !live && items.iter().any(|item| matches!(item, ChatItem::Turn(_)));
        let task = items.iter().rev().find_map(|item| if let ChatItem::User(user) = item { Some(delegated(&user.text)) } else { None });
        let model = [author.profile.clone(), Some(author.model.clone().unwrap_or_else(|| "Modelo del perfil".into())), author.effort.as_deref().map(|effort| effort_label(effort).to_string())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let status = if attention { "Necesita tu respuesta" } else if live { "Trabajando" } else if failed { "Revisar resultado" } else if done { "Finalizó" } else { "Actividad" };
        let ink = if attention { look.warn } else if live { look.accent_strong } else { look.muted };
        let member = author.member_id.clone();
        press(SharedString::from(format!("miembro-{}", first.id())), format!("Abrir la conversación de {}, {}", author.label, status.to_lowercase()), look).items_start().w_full().my(u(4.)).p(u(14.)).gap(u(10.)).rounded(u(16.))
            .border_color(if attention { look.warn_tint.solid } else if live { look.strong } else { look.border }).hover(move |card| card.bg(look.hover))
            .child(icon(emblem(author.provider), 23.).mt(u(2.)).text_color(look.muted))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(u(5.))
                .child(div().flex().flex_wrap().items_baseline().gap(u(8.)).child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(author.label.clone())).children(author.role.clone().map(|role| div().text_size(u(11.)).text_color(look.dim).child(role))))
                .child(div().truncate().text_size(u(11.)).text_color(look.dim).child(model))
                .children(task.filter(|task| !task.is_empty()).map(|task| div().line_clamp(2).text_size(u(12.)).line_height(relative(1.6)).text_color(look.muted).child(task))))
            .child(div().flex_none().flex().items_center().gap(u(5.)).pt(u(3.)).text_size(u(11.)).text_color(ink)
                .when(live && !attention, |mark| mark.child(scratch(SharedString::from(format!("miembro-rueda-{}", first.id())), 11., ink, window, cx))).when(done && !failed && !attention, |mark| mark.child(icon("check", 12.))).child(status))
            .when_some(member, |card, member| card.child(div().flex_none().flex().items_center().gap(u(2.)).pt(u(3.)).text_size(u(11.)).text_color(look.dim).child("Abrir").child(icon("chevron", 13.))).on_click(cx.listener(move |_, _, _, cx| cx.emit(Wish::Member(member.clone())))))
            .into_any_element()
    }

    /// Mientras el asistente trabaja: qué hace, cuánto lleva y cómo pararlo.
    pub(super) fn working(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (started, thinking, waiting) = {
            let state = &self.chat.read(cx).talk.state;
            (state.turn_started_at, matches!(state.items.last(), None | Some(ChatItem::User(_) | ChatItem::Thinking(_))), state.items.iter().any(|item| item.as_permission().is_some_and(|item| item.state == Decision::Pending)))
        };
        // Espera por ti: lo dice la tarjeta del permiso.
        if waiting { return div().into_any_element(); }
        // El tiempo pasa aunque no llegue nada.
        window.use_keyed_state("reloj-del-turno", cx, |_, cx: &mut Context<()>| {
            cx.spawn(async move |clock, cx| loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if clock.update(cx, |_, cx| cx.notify()).is_err() { return; }
            }).detach();
        });
        let label = if thinking { "Pensando…" } else { "Trabajando…" };
        div().id("trabajando").role(Role::Status).aria_label(label).flex().items_center().gap(u(10.)).px(u(2.)).py(u(6.)).text_size(u(13.)).child(scratch("rueda-del-turno", 11., look.accent_strong, window, cx)).child(div().text_color(look.text).child(label))
            .when_some(started, |line, since| line.child(div().text_color(look.dim).child(format_duration(now().saturating_sub(since)))).child(div().text_size(u(11.)).text_color(look.dim).child(format!("desde las {}", format_clock(since)))))
            .child(div().flex_1()).child(div().text_size(u(11.)).text_color(look.dim).child("Esc para detener")).into_any_element()
    }

    /// La sesión terminó, no arrancó o le falta algo para poder usarse.
    pub(super) fn ended(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let chat = self.chat.read(cx);
        let (state, setup, product) = (&chat.talk.state, chat.talk.extras.setup.clone(), product(chat.provider));
        let (failed, dead) = (state.process == ProcessState::Failed, chat.talk.dead());
        let code = state.exit_code.filter(|code| *code != 0);
        let wrong = failed || code.is_some();
        let tail = state.stderr[state.stderr.len().saturating_sub(6)..].join("\n");
        let busy = setup.as_ref().is_some_and(|setup| setup.busy);
        let card = div().mt(u(8.)).px(u(16.)).py(u(14.)).flex().flex_col().items_start().gap(u(10.)).rounded(u(18.)).border_1().border_color(if wrong { look.danger_tint.edge } else { look.border }).bg(look.surface).text_size(u(13.)).text_color(look.muted);
        let card = if !dead { card } else {
            card.child(div().flex().child(div().font_weight(FontWeight::SEMIBOLD).text_color(if wrong { look.danger } else { look.text }).child(if failed { format!("{product} no pudo arrancar") } else { format!("La sesión de {product} se cerró") })).children(code.map(|code| format!("\u{a0}· código {code}"))))
                .when(!tail.trim().is_empty(), |card| card.child(block("errores".into(), tail.into(), look.muted, None, look)))
        };
        let card = match setup { Some(setup) => self.setup(card, setup, look, cx), None => card };
        card.when(dead, |card| card.child(off(button("reanudar", if failed { "Reintentar" } else { "Reanudar conversación" }, Kind::Plain, look), busy).when(!busy, |button| button.on_click(cx.listener(|thread, _, _, cx| thread.act(json!({ "do": "start" }), cx)))))).into_any_element()
    }

    fn setup(&self, card: Div, setup: Setup, look: Look, cx: &mut Context<Self>) -> Div {
        let busy = setup.busy;
        card.child(div().child(setup.description)).children(setup.actions.into_iter().enumerate().map(|(at, action)| {
            let label = if busy { "Conectando…".to_string() } else { action.clone() };
            off(button(("preparar", at), label, Kind::Plain, look), busy).when(!busy, |button| button.on_click(cx.listener(move |thread, _, _, cx| thread.act(json!({ "do": "setup", "action": action }), cx))))
        }))
    }
}

/// La flecha de lo que se despliega hacia abajo.
fn downward(open: bool, size: f32, color: Hsla) -> Icon { icon("chevron", size).text_color(color).with_transformation(Transformation::rotate(percentage(if open { 0.75 } else { 0.25 }))) }

/// «Agente · título de la sesión», con el agente por delante.
fn signature(label: &str, look: Look) -> Div {
    let (agent, title) = label.split_once(" · ").map_or((label, None), |(agent, title)| (agent, Some(title)));
    div().min_w_0().flex().items_center().gap(u(8.)).text_size(u(12.)).child(div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(agent.to_string()))
        .when_some(title, |line, title| line.child(div().flex_none().text_color(look.dim).child("/")).child(div().min_w_0().truncate().text_color(look.muted).child(title.to_string())))
}

/// El encargo que recibió un subagente, sin la línea que dice quién se lo hizo.
fn delegated(text: &str) -> String {
    if text.contains("<!-- trex-handoff:") { return "Contexto para continuar el trabajo".into(); }
    let task = text.strip_prefix("Delegación de ").and_then(|rest| rest.split_once('\n')).map_or(text, |(_, task)| task.trim_start_matches('\n'));
    task.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_delegation_is_shown_without_the_line_that_says_who_made_it() {
        assert_eq!(super::delegated("Delegación de Claude\n\nRevisa las pruebas"), "Revisa las pruebas");
        assert_eq!(super::delegated("Revisa las pruebas"), "Revisa las pruebas");
    }
}
