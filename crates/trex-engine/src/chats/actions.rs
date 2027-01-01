//! Lo que se le puede pedir a un chat desde otro programa (la ventana de Trex), con los mismos nombres y datos
//! que su `ChatSession`. Aquí no se decide nada: quien pide ya decidió.
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{json, Value};

use super::chat::Written;
use super::Chat;
use crate::chat::{Decision, QuestionChoice, Tone};
use crate::queue::QueuedMessage;
use crate::session::{ChatSession, Outgoing};

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ChatAction {
    /// Alguien lo mira por primera vez: arranca y carga su historial.
    Show,
    Start,
    /// Lo que escribe la persona. Aquí se decide si entra ya, si espera en la cola y qué avisos lo acompañan;
    /// contesta `accepted` o `queued`.
    Write { message: Written },
    Send { message: Outgoing },
    SendNow { message: Outgoing },
    Steer { message: Outgoing },
    /// El siguiente turno es lo que haya en la cola.
    DeliverQueued,
    /// Uno de los mensajes que esperan, ahora mismo.
    DeliverNow { id: String },
    Edit { id: String, message: Outgoing },
    Reset,
    Command { name: String, args: String },
    RefreshSkills,
    Notice { tone: Tone, text: String },
    Interrupt,
    Recover,
    Answer { item: String, allowed: bool, remember: bool, #[serde(default)] choices: Option<Vec<QuestionChoice>> },
    Mode { value: String },
    Model { value: String },
    Effort { value: String },
    Fast { value: bool },
    /// Su nombre en la ventana.
    Title { value: String },
    LoadQueue,
    Enqueue { message: QueuedMessage },
    Remove { id: String },
    Update { id: String, text: String, expected: String },
    ClaimDirect { id: String, expected: QueuedMessage },
    AckDirect { id: String },
    RestoreDirect { id: String },
    RefreshTerminals,
    ReadTerminal { id: String },
    WriteTerminal { id: String, text: String },
    StopTerminal { id: String },
    ReadSubagent { id: String, #[serde(default)] cursor: Option<String> },
    /// Hay algo en la cola para el asistente que la lee él mismo.
    NotifyInbox,
    /// Entrega el contexto de otro chat que quedó pendiente.
    Carry,
    /// Vuelve a leer el uso de la cuenta.
    RefreshUsage,
    /// Uno de los botones de `extras().setup`.
    Setup { action: String },
    /// Qué hace una sala o un equipo con un mensaje antes de tratarlo como en un chat cualquiera.
    BeforeSend { message: Outgoing },
    /// Lo que solo se le puede pedir a una sala o a un equipo.
    Request { action: Value },
}

impl Chat {
    /// Hace lo que se le pide y espera a que esté hecho, salvo la respuesta del asistente. `member` es uno de los
    /// agentes de una sala o de un equipo; sin él, el chat.
    pub async fn act(self: &Arc<Self>, member: Option<&str>, action: ChatAction) -> Result<Value, String> {
        let session: Arc<dyn ChatSession> = match member {
            None => self.session().clone(),
            Some(id) => self.group().and_then(|group| group.members().into_iter().find(|member| member.id == id)).ok_or("Ese agente ya no está en el chat.")?.session,
        };
        let queue = session.queue();
        let terminals = || session.terminals().ok_or("Este asistente no tiene terminales.");
        let saved = |snapshot: Result<crate::queue::QueueSnapshot, crate::Failure>| snapshot.map(|snapshot| json!(snapshot)).map_err(|error| error.to_string());
        Ok(match action {
            ChatAction::Show => { session.show(); Value::Null }
            ChatAction::Start => { session.start().await; Value::Null }
            ChatAction::Write { message } => {
                if member.is_some() { return Err("A un agente de un grupo se le escribe desde el chat del grupo.".into()); }
                json!(self.write(message).await?)
            }
            ChatAction::Send { message } => json!(session.send(message).await),
            ChatAction::SendNow { message } => json!(session.send_now(message).await),
            ChatAction::Steer { message } => json!(session.steer(message).await),
            ChatAction::DeliverQueued => json!(session.deliver_queued().await),
            ChatAction::DeliverNow { id } => { self.deliver_now(&id).await?; Value::Null }
            ChatAction::Edit { id, message } => { session.edit(id, message).await?; Value::Null }
            ChatAction::Reset => { session.reset(); Value::Null }
            ChatAction::Command { name, args } => json!(session.run_command(&name, &args)),
            ChatAction::Carry => { self.deliver_carriage(); Value::Null }
            ChatAction::RefreshSkills => { session.refresh_skills().await?; Value::Null }
            ChatAction::Notice { tone, text } => { session.notice(tone, &text); Value::Null }
            ChatAction::Interrupt => { if member.is_none() { self.stop() } else { session.interrupt() } Value::Null }
            ChatAction::Recover => { session.recover().await?; Value::Null }
            ChatAction::Answer { item, allowed, remember, choices } => {
                // Dos toques seguidos llegan como dos peticiones: el segundo no es un error.
                let pending = session.read(|state| state.items.iter().filter_map(crate::chat::ChatItem::as_permission).any(|card| card.id == item && card.state == Decision::Pending));
                match member {
                    _ if !pending => {}
                    None => self.answer(&item, allowed, remember, choices)?,
                    Some(_) => session.answer(&item, allowed, remember, choices),
                }
                Value::Null
            }
            ChatAction::Mode { value } => { session.set_mode(&value); Value::Null }
            ChatAction::Model { value } => { session.set_model(&value); Value::Null }
            ChatAction::Effort { value } => { session.set_effort(&value); Value::Null }
            ChatAction::Fast { value } => { session.set_fast(value); Value::Null }
            ChatAction::Title { value } => { if member.is_none() { self.rename(&value); } Value::Null }
            ChatAction::LoadQueue => saved(queue.load().await)?,
            ChatAction::Enqueue { message } => saved(queue.enqueue(message).await)?,
            ChatAction::Remove { id } => saved(queue.remove(&id).await)?,
            ChatAction::Update { id, text, expected } => saved(queue.update(&id, &text, &expected).await)?,
            ChatAction::ClaimDirect { id, expected } => saved(queue.claim_direct(&id, &expected).await)?,
            ChatAction::AckDirect { id } => saved(queue.ack_direct(&id).await)?,
            ChatAction::RestoreDirect { id } => saved(queue.restore_direct(&id).await)?,
            ChatAction::RefreshTerminals => { terminals()?.refresh().await; Value::Null }
            ChatAction::ReadTerminal { id } => { terminals()?.read(&id).await?; Value::Null }
            ChatAction::WriteTerminal { id, text } => { terminals()?.write(&id, &text).await?; Value::Null }
            ChatAction::StopTerminal { id } => { terminals()?.stop(&id).await?; Value::Null }
            ChatAction::ReadSubagent { id, cursor } => json!(session.subagents().ok_or("Este asistente no tiene subagentes.")?.read(&id, cursor.as_deref()).await?),
            ChatAction::NotifyInbox => { session.notify_inbox().await?; Value::Null }
            ChatAction::RefreshUsage => { session.refresh_usage().await?; Value::Null }
            ChatAction::Setup { action } => { session.run_setup(&action).await; Value::Null }
            ChatAction::BeforeSend { message } => json!(self.group().ok_or("Este chat no es una sala ni un equipo.")?.clone().before_send(message).await),
            ChatAction::Request { action } => self.group().ok_or("Este chat no es una sala ni un equipo.")?.clone().request(action).await?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_actions_are_written_as_the_window_sends_them() {
        let read = |value: Value| serde_json::from_value::<ChatAction>(value).unwrap();
        assert_eq!(read(json!({ "do": "send", "message": { "text": "Hola", "images": [], "previews": [] } })), ChatAction::Send { message: Outgoing { text: "Hola".into(), ..Outgoing::default() } });
        assert_eq!(read(json!({ "do": "answer", "item": "k", "allowed": true, "remember": false })), ChatAction::Answer { item: "k".into(), allowed: true, remember: false, choices: None });
        assert_eq!(read(json!({ "do": "notice", "tone": "warn", "text": "x" })), ChatAction::Notice { tone: Tone::Warn, text: "x".into() });
        assert_eq!(read(json!({ "do": "claimDirect", "id": "m", "expected": { "id": "m", "text": "t", "images": [], "previews": [], "createdAt": 3 } })),
            ChatAction::ClaimDirect { id: "m".into(), expected: QueuedMessage { id: "m".into(), text: "t".into(), created_at: 3, ..QueuedMessage::default() } });
        assert_eq!(read(json!({ "do": "request", "action": { "do": "resume" } })), ChatAction::Request { action: json!({ "do": "resume" }) });
        assert!(serde_json::from_value::<ChatAction>(json!({ "do": "borrar" })).is_err());
    }
}
