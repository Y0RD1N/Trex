//! El cierre de una respuesta: qué archivos cambió, cuánto tardó y lo que gastó. Medidas de `MessageActions.css`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::format::{format_clock, format_date_time, format_duration, format_number, format_tokens, get_time_format};
use trex_engine::chat::state::{ChatItem, TurnItem};
use trex_engine::chat::token_usage::{cache_hit_rate, cache_hit_rate_label, cache_read_tokens, cost_kind, cost_label, new_tokens, ApiUsage};
use trex_engine::chat::work::{ChangeKind, ChangeNode};

use super::items::diff_view;
use super::thread::{Thread, Work};
use crate::look::{icon, Look, MONO};
use crate::ui::{press, tip, u};

/// Las líneas de un archivo que se enseñan en el resumen.
const DIFF_LINES: usize = 1200;

impl Thread {
    pub(super) fn turn(&self, at: usize, from: usize, index: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let (turn, work) = {
            let items = &self.chat.read(cx).talk.state.items;
            let Some(ChatItem::Turn(turn)) = items.get(index) else { return div().into_any_element() };
            (turn.clone(), self.work(&turn.id, &items[from.min(index)..index], turn.diff.as_deref()))
        };
        // Lo que cambió la consola, que el asistente no cuenta.
        let observed = self.observed(at, &turn.id, &work, look, cx);
        let done = (turn.duration_ms > 0).then(|| format!("Listo en {}", format_duration(turn.duration_ms)));
        let files = work.summary.files.len();
        if files == 0 {
            let line = div().flex().flex_wrap().items_center().gap(u(6.)).mt(u(2.)).mb(u(4.)).text_size(u(11.)).text_color(look.dim)
                .child(icon("check", 12.).text_color(look.ok.opacity(0.7))).child(done.unwrap_or_else(|| "Trabajo completado".into()))
                .when(observed.is_none(), |line| line.child(div().opacity(0.5).child("·")).child("Sin ediciones de archivos registradas")).child(div().flex_1()).children(meta(&turn, look));
            return div().child(line).children(observed).into_any_element();
        }
        let (fold, all) = (SharedString::from(format!("plegado-{}", turn.id)), SharedString::from(format!("diferencias-{}", turn.id)));
        // Nace desplegado: lo que se guarda es que alguien lo plegó.
        let (open, diffs) = (!self.is_open(&fold), self.is_open(&all));
        let title = if files == 1 { "1 archivo modificado".to_string() } else { format!("{files} archivos modificados") };
        let split = if diffs { "Cerrar diferencias" } else { "Ver diferencias" };
        let back = look.elevated.opacity(0.62);
        let card = div().id(SharedString::from(format!("cambios-{}", turn.id))).role(Role::Group).aria_label("Resumen de cambios de esta tarea").mt(u(8.)).mb(u(10.)).overflow_hidden().rounded(u(18.)).border_1().border_color(look.border.opacity(0.7)).bg(back).flex().flex_col()
            .child(div().flex().items_center().gap(u(6.)).pt(u(12.)).px(u(14.)).pb(u(8.))
                .child(press(SharedString::from(format!("resumen-{}", turn.id)), title.clone(), look).aria_expanded(open).flex_1().min_w_0().gap(u(8.)).rounded(u(8.))
                    .child(div().flex_none().size(u(23.)).flex().items_center().justify_center().rounded(u(12.)).bg(look.ok.opacity(0.09)).child(icon("check", 13.).text_color(look.ok)))
                    .child(div().text_size(u(12.)).font_weight(FontWeight::SEMIBOLD).child(title)).child(totals(work.summary.added, work.summary.removed, look).ml(u(4.))).child(div().flex_1())
                    .child(icon("chevron", 13.).text_color(look.dim).when(open, |mark| mark.with_transformation(Transformation::rotate(percentage(0.25))))).on_click(self.toggler(fold.clone(), at, cx)))
                .child(tip(press(all.clone(), split, look), split).justify_center().size(u(28.)).rounded(u(12.)).text_color(if diffs { look.accent_strong } else { look.dim }).when(diffs, |button| button.bg(look.accent.opacity(0.09)))
                    .hover(move |button| button.bg(look.hover).text_color(look.text)).child(icon("split", 15.)).on_click(cx.listener(move |thread, _, _, cx| {
                        // Verlas todas también despliega la tarjeta.
                        if thread.is_open(&fold) && !thread.is_open(&all) { thread.toggle(fold.clone(), at, cx); }
                        thread.toggle(all.clone(), at, cx);
                    }))))
            .when(open, |card| card.child(div().px(u(8.)).pb(u(8.)).flex().flex_col().children(work.tree.iter().map(|node| self.change(at, &turn.id, &work, node, 0, diffs, look, cx)))))
            .child(div().flex().items_center().justify_between().gap(u(8.)).px(u(14.)).py(u(8.)).border_t_1().border_color(look.border).text_size(u(11.)).text_color(look.dim).child("Cambios de esta tarea").children(done).children(meta(&turn, look)));
        div().child(card).children(observed).into_any_element()
    }

    /// Los archivos que Git vio cambiar durante la respuesta y no están en su resumen.
    fn observed(&self, at: usize, turn: &str, work: &Work, look: Look, cx: &mut Context<Self>) -> Option<Div> {
        let paths: Vec<String> = self.chat.read(cx).observed.get(turn)?.iter().filter(|path| !work.summary.files.iter().any(|file| file.path == **path)).cloned().collect();
        if paths.is_empty() { return None; }
        let key = SharedString::from(format!("git-{turn}"));
        let open = self.is_open(&key);
        let title = format!("{} {} en Git", format_number(paths.len() as f64), if paths.len() == 1 { "cambio observado" } else { "cambios observados" });
        let path = |path: String| {
            let name = path.rfind('/').map_or(0, |at| at + 1);
            div().flex().items_start().gap(u(8.)).py(u(4.)).child(div().mt(u(3.)).child(icon("file", 12.).text_color(look.dim)))
                .child(div().min_w_0().font_family(MONO).text_color(look.text).child(StyledText::new(path).with_highlights([(0..name, HighlightStyle { color: Some(look.dim), ..Default::default() })])))
        };
        Some(div().min_w_0().mt(u(8.)).mb(u(10.)).overflow_hidden().rounded(u(12.)).border_1().border_color(look.border).bg(look.elevated.opacity(0.62)).text_size(u(12.))
            .child(press(key.clone(), title.clone(), look).aria_expanded(open).w_full().gap(u(8.)).min_h(u(34.)).px(u(12.)).py(u(6.)).text_color(if open { look.text } else { look.muted }).when(open, |head| head.bg(look.hover))
                .hover(move |head| head.bg(look.hover).text_color(look.text)).child(crate::ui::chevron(open, 12., look.dim)).child(title).on_click(self.toggler(key, at, cx)))
            .when(open, |body| body.child(div().border_t_1().border_color(look.border).px(u(12.)).pb(u(6.))
                .child(div().mt(u(8.)).mb(u(4.)).pl(u(8.)).py(u(2.)).border_l_2().border_color(look.strong).text_color(look.muted).child("La carpeta puede recibir cambios de varios chats durante el turno."))
                .children(paths.into_iter().enumerate().map(|(at, each)| path(each).when(at > 0, |row| row.border_t_1().border_color(look.border)))))))
    }

    /// Una carpeta o un archivo del árbol de cambios, con lo de dentro si está desplegado.
    #[allow(clippy::too_many_arguments)]
    fn change(&self, at: usize, turn: &str, work: &Work, node: &ChangeNode, depth: usize, diffs: bool, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let key = SharedString::from(format!("cambio-{turn}-{}", node.path));
        // Con todas las diferencias a la vista, lo que se guarda es lo contrario: que esta se plegó.
        let open = self.is_open(&key) != diffs;
        let file = node.file.and_then(|file| work.summary.files.get(file));
        let label = file.map_or("Carpeta", |file| file.kind.label());
        let ink = match file.map(|file| file.kind) { Some(ChangeKind::Added) => look.added, Some(ChangeKind::Deleted) => look.removed, Some(ChangeKind::Renamed) => look.accent_strong, _ => look.dim };
        let place = match file.and_then(|file| file.previous.as_ref()) { Some(previous) => format!("{previous} → {}", node.path), None => node.path.clone() };
        let row = tip(press(key.clone(), format!("{label}: {}", node.path), look), place.clone()).aria_expanded(open).w_full().gap(u(8.)).min_h(u(33.)).py(u(5.)).pr(u(9.)).pl(u(7. + depth as f32 * 17.)).rounded(u(12.)).text_size(u(12.)).text_color(look.muted)
            .hover(move |row| row.bg(look.hover).text_color(look.text))
            .child(div().flex_none().w(u(12.)).child(crate::ui::chevron(open, 12., look.dim))).child(icon(if file.is_some() { "file" } else { "folder" }, 15.).text_color(ink)).child(div().min_w_0().truncate().font_family(MONO).text_size(u(11.)).child(node.name.clone()))
            .when_some(file.filter(|file| file.kind != ChangeKind::Modified), |row, file| row.child(div().flex_none().text_size(u(11.)).text_color(ink).child(file.kind.label())))
            .when(file.is_none(), |row| row.child(div().flex_none().text_size(u(11.)).text_color(look.dim).child(node.files.to_string()))).child(div().flex_1()).child(totals(node.added, node.removed, look))
            .on_click(self.toggler(key, at, cx));
        let rows = div().flex().flex_col().child(row);
        if !open { return rows.into_any_element(); }
        match file {
            Some(file) => rows.child(div().mt(u(3.)).mr(u(6.)).mb(u(8.)).ml(u(12. + depth as f32 * 17.)).map(|body| {
                if file.diff.is_empty() { return body.child(note(if file.previous.is_some() { place.clone() } else { "El asistente no proporcionó un diff de este archivo.".into() }, look)); }
                body.child(diff_view(format!("dif-{turn}-{}", file.path), &file.diff[..file.diff.len().min(DIFF_LINES)], look)).when(file.diff.len() > DIFF_LINES, |body| body.child(note(format!("Vista previa limitada a {DIFF_LINES} líneas."), look)))
            })),
            None => rows.children(node.children.iter().map(|child| self.change(at, turn, work, child, depth + 1, diffs, look, cx))),
        }.into_any_element()
    }
}

fn note(text: String, look: Look) -> Div { div().px(u(10.)).py(u(8.)).text_size(u(11.)).text_color(look.dim).child(text) }

fn totals(added: usize, removed: usize, look: Look) -> Div {
    div().flex_none().flex().gap(u(8.)).font_family(MONO).font_weight(FontWeight::MEDIUM).text_size(u(11.)).child(div().text_color(look.added).child(format!("+{}", format_tokens(added as u64)))).child(div().text_color(look.removed).child(format!("−{}", format_tokens(removed as u64))))
}

/// Cuándo empezó y terminó una respuesta y lo que gastó, con el desglose como ayuda.
fn meta(turn: &TurnItem, look: Look) -> Option<Div> {
    let usage = turn.usage.as_ref();
    let total = new_tokens(usage).filter(|total| *total > 0);
    if turn.started_at.is_none() && turn.ended_at.is_none() && total.is_none() { return None; }
    let times = match (turn.started_at, turn.ended_at) { (Some(start), Some(end)) => Some(format!("Inicio {}\nFin {}", format_date_time(start, get_time_format()), format_date_time(end, get_time_format()))), _ => None };
    let hours = [turn.started_at, turn.ended_at].into_iter().flatten().map(format_clock).collect::<Vec<_>>().join(" → ");
    Some(div().flex_none().flex().items_center().gap(u(8.)).text_color(look.dim)
        .when(!hours.is_empty(), |meta| meta.child(hint(format!("horas-{}", turn.id), times, div().child(hours))))
        .when_some(total, |meta, total| {
            let cached = cache_read_tokens(usage);
            let text = format!("{} tokens{}", format_tokens(total), if cached > 0 { format!(" · +{} caché", format_tokens(cached)) } else { String::new() });
            meta.child(hint(format!("tokens-{}", turn.id), usage.map(breakdown), div().px(u(6.)).py(px(1.)).rounded_full().border_1().border_color(look.border).whitespace_nowrap().child(text)))
        }))
}

fn hint(id: String, text: Option<String>, body: Div) -> Stateful<Div> {
    body.id(SharedString::from(id)).when_some(text, |body, text| body.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)))
}

/// Lo que informó el proveedor, línea a línea.
pub fn breakdown(usage: &ApiUsage) -> String {
    let counts = [("Entrada", usage.input_tokens), ("Salida", usage.output_tokens), ("Razonamiento", usage.reasoning_tokens), ("Lectura de caché", usage.cached_read_tokens), ("Escritura de caché", usage.cached_write_tokens), ("Total procesado", usage.total_tokens)];
    counts.into_iter().filter_map(|(label, value)| Some(format!("{label}: {}", format_number(value? as f64))))
        .chain(cache_hit_rate_label(cache_hit_rate(Some(usage))).map(|rate| format!("Aciertos de caché: {rate}"))).chain(cost_label(usage.cost_usd).map(|cost| format!("{}: {cost}", cost_kind(Some(usage)))))
        .collect::<Vec<_>>().join("\n")
}
