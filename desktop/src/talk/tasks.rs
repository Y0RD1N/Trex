//! Las tareas que el asistente se apuntó: cuántas lleva, en cuál está, cuánto tardó cada una y dónde se ve en el chat.
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::chat::format::{format_clock, format_clock_range, format_duration, get_time_format};
use trex_engine::chat::tasks::{ChatTask, TaskState};

use super::thread::Thread;
use crate::clock::now;
use crate::look::{icon, Look, MONO};
use crate::ui::{chevron, press, scratch, u};

/// Quiere ver en el hilo de dónde salió una tarea.
pub struct Reveal(pub Option<String>);

pub struct Tasks { thread: Entity<Thread>, chosen: Option<String>, ticking: bool }

impl EventEmitter<Reveal> for Tasks {}

/// Lo que ocupó una tarea, o lo que lleva.
fn elapsed(task: &ChatTask, now: u64) -> Option<u64> {
    let start = task.started_at?;
    match task.completed_at { Some(end) => Some(end.saturating_sub(start)), None => (task.status == TaskState::InProgress).then(|| now.saturating_sub(start)) }
}

/// De la primera a la última. Con todo hecho, el reloj se para en la última; con algo en marcha, sigue.
fn total(tasks: &[ChatTask], running: bool, now: u64) -> Option<u64> {
    let start = tasks.iter().filter_map(|task| task.started_at).min()?;
    let ends = tasks.iter().filter_map(|task| task.completed_at).max();
    let end = match ends { Some(end) if tasks.iter().all(|task| task.status == TaskState::Completed) => end, _ if running => now, _ => ends.max(tasks.iter().filter_map(|task| task.started_at).max())? };
    Some(end.saturating_sub(start))
}

fn running(tasks: &[ChatTask]) -> bool { tasks.iter().any(|task| task.status == TaskState::InProgress && task.started_at.is_some()) }

impl Tasks {
    pub fn new(thread: Entity<Thread>, cx: &mut Context<Self>) -> Self {
        cx.observe(&thread, |_, _, cx| cx.notify()).detach();
        Self { thread, chosen: None, ticking: false }
    }

    /// El reloj solo corre mientras hay algo en marcha.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.ticking { return; }
        self.ticking = true;
        cx.spawn(async move |tasks, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let more = tasks.update(cx, |tasks, cx| { tasks.ticking = running(&tasks.thread.read(cx).tasks); cx.notify(); tasks.ticking });
            if !more.unwrap_or(false) { return; }
        }).detach();
    }

    #[expect(clippy::too_many_arguments, reason = "todo sale de dibujar una vez")]
    fn task(&self, task: &ChatTask, author: &str, last: bool, now: u64, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        use TaskState::*;
        let (open, active) = (self.chosen.as_deref() == Some(&task.id), task.status == InProgress);
        // El estado se ve por la forma y por el color, nunca solo por el color.
        let (edge, back, color) = match task.status {
            Completed => (look.accent_strong.opacity(0.35), transparent_black(), look.accent_strong),
            InProgress => (transparent_black(), transparent_black(), look.accent_strong),
            Failed => (look.danger_tint.edge, look.danger_tint.back, look.danger),
            Uncertain => (look.warn_tint.edge, look.warn_tint.back, look.warn),
            Pending | Cancelled => (look.dim, transparent_black(), look.dim),
        };
        let inside = match task.status {
            InProgress => Some(scratch(SharedString::from(format!("en-curso-{}", task.id)), 11., color, window, cx).into_any_element()),
            Completed => Some(icon("check", 11.).into_any_element()),
            Failed | Uncertain => Some(icon("exclamation", 12.).into_any_element()),
            Pending | Cancelled => None,
        };
        let mark = div().flex_none().size(u(16.)).mt(u(2.)).flex().items_center().justify_center().rounded_full().border_1().border_color(edge).bg(back).text_color(color).children(inside);
        let id = task.id.clone();
        let row = press(SharedString::from(format!("tarea-{id}")), format!("{} · {}", task.title, task.status.label()), look).aria_expanded(open)
            .w_full().items_start().gap(u(10.)).min_h(u(46.)).px(u(8.)).py(u(10.)).rounded(u(10.)).hover(move |row| row.bg(look.hover)).child(mark)
            .child(div().flex_1().min_w_0().when(task.status == Pending, |text| text.text_color(look.muted)).when(active, |text| text.font_weight(FontWeight::SEMIBOLD)).child(task.title.clone()))
            .children(elapsed(task, now).map(|time| div().flex_none().text_size(u(12.)).text_color(look.muted).child(format_duration(time))))
            .child(div().flex_none().mt(u(4.)).child(chevron(open, 12., look.dim)))
            .on_click(cx.listener(move |tasks, _, _, cx| { tasks.chosen = if tasks.chosen.as_ref() == Some(&id) { None } else { Some(id.clone()) }; cx.notify(); }));
        div().relative().flex().flex_col()
            .when(!last, |item| item.child(div().absolute().top(u(36.)).bottom(u(-9.)).left(u(16.)).border_l_1().border_color(look.border)))
            .child(row).when(open, |item| item.child(self.detail(task, author, look, cx)))
    }

    fn detail(&self, task: &ChatTask, author: &str, look: Look, cx: &mut Context<Self>) -> Div {
        let other = !task.owner.is_empty() && task.owner != author;
        let state = (other || matches!(task.status, TaskState::Failed | TaskState::Uncertain)).then(|| if other { format!("{} · {}", task.status.label(), task.owner) } else { task.status.label().to_string() });
        let when = task.started_at.map(|start| format!("{}{}", if task.approximate == Some(true) { "≈ " } else { "" }, match task.completed_at { Some(end) => format_clock_range(start, end, get_time_format()), None => format!("Desde {}", format_clock(start)) }));
        let small = move |text: String| div().text_size(u(11.)).text_color(look.muted).child(text);
        let source = task.source_id.clone();
        div().pl(u(34.)).pr(u(8.)).pb(u(12.)).flex().flex_col()
            .children(state.map(small)).children(task.report.as_ref().filter(|report| !report.is_empty()).map(|report| div().my(u(4.)).line_height(relative(1.65)).child(report.clone())))
            .child(div().flex().flex_wrap().items_center().justify_between().gap(u(4.)).child(div().children(when.map(small)))
                .child(press(SharedString::from(format!("ver-{}", task.id)), format!("Ver en chat: {}", task.title), look).gap(u(4.)).min_h(u(28.)).rounded(u(6.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.accent_strong)
                    .hover(|link| link.underline()).child("Ver en chat").child(icon("external", 12.)).on_click(cx.listener(move |_, _, _, cx| cx.emit(Reveal(source.clone()))))))
    }
}

impl Render for Tasks {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, now) = (Look::of(cx), now());
        let (tasks, author) = { let thread = self.thread.read(cx); (thread.tasks.clone(), thread.author.clone()) };
        let panel = div().flex_initial().min_h_0().min_w_0().flex().flex_col().text_size(u(13.)).line_height(relative(1.45)).text_color(look.text);
        if tasks.is_empty() {
            return panel.child(div().flex().flex_col().items_start().gap(u(8.)).px(u(16.)).pt(u(16.)).pb(u(20.)).child(icon("list", 21.).text_color(look.dim)).child(div().font_weight(FontWeight::MEDIUM).line_height(relative(1.65)).child("Aún no hay tareas en este chat.")));
        }
        let running = running(&tasks);
        if running { self.tick(cx); }
        let done = tasks.iter().filter(|task| task.status == TaskState::Completed).count();
        let color = |state| match state { TaskState::Completed | TaskState::InProgress => look.accent_strong, TaskState::Failed => look.danger, TaskState::Uncertain => look.warn, TaskState::Pending | TaskState::Cancelled => look.border };
        let rows: Vec<_> = tasks.iter().enumerate().map(|(at, task)| self.task(task, &author, at + 1 == tasks.len(), now, look, window, cx)).collect();
        panel
            .child(div().flex_none().flex().flex_col().gap(u(8.)).px(u(16.)).pt(u(4.)).pb(u(14.))
                .child(div().flex().items_baseline().justify_between().gap(u(12.)).text_size(u(12.))
                    .child(div().id("tareas-hechas").role(Role::Status).aria_label(format!("{done} de {} completadas", tasks.len())).flex_none().font_weight(FontWeight::MEDIUM).child(format!("{done} / {}", tasks.len())))
                    .child(div().min_w_0().truncate().text_size(u(11.)).text_color(look.muted).child(author)))
                .child(div().flex().gap(u(3.)).h(u(3.)).children(tasks.iter().map(|task| div().flex_1().h_full().rounded_full().bg(color(task.status))))))
            .child(div().id("lista-de-tareas").role(Role::List).aria_label("Tareas").flex_initial().min_h_0().overflow_y_scroll().px(u(8.)).pb(u(8.)).flex().flex_col().children(rows))
            .children(total(&tasks, running, now).map(|time| div().flex_none().flex().items_center().gap(u(8.)).px(u(16.)).py(u(10.)).border_t_1().border_color(look.border).text_size(u(11.)).text_color(look.dim)
                .child(icon("history", 14.)).child(if done == tasks.len() { "Tiempo total" } else { "Tiempo transcurrido" }).child(div().ml_auto().font_family(MONO).text_size(u(12.)).text_color(look.muted).child(format_duration(time)))))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn task(status: TaskState, start: Option<u64>, end: Option<u64>) -> ChatTask {
        ChatTask { id: "t".into(), title: "Probar".into(), status, owner: "Claude".into(), member_id: None, source_id: None, report: None, started_at: start, completed_at: end, approximate: None }
    }

    #[test]
    fn the_clock_of_a_task_only_runs_while_it_is_in_progress() {
        use TaskState::*;
        assert_eq!([task(Completed, Some(10), Some(40)), task(InProgress, Some(10), None), task(Failed, Some(10), None), task(Pending, None, None)].map(|task| elapsed(&task, 100)), [Some(30), Some(90), None, None]);
    }

    #[test]
    fn the_total_stops_with_the_last_task() {
        use TaskState::*;
        let done = [task(Completed, Some(10), Some(40)), task(Completed, Some(40), Some(70))];
        assert_eq!(total(&done, false, 1000), Some(60));
        // Con otra por empezar, cuenta hasta lo último que pasó; con una en marcha, hasta ahora.
        assert_eq!(total(&[done[0].clone(), task(Pending, None, None)], false, 1000), Some(30));
        assert_eq!(total(&[done[0].clone(), task(InProgress, Some(50), None)], true, 1000), Some(990));
        assert_eq!(total(&[task(Pending, None, None)], false, 1000), None);
    }
}
