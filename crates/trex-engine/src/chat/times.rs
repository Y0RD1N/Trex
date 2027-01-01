//! Cuándo pasó cada cosa en un chat. De `src/chatTimes.ts`.
//!
//! Los asistentes no siempre lo dicen, así que se anota al aplicar cada cambio y queda igual con todos.
use super::state::{ChatItem, ChatState, ToolItem, UserItem};
use super::token_usage::subtract_api_usage;

/// Pone a los mensajes y herramientas añadidos desde `before` la hora en que aparecieron, si no la traen.
pub fn stamp_items(items: &mut [ChatItem], before: usize, at: u64) {
    for item in items.iter_mut().skip(before) { stamp(item, at); }
}

fn stamp(item: &mut ChatItem, now: u64) {
    if let ChatItem::User(UserItem { at, .. }) | ChatItem::Tool(ToolItem { at, .. }) = item { at.get_or_insert(now); }
}

impl ChatState {
    /// Hace un cambio y pone la hora a lo que añade: los mensajes y las herramientas llevan la de aparecer, y el cierre
    /// de una respuesta, cuándo empezó, cuándo terminó y lo que gastó. Lo que se lee de un historial (`history`) trae
    /// sus horas, o ninguna, y nunca lleva la de ahora.
    pub fn with_times(&mut self, now: u64, history: bool, change: impl FnOnce(&mut Self)) {
        let (before, started_at) = (self.items.len(), self.turn_started_at);
        // Lo nuevo va al final, o casi: las respuestas a unas preguntas se ponen justo detrás de ellas.
        let from = before.saturating_sub(3);
        let known: Vec<String> = self.items[from..].iter().map(|item| item.id().to_string()).collect();
        change(self);
        let mut finished = false;
        // Un hilo que se acorta pierde elementos: no gana ninguno.
        if !history && self.items.len() >= before {
            for item in self.items[from..].iter_mut().filter(|item| !known.iter().any(|id| id == item.id())) {
                stamp(item, now);
                let ChatItem::Turn(turn) = item else { continue };
                finished = true;
                if turn.ended_at.is_some() { continue; }
                turn.ended_at = Some(now);
                turn.started_at = started_at.or_else(|| (turn.duration_ms > 0).then(|| now.saturating_sub(turn.duration_ms))).or(turn.started_at);
                turn.usage = turn.usage.take().or_else(|| subtract_api_usage(self.api_usage.as_ref(), self.turn_usage_base.as_ref()));
            }
        }
        // El gasto se mide desde que empieza cada respuesta, también cuando Claude encadena los mensajes en espera.
        if self.turn_started_at.is_none() { self.turn_usage_base = None; }
        else if !history && (finished || self.turn_started_at != started_at) { self.turn_usage_base = self.api_usage.clone(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::token_usage::ApiUsage;
    use crate::chat::{BaseAction, TextItem, ToolStatus, TurnItem};

    fn chat() -> ChatState { ChatState::new(None, None, None, None) }
    fn tool(id: &str) -> ChatItem {
        ChatItem::Tool(ToolItem { id: id.into(), name: "Bash".into(), input: Default::default(), status: ToolStatus::Running, output: None, patch: None,
            change_stats: None, artifacts: None, a11y_events: None, at: None })
    }
    fn said(id: &str) -> ChatItem { ChatItem::Text(TextItem { id: id.into(), message_id: "m".into(), text: String::new(), done: false }) }
    fn turn(id: &str, duration_ms: u64) -> TurnItem { TurnItem { id: id.into(), duration_ms, diff: None, started_at: None, ended_at: None, usage: None } }
    fn send(id: &str, now: u64) -> BaseAction { BaseAction::Send { id: id.into(), text: "hola".into(), previews: Vec::new(), now } }
    fn spent(total: u64) -> Option<ApiUsage> { Some(ApiUsage { output_tokens: Some(total), total_tokens: Some(total), ..ApiUsage::default() }) }
    fn times(state: &ChatState) -> Vec<Option<u64>> {
        state.items.iter().map(|item| match item { ChatItem::User(user) => user.at, ChatItem::Tool(tool) => tool.at, _ => None }).collect()
    }
    fn turns(state: &ChatState) -> Vec<(Option<u64>, Option<u64>, Option<u64>)> {
        state.items.iter().filter_map(|item| match item {
            ChatItem::Turn(turn) => Some((turn.started_at, turn.ended_at, turn.usage.as_ref().and_then(|usage| usage.total_tokens))),
            _ => None,
        }).collect()
    }

    #[test]
    fn only_new_tools_and_messages_get_a_time() {
        let mut state = chat();
        state.items.push(tool("vieja"));
        state.with_times(42, false, |state| state.items.extend([tool("t1"), said("x")]));
        assert_eq!(times(&state), [None, Some(42), None]);
        state.with_times(99, false, |state| if let ChatItem::Tool(tool) = &mut state.items[1] { tool.status = ToolStatus::Done; });
        assert_eq!(times(&state), [None, Some(42), None], "completarla no cambia cuándo apareció");
        // Una respuesta que va detrás de su pregunta, no al final.
        state.with_times(120, false, |state| state.items.insert(2, tool("respuesta")));
        assert_eq!(times(&state), [None, Some(42), Some(120), None]);
        let mut items = vec![tool("a"), tool("b")];
        stamp_items(&mut items, 1, 7);
        assert_eq!(times(&ChatState { items, ..chat() }), [None, Some(7)]);
    }

    #[test]
    fn a_response_records_its_start_its_end_and_what_it_spent() {
        let mut state = chat();
        state.api_usage = spent(1000);
        state.with_times(1_000_000, false, |state| state.apply(send("m1", 1_000_000)));
        assert_eq!((times(&state), &state.turn_usage_base), (vec![Some(1_000_000)], &spent(1000)));
        // Termina, pero queda otro mensaje esperando: lo suyo se mide desde aquí.
        state.with_times(1_005_000, false, |state| {
            (state.api_usage, state.turn_started_at) = (spent(1300), Some(1_005_000));
            state.items.push(ChatItem::Turn(turn("uno", 5000)));
        });
        assert_eq!((turns(&state), &state.turn_usage_base), (vec![(Some(1_000_000), Some(1_005_000), Some(300))], &spent(1300)));
        state.with_times(1_009_000, false, |state| {
            (state.api_usage, state.turn_started_at) = (spent(1350), None);
            state.items.push(ChatItem::Turn(turn("dos", 4000)));
        });
        assert_eq!((turns(&state)[1], &state.turn_usage_base), ((Some(1_005_000), Some(1_009_000), Some(50)), &None));
    }

    #[test]
    fn what_the_assistant_says_wins_over_what_is_measured() {
        let mut state = chat();
        let told = TurnItem { started_at: Some(10), ended_at: Some(20), ..turn("suyo", 10) };
        state.with_times(900, false, |state| state.items.extend([ChatItem::Turn(told), ChatItem::Turn(turn("sin principio", 100)), ChatItem::Turn(turn("sin datos", 0))]));
        assert_eq!(turns(&state), [(Some(10), Some(20), None), (Some(800), Some(900), None), (None, Some(900), None)]);
    }

    #[test]
    fn history_and_what_was_left_after_a_cut_never_get_the_current_time() {
        let mut state = chat();
        state.with_times(500, true, |state| state.items.extend([tool("t1"), ChatItem::Turn(turn("viejo", 100)), tool("t2"), said("a"), said("b"), said("c")]));
        assert_eq!((times(&state)[0], turns(&state)), (None, vec![(None, None, None)]));
        state.with_times(600, false, |state| state.items.truncate(3));
        assert_eq!((times(&state), turns(&state)), (vec![None; 3], vec![(None, None, None)]));
        // Volver a leer el historial con una respuesta en marcha no cambia desde dónde se mide.
        state.with_times(700, false, |state| state.apply(send("m1", 700)));
        state.api_usage = spent(5);
        state.with_times(710, true, |state| { state.items.pop(); });
        assert_eq!(state.turn_usage_base, None);
    }
}
