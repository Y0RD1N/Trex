//! Lo que se pide de viva voz, hecho en el servidor, que puede estar en otro equipo. De lo que le daba `src/App.tsx` a `useVoiceCall`.
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use gpui_kit::*;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use trex_engine::chats::Sent;
use trex_engine::voice::{context::{Match, View}, Desk, Detail, Profile, Project, Session, Snapshot, World, COMMAND};

use crate::shelf::usual_profile;
use crate::{clock, far, link, nav};

/// Un chat recién abierto tarda un momento en poder recibir mensajes.
const LOOKS: usize = 100;
const LOOK: Duration = Duration::from_millis(150);
/// Lo que se espera a otro equipo antes de contestar sin él: quien habla está esperando.
const AFAR: Duration = Duration::from_secs(4);

/// Cada petición sale de la conexión de la ventana.
#[derive(Clone)]
pub struct Remote(pub AsyncApp);

impl Remote {
    async fn ask<T: DeserializeOwned>(&self, method: &'static str, params: Value) -> Result<T, String> { read(self.0.update(|cx| link::ask(method, params, cx)).await) }

    pub async fn run<T: DeserializeOwned>(&self, command: &str, args: Value) -> Result<T, String> { self.ask("desk.run", json!({ "command": command, "args": args })).await }

    /// Lo mismo a varios servidores a la vez, a cada uno lo suyo. Los de fuera que no contestan a tiempo se quedan sin respuesta.
    async fn each<T: DeserializeOwned>(&self, asked: impl IntoIterator<Item = (String, Value)>) -> Vec<(String, Result<T, String>)> {
        let sent: Vec<_> = self.0.update(|cx| asked.into_iter().map(|(near, args)| { let answer = link::ask_near(&near, "desk.run", json!({ "command": COMMAND, "args": args }), cx); (near, answer) }).collect());
        let late = self.0.background_executor().timer(AFAR);
        tokio::pin!(late);
        let mut told = Vec::new();
        let mut over = false;
        for (near, mut answer) in sent {
            let answer = if far::server_of(&near).is_none() { read(answer.await) } else if over { answer.try_recv().map_or_else(|_| Err(String::new()), |answer| read(Ok(answer))) } else {
                tokio::select! { biased; answer = answer => read(answer), () = &mut late => { over = true; Err(String::new()) } }
            };
            told.push((near, answer));
        }
        told
    }

    /// Algo de unos chats, que pueden ser de varios equipos. De los que no contestan no se sabe nada, que no es lo mismo que estar cerrados.
    async fn about<T: DeserializeOwned>(&self, what: &str, chats: &[String]) -> HashMap<String, Option<T>> {
        let mut whose: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for chat in chats { whose.entry(far::tag(far::server_of(chat), "")).or_default().push(chat.clone()); }
        let asked: Vec<_> = whose.iter().map(|(near, chats)| (near.clone(), json!({ "do": what, "chats": chats }))).collect();
        let mut known = HashMap::new();
        for (near, told) in self.each::<HashMap<String, T>>(asked).await {
            let Ok(mut told) = told else { continue };
            for chat in &whose[&near] { known.insert(chat.clone(), told.remove(far::bare(chat))); }
        }
        known
    }

    /// Cómo van unos chats: nada si ya se cerraron. Faltan los de un servidor con el que no se puede hablar.
    pub async fn look(&self, chats: &[String]) -> HashMap<String, Option<Snapshot>> { self.about("snapshots", chats).await }

    async fn act(&self, chat: &str, action: Value) -> Result<Value, String> { self.ask("chat.act", json!({ "chat": chat, "action": action })).await }
}

fn read<T: DeserializeOwned>(answer: Result<Result<Value, String>, tokio::sync::oneshot::error::RecvError>) -> Result<T, String> {
    serde_json::from_value(answer.unwrap_or_else(|_| Err("Se cortó la conexión con el servidor.".into()))?).map_err(|error| format!("El servidor contestó algo que no se entiende: {error}"))
}

fn known<T>(all: HashMap<String, Option<T>>) -> HashMap<String, T> { all.into_iter().filter_map(|(chat, told)| Some((chat, told?))).collect() }

/// Los chats tal como los nombra la ventana: los de otro equipo, con su marca.
fn marked(near: &str, mut chats: Vec<Session>) -> Vec<Session> {
    for chat in &mut chats { for id in [&mut chat.id, &mut chat.project.id] { *id = far::beside(near, id); } }
    chats
}

impl Desk for Remote {
    async fn world(&self) -> Result<World, String> {
        let servers = self.0.update(|cx| nav::home(cx).map(crate::home::Home::connected)).ok_or("Trex todavía se está abriendo.")?;
        let mut sessions = Vec::new();
        for (near, chats) in self.each(servers.into_iter().map(|near| (near, json!({ "do": "sessions" })))).await {
            match chats { Ok(chats) => sessions.extend(marked(&near, chats)), Err(why) if near.is_empty() => return Err(why), Err(_) => {} }
        }
        self.0.update(|cx| {
            let home = nav::home(cx).ok_or("Trex todavía se está abriendo.")?;
            let chat = nav::current(cx).filter(|chat| home.chat(chat).is_some_and(|chat| !chat.is_terminal()));
            Ok(World {
                now: clock::now(), sessions, project: nav::here(cx), session: chat,
                projects: home.projects.iter().map(|project| Project { id: project.id.clone(), name: project.name.clone(), path: project.path.clone() }).collect(),
                places: home.projects.iter().filter_map(|project| Some((project.id.clone(), home.far_of(&project.id)?.name.clone()))).collect(),
                profiles: home.connected().iter().flat_map(|near| {
                    let place = home.far_of(near).map(|far| far.name.clone());
                    home.agents_of(near).map(move |profile| Profile { id: profile.id.clone(), name: profile.name.clone(), provider: profile.provider, place: place.clone() })
                }).collect(),
            })
        })
    }

    fn select(&self, project: &str) { self.0.update(|cx| nav::pick(project, cx)); }

    async fn open(&self, project: &str, profile: Option<&str>) -> Result<String, String> {
        let wanted = match profile { Some(profile) => Some(profile.to_string()), None => self.0.update(|cx| nav::home(cx).and_then(|home| usual_profile(home, project)).map(String::from)) };
        let made: String = self.ask("chat.new", json!({ "project": project, "profile": wanted.ok_or("No hay ningún asistente configurado.")? })).await?;
        // Los que se reparten entre agentes se abren de fondo: la persona sigue donde estaba.
        if profile.is_none() { self.0.update(|cx| nav::expect(made.clone(), cx)); }
        Ok(made)
    }

    async fn ready(&self, chat: &str) -> bool {
        for _ in 0..LOOKS {
            if self.look(&[chat.to_string()]).await.remove(chat).flatten().is_some_and(|now| now.ready) { return true; }
            self.0.background_executor().timer(LOOK).await;
        }
        false
    }

    async fn send(&self, chat: &str, text: &str) -> Result<Sent, String> {
        let told = self.act(chat, json!({ "do": "write", "message": { "text": text } })).await?;
        Ok(if told["result"] == "queued" { Sent::Queued } else { Sent::Accepted })
    }

    async fn interrupt(&self, chat: &str) -> Result<(), String> { self.act(chat, json!({ "do": "interrupt" })).await.map(|_| ()) }

    async fn commits(&self, project: &Project, hours: u32) -> Vec<String> { self.run("voice_recent_commits", json!({ "cwd": project.path, "hours": hours })).await.unwrap_or_default() }

    async fn details(&self, chats: &[String]) -> HashMap<String, Detail> { known(self.about("details", chats).await) }

    async fn snapshots(&self, chats: &[String]) -> HashMap<String, Snapshot> { known(self.look(chats).await) }

    async fn page(&self, chat: &str, view: View, cursor: usize) -> Value {
        self.run(COMMAND, json!({ "do": "page", "chat": chat, "view": view, "cursor": cursor })).await.unwrap_or_else(|why| json!({ "error": why }))
    }

    async fn search(&self, project: &Project, query: &str) -> Result<Vec<Match>, String> {
        let mut found: Vec<Match> = read(self.0.update(|cx| link::ask_near(&project.id, "chat.find", json!({ "query": query }), cx)).await)?;
        found.retain(|one| one.location.project_id == project.id);
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_chat_of_another_computer_is_named_as_the_window_does() {
        let chat = || serde_json::from_value::<Session>(json!({ "id": "a", "title": "Hola", "project": { "id": "p", "name": "tienda" }, "provider": "claude", "agent": "Claude", "model": null, "status": "idle", "need": null, "updatedAt": 1 })).unwrap();
        let away = marked("trex://0a1b2c3d/", vec![chat()]).remove(0);
        assert_eq!((&*away.id, &*away.project.id), ("trex://0a1b2c3d/a", "trex://0a1b2c3d/p"));
        assert_eq!(marked("", vec![chat()]), [chat()]);
    }
}
