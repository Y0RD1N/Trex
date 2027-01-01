//! Las opciones de las llamadas y lo que se recuerda de una a otra. De `src/voiceMemory.ts`.
//!
//! Lo guarda la ventana, en su equipo. Solo son temas cortos y sin secretos; nunca audio ni transcripciones.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::coordinator::{Job, JobStatus, TEAM};
use super::{fold, Project, Refs, Session, Status};
use crate::chat::format::{format_date_time, TimeFormat};
use crate::handoff::sanitize_handoff_text;
use crate::text::{head, len16, one_line, trim};

const DAY: u64 = 86_400_000;
const KEPT_DAYS: u64 = 14;
const MOST_TOPICS: usize = 40;
/// Minutos en silencio para colgar; 0 es nunca.
pub const IDLE_CHOICES: [u32; 5] = [0, 1, 5, 10, 15];

/// Todo nace apagado y las llamadas no se cierran solas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Options { pub coordinate: bool, pub remember: bool, pub compact: bool, pub idle_minutes: u32 }

impl Options {
    pub fn read(saved: &Value) -> Self {
        let on = |name: &str| saved[name] == true;
        let minutes = saved["idleMinutes"].as_u64().and_then(|minutes| u32::try_from(minutes).ok());
        Self { coordinate: on("coordinate"), remember: on("coordinate") && on("remember"), compact: on("compact"), idle_minutes: minutes.filter(|minutes| IDLE_CHOICES.contains(minutes)).unwrap_or(0) }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Topic {
    pub at: u64,
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Qué encargo es.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multiple: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Memory { options: Options, topics: Vec<Topic> }

fn clean(text: &str) -> String { head(&one_line(&sanitize_handoff_text(text)), 320).into() }
fn fresh(topic: &Topic, now: u64) -> bool { topic.at <= now && topic.at + KEPT_DAYS * DAY >= now }
fn day(at: u64) -> String { format_date_time(at, TimeFormat::Hours24).split(',').next().unwrap_or_default().into() }

impl Memory {
    /// Lo guardado. Sin memoria entre llamadas no se lee ningún tema.
    pub fn read(options: &Value, topics: &Value, now: u64) -> Self {
        let options = Options::read(options);
        let mut kept: Vec<Topic> = if options.remember { topics.as_array().into_iter().flatten().filter_map(|topic| serde_json::from_value(topic.clone()).ok()).filter(|topic| fresh(topic, now)).collect() } else { Vec::new() };
        kept.drain(..kept.len().saturating_sub(MOST_TOPICS));
        Self { options, topics: kept }
    }

    pub fn options(&self) -> Options { self.options }
    /// Los temas, para guardarlos.
    pub fn topics(&self) -> &[Topic] { &self.topics }
    pub fn forget(&mut self) { self.topics.clear(); }

    pub fn configure(&mut self, mut options: Options) {
        if !IDLE_CHOICES.contains(&options.idle_minutes) { options.idle_minutes = 0; }
        options.remember &= options.coordinate;
        if !options.remember { self.forget(); }
        self.options = options;
    }

    fn save(&mut self, topic: Topic, now: u64) {
        if topic.note.is_empty() { return; }
        self.topics.retain(|known| fresh(known, now));
        // Los avisos de un encargo anterior no cambian a quién se refiere «dile que siga».
        if let Some(known) = topic.key.as_ref().and_then(|key| self.topics.iter_mut().find(|known| known.key.as_ref() == Some(key))) { *known = topic; return; }
        if self.topics.len() == MOST_TOPICS { self.topics.remove(0); }
        self.topics.push(topic);
    }

    /// De qué se habló en un turno. Contesta si hay algo nuevo que guardar.
    pub fn remember(&mut self, text: &str, project: &str, session: Option<&str>, now: u64) -> bool {
        if !self.options.remember || len16(trim(text)) < 6 { return false; }
        self.save(Topic { at: now, project: project.into(), session: session.map(String::from), note: clean(text), provider: None, key: None, state: None, multiple: false }, now);
        true
    }

    pub fn remember_job(&mut self, job: &Job, now: u64) -> bool {
        if !self.options.remember { return false; }
        let key = format!("{}-{}", job.created, job.id);
        // Borrar la memoria también olvida los encargos que siguen en marcha.
        if job.status != JobStatus::Sent && !self.topics.iter().any(|known| known.key.as_ref() == Some(&key)) { return false; }
        self.save(Topic { at: job.created, project: job.project.clone(), session: Some(job.session.clone()), note: clean(&job.text), provider: Some(job.agent.clone()), key: Some(key), state: Some(job.status.label().into()), multiple: job.multiple }, now);
        true
    }

    /// A quién se refiere «dile que siga»: el último encargo, si fue a un solo chat y sigue abierto.
    pub fn last_destination(&self, sessions: &[Session], refs: &mut Refs, now: u64) -> Option<Value> {
        if !self.options.remember { return None; }
        let topic = self.topics.iter().rev().find(|topic| topic.key.is_some() && fresh(topic, now)).filter(|topic| !topic.multiple)?;
        let open = still_open(topic, sessions)?;
        Some(json!({ "session": refs.of(&open.id), "proyecto": clean(&open.project.name), "agente": topic.provider }))
    }

    pub fn recall(&self, input: &Value, projects: &[Project], sessions: &[Session], refs: &mut Refs, now: u64) -> Value {
        if !self.options.remember { return json!({ "error": "La memoria entre llamadas está apagada." }); }
        let query = fold(input["query"].as_str().unwrap_or_default());
        let query = head(trim(&query), 80);
        let wanted = match &input["daysAgo"] {
            Value::Null => None,
            // Un modelo escribe «2.0» tan bien como «2».
            days => match days.as_f64().filter(|days| days.fract() == 0. && (0. ..=KEPT_DAYS as f64).contains(days)) { Some(days) => Some(day(now.saturating_sub(days as u64 * DAY))), None => return json!({ "error": "Elige un día de las últimas dos semanas." }) },
        };
        let found: Vec<Value> = self.topics.iter().rev().filter(|topic| fresh(topic, now) && wanted.as_ref().is_none_or(|wanted| day(topic.at) == *wanted)).filter_map(|topic| {
            let project = projects.iter().find(|project| project.id == topic.project)?;
            let note = clean(&topic.note);
            if !fold(&format!("{note} {} {}", project.name, topic.provider.as_deref().unwrap_or_default())).contains(query) { return None; }
            Some(json!({ "fecha": format_date_time(topic.at, TimeFormat::Hours24), "proyecto": clean(&project.name), "tema": note, "agente": topic.provider, "ultimo_estado": topic.state,
                "session": still_open(topic, sessions).map(|open| refs.of(&open.id)) }))
        }).take(6).collect();
        json!({ "recuerdos": found })
    }
}

/// El chat del que se habló, si sigue abierto con el mismo asistente. Nunca se cambia por otro.
fn still_open<'a>(topic: &Topic, sessions: &'a [Session]) -> Option<&'a Session> {
    sessions.iter().find(|session| Some(&session.id) == topic.session.as_ref() && session.project.id == topic.project && session.status != Status::Exited
        && topic.provider.as_deref().is_none_or(|agent| agent == TEAM || agent == session.provider.name()))
}
