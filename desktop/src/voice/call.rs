//! Lo que se pide de viva voz. De `src/hooks/useVoiceCall.ts`.
//!
//! Con el modo local, cada frase se le pasa a Claude con el estado de los proyectos y los chats, se hace lo que conteste y se dice en
//! alto, de una en una. En una llamada es Gemini quien pide cosas ([`tools`]) y aquí se hacen. Las cuentas son de `trex_engine::voice`.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use trex_engine::text::head;
use trex_engine::voice::brain::{self, Action, Exchange, Question};
use trex_engine::voice::coordinator::{self, Coordinator};
use trex_engine::voice::tools::{self, Talk, Team};
use trex_engine::voice::Desk;
use trex_voice::Voice as Engine;

use super::desk::Remote;
use super::words::{Line, Utterance};
use super::{Sharing, Voice};
use crate::over::say;
use crate::{clock, nav};

/// Lo que se recuerda de la conversación con el modo local.
const TURNS: usize = 4;
/// Lo que queda a la vista por qué terminó una llamada.
const FAREWELL: Duration = Duration::from_secs(8);
/// Cada cuánto se mira cómo van los encargos. Sin encargos no se mira nada.
const LOOK: Duration = Duration::from_secs(1);
/// Lo que se guarda como mucho de un turno, mientras dura.
const TOPIC: usize = 1_500;

/// Lo que enseña la cabecera de la conversación en curso.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Talking {
    pub thinking: bool,
    pub line: Option<Line>,
    /// Segundos que faltan para colgar por silencio; cero si no se va a colgar.
    pub idle: u64,
    /// Por qué terminó la última, si no fue lo normal.
    pub end: Option<SharedString>,
}

/// Lo que gastó la última respuesta de Gemini, según él.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage { pub prompt: u64, pub cached: Option<u64>, pub output: u64, pub thoughts: u64, pub saved_usd: Option<f64> }

pub struct Call {
    said: mpsc::UnboundedSender<Utterance>,
    pub talking: Talking,
    pub usage: Option<Usage>,
    /// Cuánto duró la última y cómo acabó.
    pub last: String,
    /// El número de la llamada en curso.
    id: Option<u64>,
    /// Empezó con la coordinación encendida: cambiarla a medias pide otra llamada.
    coordinated: bool,
    talk: Rc<Talk>,
    turn_over: bool,
    /// Este turno lo empezó un aviso de trex y no la persona.
    notice: bool,
    spoken: String,
    topic: (Option<String>, Option<String>),
    coordinator: Rc<RefCell<Coordinator>>,
    /// Los repartos en marcha y quien mira cómo van los encargos.
    delivering: usize,
    watch: Option<Task<()>>,
    forgetting: Option<Task<()>>,
}

/// El chat que se mira, si es un chat.
fn in_sight(cx: &App) -> Option<String> { nav::current(cx).filter(|chat| nav::home(cx).and_then(|home| home.chat(chat)).is_some_and(|chat| !chat.is_terminal())) }

impl Call {
    pub fn new(cx: &mut Context<Voice>) -> Self {
        let (said, mut asked) = mpsc::unbounded_channel();
        cx.spawn(async move |voice, cx| {
            let mut local = Local::default();
            while let Some(said) = asked.recv().await { if local.attend(&voice, said, cx).await.is_none() { return; } }
        }).detach();
        Self {
            said, talking: Talking::default(), usage: None, last: String::new(), id: None, coordinated: false, talk: Rc::default(), turn_over: false, notice: false, spoken: String::new(), topic: (None, None),
            coordinator: Rc::default(), delivering: 0, watch: None, forgetting: None,
        }
    }

    /// La siguiente frase espera a que termine la respuesta anterior.
    pub fn attend(&self, said: Utterance) { let _ = self.said.send(said); }

    fn start_topic(&mut self, text: &str, cx: &App) { (self.spoken, self.topic) = (text.into(), (nav::here(cx), in_sight(cx))); }
}

// --- El modo local -----------------------------------------------------------------------------------

/// Lo que dura una conversación desde «oye trex».
#[derive(Default)]
struct Local { talk: Talk, history: Vec<Exchange> }

/// Le pregunta a Claude. La esfera enseña que está pensando mientras dura.
async fn think(engine: &Engine, desk: &Remote, system: &str, prompt: String, schema: &str) -> Result<Value, String> {
    let _thinking = engine.thinking();
    desk.run("voice_think", json!({ "system": system, "prompt": prompt, "schema": schema })).await
}

impl Local {
    /// `None` cuando ya no hay ventana.
    async fn attend(&mut self, voice: &WeakEntity<Voice>, said: Utterance, cx: &mut AsyncApp) -> Option<()> {
        if said.wake { *self = Self::default(); }
        let engine = voice.read_with(cx, |voice, _| voice.engine.clone()).ok()?;
        let command = said.command.trim();
        if command.is_empty() { return self.say(voice, &engine, command, "Dime.".into(), false, cx).await; }
        if brain::is_goodbye(command) {
            self.say(voice, &engine, command, "Vale.".into(), false, cx).await?;
            *self = Self::default();
            // Lo siguiente vuelve a necesitar «oye trex» y la esfera se va.
            engine.end_conversation();
            return Some(());
        }
        show(voice, Talking { thinking: true, ..Default::default() }, cx)?;
        let (reply, consulted) = self.answer(&engine, command, &Remote(cx.clone())).await.unwrap_or_else(|why| (format!("No pude hacerlo. {why}"), false));
        self.say(voice, &engine, command, reply, consulted, cx).await
    }

    /// Lo que se contesta, y si salió de leer los chats: eso no se repite en la conversación.
    async fn answer(&self, engine: &Engine, command: &str, desk: &Remote) -> Result<(String, bool), String> {
        let world = desk.world().await?;
        let (sessions, active) = {
            let mut refs = self.talk.refs.borrow_mut();
            let sessions = brain::listed(&world.sessions, &mut refs, world.now, world.session.as_deref());
            (sessions, world.chat_in_sight().map(|id| refs.of(id)))
        };
        let prompt = brain::prompt(Question { now: world.now, projects: &world.projects, project: world.in_sight(), session: active.as_deref(), sessions: &sessions, history: &self.history, command });
        let reply = brain::reply(&think(engine, desk, brain::SYSTEM, prompt, &brain::schema()).await?);
        if let Some(target) = reply.actions.iter().find_map(|action| if let Action::Inspect(target) = action { Some(target) } else { None }) {
            let told = match tools::inspect(target, &self.talk, &world, desk).await { Ok(told) => told, Err(why) => return Ok((why, true)) };
            let answer = think(engine, desk, brain::WORK_SYSTEM, brain::work_prompt(command, &told), brain::SAY_SCHEMA).await?;
            return Ok((brain::said(&answer).unwrap_or_else(|| "No pude preparar el estado del trabajo.".into()), true));
        }
        // Un resumen no se mezcla con órdenes.
        let summary = reply.actions.iter().find(|action| matches!(action, Action::Summarize { .. }));
        let actions = summary.map_or_else(|| reply.actions.clone(), |action| vec![action.clone()]);
        let outcome = brain::run(&actions, &world.projects, |name| self.talk.refs.borrow().id(name).map(String::from), desk).await;
        let mut told = reply.say;
        if let Some((hours, only)) = &outcome.summary {
            let worked = tools::recent(*hours, only.as_ref(), &self.talk, &world, desk).await;
            let answer = think(engine, desk, brain::SUMMARY_SYSTEM, brain::summary_prompt(*hours, &worked), brain::SAY_SCHEMA).await?;
            told = brain::said(&answer).unwrap_or_else(|| "No pude preparar el resumen.".into());
        }
        let told = brain::spoken(&told, &outcome.problems);
        Ok((if told.is_empty() { "Hecho.".into() } else { told }, summary.is_some()))
    }

    async fn say(&mut self, voice: &WeakEntity<Voice>, engine: &Engine, command: &str, reply: String, consulted: bool, cx: &mut AsyncApp) -> Option<()> {
        self.history.push(Exchange { you: command.into(), trex: if consulted { "Consulté el trabajo.".into() } else { reply.clone() } });
        self.history.drain(..self.history.len().saturating_sub(TURNS));
        show(voice, Talking::default(), cx)?;
        let engine = engine.clone();
        // Si no se puede decir, lo cuenta el estado de la voz.
        let _ = cx.background_spawn(async move { engine.speak(&reply) }).await;
        Some(())
    }
}

fn show(voice: &WeakEntity<Voice>, talking: Talking, cx: &mut AsyncApp) -> Option<()> { voice.update(cx, |voice, cx| { voice.call.talking = talking; cx.notify(); }).ok() }

// --- Las llamadas ------------------------------------------------------------------------------------

impl Voice {
    pub fn talking(&self) -> &Talking { &self.call.talking }
    pub fn usage(&self) -> Option<&Usage> { self.call.usage.as_ref() }
    pub fn last_call(&self) -> &str { &self.call.last }

    fn finish_topic(&mut self, cx: &mut Context<Self>) {
        let spoken = std::mem::take(&mut self.call.spoken);
        let (true, false, Some(project)) = (self.call.coordinated, self.call.notice, &self.call.topic.0) else { return };
        if self.memory.borrow_mut().remember(&spoken, project, self.call.topic.1.as_deref(), clock::now()) { self.keep(cx); }
    }

    fn next_turn(&mut self, text: &str, cx: &mut Context<Self>) {
        self.finish_topic(cx);
        self.call.start_topic(text, cx);
        self.call.coordinator.borrow_mut().new_turn();
        (self.call.notice, self.call.turn_over) = (false, false);
        self.call.talk.reading.set(false);
    }

    /// Lo que cuenta la llamada (`voice://live`).
    pub(super) fn hear_call(&mut self, event: &Value, cx: &mut Context<Self>) {
        match event["kind"].as_str().unwrap_or_default() {
            "usage" => self.call.usage = serde_json::from_value(event.clone()).ok(),
            // trex va a contar cómo va un encargo: lo que conteste el modelo no es una orden de la persona.
            "notice" => { self.finish_topic(cx); (self.call.notice, self.call.turn_over) = (true, true); self.call.talk.reading.set(true); }
            "state" => match event["state"].as_str().unwrap_or_default() {
                "ended" => self.hung_up(event, cx),
                state => {
                    let line = match state { "connecting" => Line::Connecting, "reconnecting" => Line::Reconnecting, _ => Line::Talking };
                    if line == Line::Connecting {
                        // Cada llamada empieza con nombres cortos nuevos.
                        (self.call.id, self.call.coordinated, self.call.usage, self.call.talk) = (event["call"].as_u64(), self.options().coordinate, None, Rc::default());
                        self.call.spoken.clear();
                        self.next_turn(event["firstWords"].as_str().unwrap_or_default(), cx);
                    }
                    self.call.talking = Talking { line: Some(line), ..Default::default() };
                    if line == Line::Talking { self.share(None, cx); } else { self.sharing = Sharing::default(); }
                }
            },
            _ if self.call.talking.line.is_none() => return,
            "idleWarning" => self.call.talking.idle = event["seconds"].as_u64().unwrap_or(0),
            "heard" => {
                if self.call.turn_over { self.next_turn("", cx); }
                let spoken = std::mem::take(&mut self.call.spoken) + event["text"].as_str().unwrap_or_default();
                self.call.spoken = head(&spoken, TOPIC).into();
                return;
            }
            "turn" | "interrupted" => { self.finish_topic(cx); self.call.turn_over = true; return; }
            _ => return,
        }
        cx.notify();
    }

    fn hung_up(&mut self, event: &Value, cx: &mut Context<Self>) {
        self.finish_topic(cx);
        self.call.coordinator.borrow_mut().end_call();
        let why = tools::end_message(event);
        (self.call.id, self.call.coordinated, self.call.last, self.sharing) = (None, false, tools::summary(event), Sharing::default());
        self.call.talking = Talking { end: (!why.is_empty()).then(|| why.into()), ..Default::default() };
        self.call.forgetting = self.call.talking.end.is_some().then(|| cx.spawn(async move |voice, cx| {
            cx.background_executor().timer(FAREWELL).await;
            let _ = voice.update(cx, |voice, cx| { voice.call.talking.end = None; cx.notify(); });
        }));
    }

    /// Algo que pide el modelo durante la llamada (`voice://tool`).
    pub(super) fn tool(&mut self, asked: &Value, cx: &mut Context<Self>) {
        let (Some(call), Some(id), Some(name)) = (self.call.id.filter(|call| asked["call"] == *call), asked["id"].as_str(), asked["name"].as_str()) else { return };
        let options = self.options();
        if name == "voice_setup" { return self.engine.answer_tool(id, json!({ "coordinate": options.coordinate, "compact": options.compact, "idleMinutes": options.idle_minutes })); }
        if self.call.coordinated && !options.coordinate { return self.engine.answer_tool(id, json!({ "error": "Vuelve a iniciar la llamada." })); }
        let (id, name, input) = (id.to_string(), name.to_string(), asked["args"].clone());
        let (engine, talk, coordinated, coordinator, memory) = (self.engine.clone(), self.call.talk.clone(), self.call.coordinated, self.call.coordinator.clone(), self.memory.clone());
        cx.spawn(async move |voice, cx| {
            let current = || voice.read_with(cx, |voice, _| voice.call.id == Some(call)).unwrap_or(false);
            let deliver = |chat| { let mut cx = cx.clone(); let _ = voice.update(&mut cx, |voice, cx| voice.deliver(chat, cx)); };
            let team = coordinated.then_some(Team { coordinator: &coordinator, memory: &memory, current: &current, deliver: &deliver });
            let told = tools::run(&name, &input, &talk, team, &Remote(cx.clone())).await;
            engine.answer_tool(&id, told);
        }).detach();
    }

    // --- Los encargos ---------------------------------------------------------------------------------

    /// Le manda a un chat lo que le toca y lo sigue hasta que termine, aunque se cuelgue antes.
    fn deliver(&mut self, chat: String, cx: &mut Context<Self>) {
        self.call.delivering += 1;
        let coordinator = self.call.coordinator.clone();
        cx.spawn(async move |voice, cx| {
            coordinator::deliver(&coordinator, &chat, &Remote(cx.clone())).await;
            let _ = voice.update(cx, |voice, cx| { voice.call.delivering -= 1; voice.tell_news(cx); });
        }).detach();
        if self.call.watch.is_some() { return; }
        self.call.watch = Some(cx.spawn(async move |voice, cx| {
            let desk = Remote(cx.clone());
            loop {
                cx.background_executor().timer(LOOK).await;
                let Ok((coordinator, busy)) = voice.read_with(cx, |voice, _| (voice.call.coordinator.clone(), voice.call.delivering > 0)) else { return };
                let chats = coordinator.borrow().watched();
                if chats.is_empty() && !busy { break; }
                // Sin conexión no se sabe cómo van: no es que se hayan cerrado.
                if !chats.is_empty() { for (chat, now) in desk.look(&chats).await { coordinator.borrow_mut().observe(&chat, now.as_ref()); } }
                if voice.update(cx, |voice, cx| voice.tell_news(cx)).is_err() { return; }
            }
            let _ = voice.update(cx, |voice, _| voice.call.watch = None);
        }));
    }

    /// Cuenta los encargos que cambiaron: a la persona con un aviso y, si sigue la llamada en la que los pidió, también de viva voz.
    fn tell_news(&mut self, cx: &mut Context<Self>) {
        let news = self.call.coordinator.borrow_mut().news();
        for job in news {
            if self.memory.borrow_mut().remember_job(&job, clock::now()) { self.keep(cx); }
            if !job.status.matters() { continue; }
            let project = nav::home(cx).and_then(|home| home.projects.iter().find(|project| project.id == job.project)).map(|project| project.name.clone());
            say(coordinator::told(&job, project.as_deref()), cx);
            let mine = self.call.coordinated && self.options().coordinate && self.call.coordinator.borrow().belongs_to_call(job.id);
            if let Some(call) = self.call.id.filter(|_| mine) { self.engine.progress(call, &job.agent, job.status.name(), job.id); }
        }
    }
}
