//! Lo que se le pregunta a Antigravity sin ningún chat: sus conversaciones y el uso de la cuenta. De
//! `src/antigravityConnection.ts`. Cada consulta abre su propio proceso y lo cierra al acabar, también si se cancela.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::sync::Notify;

use super::connection::{Connection, Handler, Incoming, Problem};
use super::protocol::{acp_configs, acp_models, antigravity_tier, same_acp_cwd};
use super::usage::UsageReader;
use crate::backend::Backend;
use crate::chat::plan_usage::PlanUsage;
use crate::chat::ModelInfo;
use crate::config::Conversation;
use crate::json::{record, Fields, Json};
use crate::launch::lock;
use crate::launch::profiles::valid_acp_id;
use crate::session::Provider;
use crate::text::parse_date;

const MAX_PAGES: usize = 10;
const MAX_EARLY: usize = 64;
/// Lo que se espera a que el servidor diga qué comandos tiene.
const COMMANDS_LIMIT: Duration = Duration::from_secs(5);
const USAGE_LIMIT: Duration = Duration::from_secs(30);

/// Una conexión que se cierra al soltarla: así una consulta que se cancela no deja su proceso vivo.
struct Query(Arc<Connection>);

impl Query {
    /// `notified` recibe lo que cuenta cada sesión; a lo que pida el servidor se contesta que no se sabe hacer.
    async fn open(backend: Arc<dyn Backend>, command: &str, config_dir: &str, cwd: &str, notified: impl Fn(&str, &Json) + Send + Sync + 'static) -> Result<Self, Problem> {
        let query = Self(Connection::new(backend));
        let connection = Arc::downgrade(&query.0);
        let handler: Handler = Box::new(move |incoming| match incoming {
            Incoming::Notification { method: "session/update", params } => {
                let session = Some(params.text("sessionId")).filter(|session| valid_acp_id(session));
                if let Some((session, update)) = session.zip(params.record("update")) { notified(session, update); }
            }
            Incoming::Request { id, .. } => if let Some(connection) = connection.upgrade() { connection.reject(id); },
            _ => {}
        });
        query.0.open(command, config_dir, cwd, false, handler).await?;
        Ok(query)
    }
}

impl Drop for Query {
    // Sin Tokio no queda quien cierre nada: el programa ya se está apagando.
    fn drop(&mut self) { if tokio::runtime::Handle::try_current().is_ok() { drop(self.0.close()); } }
}

/// Las conversaciones de una carpeta, de la más reciente a la más antigua. `command` es el programa del perfil
/// (`antigravity-acp`) y `config_dir`, su carpeta de Gemini si no es la de siempre.
pub async fn list_conversations(backend: Arc<dyn Backend>, command: &str, config_dir: &str, cwd: &str) -> Result<Vec<Conversation>, String> {
    let query = Query::open(backend, command, config_dir, cwd, |_, _| {}).await.map_err(|problem| problem.to_string())?;
    let found = read_pages(&query.0, cwd).await;
    query.0.close().await;
    found.map_err(|problem| problem.to_string())
}

async fn read_pages(connection: &Arc<Connection>, cwd: &str) -> Result<Vec<Conversation>, Problem> {
    if !connection.capabilities().field("sessionCapabilities").field("list").is_object() { return Err("Este componente no permite consultar conversaciones.".into()); }
    let (mut found, mut cursors): (Vec<Conversation>, Vec<String>) = (Vec::new(), Vec::new());
    loop {
        let mut params = json!({ "cwd": cwd });
        if let Some(cursor) = cursors.last() { params["cursor"] = json!(cursor); }
        let page = connection.call("session/list", params).await?;
        let rows = page.field("sessions").as_array().ok_or("Antigravity devolvió una lista de conversaciones no válida.")?;
        for row in rows.iter().filter_map(record) {
            let id = row.text("sessionId");
            let same_folder = row.field("cwd").as_str().is_some_and(|folder| same_acp_cwd(folder, cwd));
            if !valid_acp_id(id) || !same_folder || found.iter().any(|known| known.id == id) { continue; }
            let title = Some(row.text("title")).filter(|title| !title.is_empty()).unwrap_or("Conversación de Antigravity");
            let updated_at = parse_date(row.text("updatedAt")).map_or(0.0, |at| at as f64);
            found.push(Conversation { id: id.into(), provider: Provider::Antigravity, title: title.into(), cwd: cwd.into(), updated_at });
        }
        let next = page.text("nextCursor");
        if next.is_empty() { break; }
        if cursors.len() >= MAX_PAGES || cursors.iter().any(|known| known == next) { return Err("Antigravity devolvió una paginación no válida.".into()); }
        cursors.push(next.into());
    }
    found.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at));
    Ok(found)
}

/// Los modelos que ofrece la cuenta. Llegan al preparar una sesión: no se le envía nada al modelo.
pub async fn list_models(backend: Arc<dyn Backend>, command: &str, config_dir: &str, cwd: &str) -> Result<Vec<ModelInfo>, String> {
    let query = Query::open(backend, command, config_dir, cwd, |_, _| {}).await.map_err(|problem| problem.to_string())?;
    let prepared = query.0.call("session/new", json!({ "cwd": cwd, "mcpServers": [] })).await;
    query.0.close().await;
    let prepared = prepared.map_err(|_| "Abre un chat de Antigravity y conecta tu cuenta para consultar sus modelos.")?;
    Ok(acp_models(&acp_configs(prepared.field("configOptions")), prepared.field("models")))
}

/// Lo que se sabe de la sesión que se abre solo para preguntar.
#[derive(Default)]
struct Probe { session: Option<String>, early: Vec<(String, Json)>, reader: UsageReader }

/// Las cuotas de la cuenta, con el comando `/usage` del propio Antigravity. Nada si su versión no lo anuncia. Nunca empieza un
/// turno del modelo.
pub async fn read_account_usage(backend: Arc<dyn Backend>, command: &str, config_dir: &str, cwd: &str) -> Result<Option<PlanUsage>, String> {
    let (probe, commands) = (Arc::new(Mutex::new(Probe::default())), Arc::new(Notify::new()));
    let (seen, announced) = (probe.clone(), commands.clone());
    let notified = move |session: &str, update: &Json| {
        let mut probe = lock(&seen);
        match &probe.session {
            None => if probe.early.len() < MAX_EARLY { probe.early.push((session.into(), update.clone())); },
            Some(known) if known == session => {
                probe.reader.observe(session, update);
                if update.text("sessionUpdate") == "available_commands_update" { announced.notify_one(); }
            }
            Some(_) => {}
        }
    };
    let query = Query::open(backend, command, config_dir, cwd, notified).await.map_err(|problem| problem.to_string())?;
    let usage = ask_usage(&query.0, cwd, &probe, &commands).await;
    query.0.close().await;
    usage.map_err(|problem| problem.to_string())
}

async fn ask_usage(connection: &Arc<Connection>, cwd: &str, probe: &Mutex<Probe>, commands: &Notify) -> Result<Option<PlanUsage>, Problem> {
    let (session, tier, supported) = {
        let answer = connection.ask("session/new", json!({ "cwd": cwd, "mcpServers": [] })).wait().await;
        let result = answer.result?;
        let session = result.text("sessionId").to_string();
        if !valid_acp_id(&session) { return Err("Antigravity no identificó la sesión de consulta.".into()); }
        let mut probe = lock(probe);
        probe.session = Some(session.clone());
        for (known, update) in std::mem::take(&mut probe.early) { if known == session { probe.reader.observe(&session, &update); } }
        (session, antigravity_tier(&result), probe.reader.supported())
    };
    if !supported { let _ = tokio::time::timeout(COMMANDS_LIMIT, commands.notified()).await; }
    let command: Value = {
        let mut probe = lock(probe);
        if !probe.reader.supported() { return Ok(None); }
        probe.reader.begin(&session)
    };
    let answer = connection.issue("session/prompt", command, Some(USAGE_LIMIT)).0.wait().await;
    let report = lock(probe).reader.finish(&answer.result?, tier.as_deref())?;
    Ok(report.plan)
}
