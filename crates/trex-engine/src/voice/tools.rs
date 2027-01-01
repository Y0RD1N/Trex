//! Lo que puede pedir el modelo en una llamada en directo. De `src/voiceLive.ts`.
//!
//! Va por el mismo camino y con la misma validación que el modo local ([`super::brain`]). Un fallo nunca corta la llamada: vuelve
//! como `error` para que lo diga.
use std::cell::{Cell, RefCell};

use serde_json::{json, Value};

use super::brain::{self, Action};
use super::context::{self, Focus, View};
use super::coordinator::{self, Coordinator};
use super::memory::Memory;
use super::{Desk, Refs, World};

/// Lo que dura una conversación.
#[derive(Default)]
pub struct Talk {
    pub refs: RefCell<Refs>,
    pub focus: RefCell<Option<Focus>>,
    /// Este turno es de consulta: lo que se lee en un chat no puede acabar en una orden.
    pub reading: Cell<bool>,
}

/// La coordinación entre agentes, si está encendida.
pub struct Team<'a> {
    pub coordinator: &'a RefCell<Coordinator>,
    pub memory: &'a RefCell<Memory>,
    /// Sigue siendo la misma llamada.
    pub current: &'a dyn Fn() -> bool,
    /// Hay que llamar a [`coordinator::deliver`] con este chat.
    pub deliver: &'a dyn Fn(String),
}

const OFF: &str = "La coordinación por voz está apagada.";

fn error(why: impl Into<String>) -> Value { json!({ "error": why.into() }) }

pub async fn run(name: &str, input: &Value, talk: &Talk, team: Option<Team<'_>>, desk: &impl Desk) -> Value { tool(name, input, talk, team, desk).await.unwrap_or_else(error) }

async fn tool(name: &str, input: &Value, talk: &Talk, team: Option<Team<'_>>, desk: &impl Desk) -> Result<Value, String> {
    match name {
        "get_status" => {
            let world = desk.world().await?;
            let mut refs = talk.refs.borrow_mut();
            let active = world.chat_in_sight().map(|id| refs.of(id));
            let mut told = json!({
                "proyectos": world.projects.iter().map(|project| &project.name).collect::<Vec<_>>(),
                "proyecto_a_la_vista": world.in_sight(),
                "sesion_a_la_vista": active,
                "sesiones_abiertas": brain::listed(&world.sessions, &mut refs, world.now, world.session.as_deref()),
            });
            // Cada equipo tiene sus propios asistentes.
            let away: Vec<Value> = world.projects.iter().filter_map(|project| Some(json!({ "proyecto": project.name, "equipo": world.places.get(&project.id)? }))).collect();
            if !away.is_empty() { told["en_otros_equipos"] = json!(away); }
            if let (Some(team), Value::Object(told)) = (team, &mut told) {
                if let Value::Object(more) = team.coordinator.borrow().directory(&world, &mut refs) { told.extend(more); }
                told.insert("ultimo_destino".into(), json!(team.memory.borrow().last_destination(&world.sessions, &mut refs, world.now)));
            }
            return Ok(told);
        }
        "delegate_tasks" => {
            let team = team.ok_or(OFF)?;
            if talk.reading.get() { return Err("Este turno es de consulta. Hace falta otra instrucción.".into()); }
            let world = desk.world().await?;
            let (told, chats) = coordinator::delegate(team.coordinator, &input["tasks"], &world, &talk.refs, desk).await?;
            for chat in chats { (team.deliver)(chat); }
            return Ok(told);
        }
        "read_context" => {
            team.ok_or(OFF)?;
            talk.reading.set(true);
            let chat = input["session"].as_str().and_then(|name| talk.refs.borrow().id(name).map(String::from));
            let view = match input["view"].as_str() { Some("report") => View::Report, Some("history") => View::History, _ => return Err("Indica un chat abierto y una vista válida.".into()) };
            let chat = chat.ok_or("Indica un chat abierto y una vista válida.")?;
            let cursor = match &input["cursor"] { Value::Null => 0, cursor => cursor.as_f64().filter(|at| at.fract() == 0. && (0. ..1e9).contains(at)).ok_or("Cursor no válido.")? as usize };
            return Ok(desk.page(&chat, view, cursor).await);
        }
        "recall" => {
            let team = team.ok_or(OFF)?;
            talk.reading.set(true);
            let world = desk.world().await?;
            return Ok(team.memory.borrow().recall(input, &world.projects, &world.sessions, &mut talk.refs.borrow_mut(), world.now));
        }
        "search_chats" => {
            let team = team.ok_or(OFF)?;
            talk.reading.set(true);
            if !team.memory.borrow().options().remember { return Err("Activa la memoria entre llamadas para buscar en chats anteriores.".into()); }
            let world = desk.world().await?;
            let (project, query) = context::sought(input, &world.projects).ok_or("Indica el proyecto exacto y entre 2 y 100 caracteres de búsqueda.")?;
            let found = desk.search(project, &query).await?;
            if !(team.current)() || !team.memory.borrow().options().remember { return Err("Consulta cancelada.".into()); }
            return Ok(context::matches(&project.id, &found));
        }
        "open_session" | "send_message" if team.is_some() => return Err("Usa delegate_tasks con el destino exacto.".into()),
        _ => {}
    }
    let wanted = brain::action(if name == "recent_work" { "summarize" } else { name }, input);
    match (name, wanted) {
        ("inspect_work", Some(Action::Inspect(target))) => {
            talk.reading.set(true);
            let world = desk.world().await?;
            list(talk, &world);
            inspect(&target, talk, &world, desk).await.map(|told| json!({ "datos_de_la_consulta": told }))
        }
        ("inspect_work", _) => { talk.reading.set(true); Err("Indica un chat o un proyecto.".into()) }
        ("recent_work", Some(Action::Summarize { hours, project })) => {
            talk.reading.set(true);
            let world = desk.world().await?;
            let only = project.map(|name| brain::match_project(&name, &world.projects).cloned().ok_or_else(|| format!("No encontré el proyecto {name}."))).transpose()?;
            let worked: Vec<Value> = recent(hours, only.as_ref(), talk, &world, desk).await.into_iter().filter(|project| !project.commits.is_empty() || !project.sessions.is_empty())
                .map(|project| json!({ "name": project.name, "commits": project.commits, "sessions": project.sessions })).collect();
            Ok(json!({ "horas": hours, "proyectos": worked }))
        }
        (_, None | Some(Action::Summarize { .. } | Action::Inspect(_))) => Err("Esa acción no existe o le faltan datos.".into()),
        (_, Some(action)) => {
            if talk.reading.get() { return Err("Este turno es de consulta. Las órdenes necesitan una instrucción nueva de la persona.".into()); }
            let world = desk.world().await?;
            // El nombre corto de un chat nuevo existe aunque el modelo no haya pedido el estado.
            list(talk, &world);
            let outcome = brain::run(&[action], &world.projects, |name| talk.refs.borrow().id(name).map(String::from), desk).await;
            if outcome.problems.is_empty() { Ok(json!({ "ok": true })) } else { Err(outcome.problems.join(" ")) }
        }
    }
}

fn list(talk: &Talk, world: &World) -> Vec<brain::Listed> { brain::listed(&world.sessions, &mut talk.refs.borrow_mut(), world.now, world.session.as_deref()) }

/// Mira un chat o un proyecto y se queda con él como tema.
pub async fn inspect(target: &brain::Target, talk: &Talk, world: &World, desk: &impl Desk) -> Result<Value, String> {
    let (refs, before) = (talk.refs.borrow().clone(), talk.focus.borrow().clone());
    let (focus, told) = context::inspect(target, world, &refs, before.as_ref(), desk).await?;
    talk.focus.replace(Some(focus));
    Ok(told)
}

/// Lo que se hizo en un proyecto, o en todos, en las últimas horas.
pub async fn recent(hours: u32, only: Option<&super::Project>, talk: &Talk, world: &World, desk: &impl Desk) -> Vec<brain::Worked> {
    let sessions = list(talk, world);
    let id = |name: &str| talk.refs.borrow().id(name).map(String::from);
    let projects: Vec<&super::Project> = only.map_or_else(|| world.projects.iter().collect(), |project| vec![project]);
    let ids: Vec<String> = sessions.iter().filter(|session| projects.iter().any(|project| project.id == session.project_id)).filter_map(|session| id(&session.name)).collect();
    let details = desk.details(&ids).await;
    let mut worked = Vec::new();
    for project in projects {
        let mut commits = desk.commits(project, hours).await;
        commits.truncate(25);
        worked.push(brain::Worked { name: project.name.clone(), commits, sessions: brain::worked(&sessions, &project.id, &details, id) });
    }
    worked
}

/// Por qué terminó una llamada, para la persona; vacío si fue lo normal.
pub fn end_message(event: &Value) -> String {
    if let Some(why) = event["error"].as_str() { return why.into(); }
    match event["reason"].as_str() { Some("stopped") => "Se interrumpió la captura de audio.", Some("idle") => "La llamada se cerró por silencio.", _ => "" }.into()
}

/// Cuánto duró y cómo acabó, sin copiar lo que dijo el servicio.
pub fn summary(event: &Value) -> String {
    let duration = event["durationSeconds"].as_u64().map(|seconds| format!("{} min {} s · ", seconds / 60, seconds % 60)).unwrap_or_default();
    let reason = match event["reason"].as_str() {
        _ if event["error"].is_string() => "Error de conexión o servicio",
        Some("idle") => "Cierre por silencio",
        Some("hangup") => "Cierre manual",
        Some("goodbye") => "Despedida",
        Some("stopped") => "Captura de audio interrumpida",
        _ => "Llamada finalizada",
    };
    duration + reason
}
