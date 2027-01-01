//! Una pregunta a un asistente en un chat aparte: solo lee, nadie lo mira y se cierra al contestar. Así se responde
//! a otro proyecto (`errands.rs`) y a otra sesión mientras el chat trabaja (`replies.rs`).
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::Chats;
use crate::chat::content::pending_permissions;
use crate::chat::token_usage::{usage_totals, UsageTotals};
use crate::chat::{ChatItem, CompletionStatus, ProcessState};
use crate::handoff::sanitize_handoff_text;
use crate::requests::final_reply;
use crate::session::{ChatSession, Outgoing, Provider, SessionOptions};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Reply {
    /// Terminó bien. Es su mensaje final; vacío si no escribió ninguno.
    Done(String),
    /// Se cortó, con lo que llegó a escribir.
    Cut(String),
    /// El asistente se cerró, con lo último que dijo su proceso.
    Closed(String),
    /// Su cola no se pudo leer.
    Broken(String),
    /// No llegó a estar listo a tiempo.
    NotReady,
    /// No aceptó el mensaje.
    Refused,
    /// No terminó a tiempo.
    TooLong,
}

pub(super) struct Told {
    pub reply: Reply,
    pub conversation: Option<String>,
    /// La conversación es nueva y solo para esto: todo lo que gastó es de esta pregunta.
    pub usage: Option<UsageTotals>,
}

pub(super) struct Question {
    pub provider: Provider,
    pub options: SessionOptions,
    pub message: Outgoing,
    /// Lo que puede tardar en arrancar y en contestar.
    pub starts_within: Duration,
    pub answers_within: Duration,
}

/// Cierra el asistente aunque se deje de esperar a medias.
struct Guest(Arc<dyn ChatSession>);
impl Drop for Guest { fn drop(&mut self) { self.0.clone().close(); } }

/// Pregunta y espera. `joined` recibe la sesión recién abierta. `None` si se canceló o este programa no sabe
/// dirigir ese asistente.
pub(super) async fn ask(chats: &Chats, question: Question, stop: &CancellationToken, joined: impl FnOnce(&Arc<dyn ChatSession>)) -> Option<Told> {
    let (events, _ignored) = mpsc::unbounded_channel();
    let session = (chats.assistants.session)(&chats.launcher, question.provider, question.options, events)?;
    let guest = Guest(session.clone());
    joined(&session);
    let queue = session.queue();
    let (mut changes, mut queued) = (session.changes(), queue.changes());
    session.clone().show();

    let mut message = Some(question.message);
    let mut deadline = Instant::now() + question.starts_within;
    let (mut previous, mut before) = (None, HashSet::new());
    let reply = loop {
        (changes.mark_unchanged(), queued.mark_unchanged());
        // Nadie ve lo que pida: se le niega en vez de dejarlo esperando.
        let asked: Vec<String> = session.read(|state| pending_permissions(&state.items).map(|card| card.id.clone()).collect());
        for card in asked { session.clone().answer(&card, false, false, None); }

        let (process, idle, died) = session.read(|state| (state.process, state.pending_turns == 0, state.stderr.iter().rev().take(2).rev().cloned().collect::<Vec<_>>().join(" ")));
        if matches!(process, ProcessState::Failed | ProcessState::Exited) { break Reply::Closed(died); }
        if message.is_some() {
            if let Some(error) = queue.error() { break Reply::Broken(error); }
            if process == ProcessState::Ready && queue.ready() && idle {
                session.read(|state| {
                    previous = state.last_completion.as_ref().map(|done| done.id.clone());
                    before = state.pending_message_ids.iter().cloned().chain(state.items.iter().filter_map(|item| if let ChatItem::User(user) = item { Some(user.id.clone()) } else { None })).collect();
                });
                let sending = session.clone().send(message.take().expect("todavía no se envió"));
                let accepted = tokio::select! { accepted = sending => accepted, () = stop.cancelled() => return None };
                if !accepted { break Reply::Refused; }
                deadline = Instant::now() + question.answers_within;
                continue;
            }
        } else if let Some(reply) = session.read(|state| {
            let done = state.last_completion.as_ref().filter(|done| Some(&done.id) != previous.as_ref() && done.message_ids.iter().any(|id| !before.contains(id)))?;
            let text = sanitize_handoff_text(&final_reply(&state.items, &done.item_ids.iter().cloned().collect())).trim().to_string();
            Some(if done.status == CompletionStatus::Completed { Reply::Done(text) } else { Reply::Cut(text) })
        }) { break reply; }

        tokio::select! {
            () = stop.cancelled() => return None,
            changed = changes.changed() => if changed.is_err() { break Reply::Closed(String::new()); },
            Ok(()) = queued.changed() => {}
            () = tokio::time::sleep_until(deadline) => {
                if message.is_some() { break Reply::NotReady; }
                session.clone().interrupt();
                break Reply::TooLong;
            }
        }
    };
    let (conversation, usage) = session.read(|state| (state.session_id.clone(), usage_totals(state.api_usage.as_ref())));
    drop(guest);
    Some(Told { reply, conversation, usage })
}
