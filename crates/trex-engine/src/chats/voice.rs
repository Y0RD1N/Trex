//! Lo que pregunta la voz de los chats ([`crate::voice`]). Se contesta aquí para que de cada uno solo salga lo que se puede decir.
use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use super::{Chat, Chats};
use crate::chat::remote::{pending_item, remote_need};
use crate::chat::tasks::chat_tasks;
use crate::chat::{ChatItem, ProcessState};
use crate::requests::ProjectRequest;
use crate::voice::context::{detail, page, team, TeamView, View};
use crate::voice::{Detail, Snapshot};

#[derive(Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
enum Asked {
    Sessions,
    Details { chats: Vec<String> },
    Snapshots { chats: Vec<String> },
    Page { chat: String, view: View, #[serde(default)] cursor: usize },
}

impl Chats {
    pub fn voice(&self, asked: Value) -> Result<Value, String> {
        let asked: Asked = serde_json::from_value(asked).map_err(|error| format!("Lo que pide la voz no se entiende: {error}"))?;
        let some = |ids: Vec<String>| ids.into_iter().filter_map(|id| self.get(&id).map(|chat| (id, chat)));
        Ok(match asked {
            Asked::Sessions => self.all().iter().map(|chat| { let mut told = json!(chat.summary()); told["team"] = json!(chat.team_view()); told }).collect(),
            Asked::Details { chats } => {
                let requests = self.requests().borrow().clone();
                json!(some(chats).filter_map(|(id, chat)| Some((id, chat.voice_detail(&requests)?))).collect::<BTreeMap<_, _>>())
            }
            Asked::Snapshots { chats } => json!(some(chats).map(|(id, chat)| (id, chat.voice_snapshot())).collect::<BTreeMap<_, _>>()),
            Asked::Page { chat, view, cursor } => self.get(&chat).ok_or("Ese chat ya no está abierto.")?.session().read(|state| page(&state.items, view, cursor)),
        })
    }
}

impl Chat {
    fn team_view(&self) -> Option<TeamView> { let saved = self.group()?.saved(); team(saved.field, &saved.value) }

    /// Nada si nadie ha abierto todavía su conversación: no se sabe qué dice.
    fn voice_detail(self: &Arc<Self>, requests: &[ProjectRequest]) -> Option<Detail> {
        let started = self.tab().conversation_id.is_some();
        let (tasks, agent) = (self.group().and_then(|group| group.tasks()), self.summary().agent);
        let mine: Vec<ProjectRequest> = requests.iter().filter(|request| request.from_session == self.id()).cloned().collect();
        self.session().read(|state| {
            if started && state.process == ProcessState::Starting && state.items.is_empty() { return None; }
            let tasks = tasks.unwrap_or_else(|| chat_tasks(&state.items, &agent));
            let turn = state.items.iter().rev().find_map(|item| if let ChatItem::Turn(turn) = item { Some(&turn.id) } else { None });
            Some(detail(state, self.cwd(), &tasks, &turn.map(|turn| self.observed_in(turn)).unwrap_or_default(), &mine))
        })
    }

    fn voice_snapshot(&self) -> Snapshot {
        let (ready, team) = (self.session().queue().ready(), self.team_view());
        self.session().read(|state| {
            let pending = remote_need(pending_item(&state.items), self.cwd()).and_then(|need| json!(need.kind).as_str().map(String::from));
            Snapshot::of(state, ready, pending, team)
        })
    }
}
