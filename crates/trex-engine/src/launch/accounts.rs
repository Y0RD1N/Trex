//! La cuota de una cuenta sin abrir un chat: arranca su asistente un momento, le pide el uso (lo mismo que `/usage`) y lo
//! cierra. No envía nada al modelo, así que no gasta tokens ni deja conversaciones. De `src/accountUsage.ts` y
//! `src/accountUsageStore.ts`.
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use super::{lock, Launcher};
use crate::chat::plan_usage::PlanUsage;
use crate::config::SessionLaunch;
use crate::json::stringify;
use crate::session::Provider;

const TIMEOUT: Duration = Duration::from_secs(30);
/// Una lectura vale este tiempo, también si falló: arrancar un asistente tarda segundos.
const FRESH: u64 = 5 * 60_000;

/// Lo último que se leyó de una cuenta, cuándo, y por qué falló el último intento. Si falla, lo anterior sigue valiendo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AccountReading {
    pub usage: Option<PlanUsage>,
    pub at: Option<u64>,
    pub error: Option<String>,
    /// El último intento, bien o mal.
    #[serde(skip)]
    checked: Option<u64>,
}
/// Una entrada por cuenta. Quien la lee la tiene cogida: los demás esperan esa lectura en vez de repetirla.
pub(super) type Accounts = HashMap<String, Arc<Mutex<AccountReading>>>;

impl Launcher {
    /// La cuota de la cuenta de un perfil; `None` si no la da. Si falla, vale lo último que se supo.
    pub async fn account_usage(&self, provider: Provider, launch: &SessionLaunch, cwd: &str) -> Option<PlanUsage> {
        self.account_reading(provider, launch, cwd, FRESH).await.usage
    }

    /// Lo mismo, con cuándo se leyó y por qué falló. Lo que se intentó hace menos de `within` ms no se repite; con 0 se lee siempre.
    pub async fn account_reading(&self, provider: Provider, launch: &SessionLaunch, cwd: &str, within: u64) -> AccountReading {
        // Con el mismo comando, los mismos argumentos y la misma configuración es la misma cuenta.
        let key = stringify(&(provider, &launch.command, &launch.args, &launch.shell, &launch.env));
        let account = lock(&self.accounts).entry(key).or_default().clone();
        let asked = self.backend.now();
        let mut reading = account.lock().await;
        // También vale la que terminó otro mientras se esperaba el turno.
        if reading.checked.is_some_and(|checked| checked > asked || asked - checked < within) { return reading.clone(); }
        let answer = tokio::time::timeout(TIMEOUT, self.read_usage(provider, launch, cwd)).await;
        let now = self.backend.now();
        match answer.unwrap_or_else(|_| Err(format!("{} tardó demasiado en responder.", super::profiles::provider_label(provider)))) {
            Ok(usage) => (reading.usage, reading.at, reading.error) = (usage, Some(now), None),
            #[cfg(any(feature = "claude", feature = "codex"))]
            Err(why) if why == super::profiles::catalog::CLOSED => reading.error = Some(format!("{} se cerró sin dar el uso.", super::profiles::provider_label(provider))),
            Err(why) => reading.error = Some(why),
        }
        reading.checked = Some(now);
        reading.clone()
    }

    async fn read_usage(&self, provider: Provider, launch: &SessionLaunch, cwd: &str) -> Result<Option<PlanUsage>, String> {
        match provider {
            #[cfg(feature = "claude")]
            Provider::Claude => claude(self.backend(), launch, cwd).await,
            #[cfg(feature = "codex")]
            Provider::Codex => codex(self.backend(), launch, cwd).await,
            #[cfg(feature = "antigravity")]
            Provider::Antigravity if launch.args.as_deref().is_none_or(|args| args.trim().is_empty()) => {
                let folder = launch.env.as_ref().and_then(|env| env.get(super::profiles::account_variable(provider))).map_or("", String::as_str);
                crate::antigravity::read_account_usage(self.backend(), launch.command.as_deref().unwrap_or("antigravity-acp"), folder, cwd).await
            }
            // Trex CLI no tiene cuota propia. Los demás, si este programa no los sabe dirigir.
            _ => { let _ = (launch, cwd); Ok(None) }
        }
    }
}

#[cfg(feature = "claude")]
async fn claude(backend: Arc<dyn crate::backend::Backend>, launch: &SessionLaunch, cwd: &str) -> Result<Option<PlanUsage>, String> {
    use super::profiles::catalog::Wire;
    use crate::json::Fields;

    /// Sin servidores de herramientas: no hacen falta para leer el uso y tardan en arrancar.
    const FLAGS: [&str; 7] = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--strict-mcp-config"];
    const REQUEST: &str = "trex-usage";

    let mut wire = Wire::open(backend, "usage", launch, cwd, launch.args.as_deref(), FLAGS.map(String::from).into()).await?;
    wire.write(crate::claude::protocol::control_line(REQUEST, &serde_json::json!({ "subtype": "get_usage" }))).await?;
    loop {
        let message = wire.next().await?;
        let response = message.field("response");
        if message.text("type") != "control_response" || response.text("request_id") != REQUEST { continue; }
        if response.text("subtype") == "success" { return Ok(crate::chat::plan_usage::parse_claude_usage(response.field("response"))); }
        return Err(Some(response.text("error")).filter(|why| !why.is_empty()).unwrap_or("Claude Code no dio el uso.").into());
    }
}

#[cfg(feature = "codex")]
async fn codex(backend: Arc<dyn crate::backend::Backend>, launch: &SessionLaunch, cwd: &str) -> Result<Option<PlanUsage>, String> {
    use super::profiles::catalog::{ask_codex, greet_codex, Wire};

    let flags = crate::codex::protocol::codex_launch(launch.args.as_deref()).or_else(|| crate::codex::protocol::codex_launch(None)).ok_or("Codex no se puede consultar.")?.flags;
    let mut wire = Wire::open(backend, "usage", launch, cwd, None, flags).await?;
    greet_codex(&mut wire).await?;
    let limits = ask_codex(&mut wire, 2, "account/rateLimits/read", serde_json::json!({})).await?;
    Ok(crate::chat::plan_usage::parse_codex_usage(&limits, None))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::fake::FakeBackend;
    use super::*;

    fn account(command: &str) -> SessionLaunch { SessionLaunch { command: Some(command.into()), shell: "bash".into(), ..SessionLaunch::default() } }

    #[tokio::test]
    async fn a_failed_reading_is_not_repeated_for_a_while() {
        let backend = FakeBackend::new(|command, _| if command == "agent_spawn" { Err("no está".into()) } else { Ok(json!(null)) });
        let launcher = Launcher::new(backend.clone());
        assert_eq!(launcher.account_usage(Provider::Trex, &account("trex-agent"), "/p").await, None, "Trex CLI no tiene cuota");
        let first = launcher.account_usage(Provider::Claude, &account("claude"), "/p").await;
        let started = backend.count("agent_spawn");
        assert_eq!((first, started), (None, usize::from(cfg!(feature = "claude"))));
        launcher.account_usage(Provider::Claude, &account("claude"), "/p").await;
        assert_eq!(backend.count("agent_spawn"), started);
        launcher.account_usage(Provider::Claude, &account("claude2"), "/p").await;
        assert_eq!(backend.count("agent_spawn"), started * 2, "otra cuenta se lee aparte");
        backend.advance(FRESH);
        launcher.account_usage(Provider::Claude, &account("claude"), "/p").await;
        assert_eq!(backend.count("agent_spawn"), started * 3);
    }

    #[cfg(feature = "claude")]
    #[tokio::test]
    async fn a_failure_is_told_and_keeps_what_was_known() {
        use super::super::fake::settle;
        use crate::backend::AgentEvent;

        let backend = FakeBackend::new(|_, _| Ok(json!(null)));
        let launcher = Launcher::new(backend.clone());
        let read = |within| { let launcher = launcher.clone(); tokio::spawn(async move { launcher.account_reading(Provider::Claude, &account("claude"), "/p", within).await }) };
        let answer = |body: serde_json::Value| AgentEvent::Line(json!({ "type": "control_response", "response": body }).to_string());
        let good = read(0);
        settle().await;
        backend.emit(answer(json!({ "request_id": "trex-usage", "subtype": "success", "response": { "rate_limits": { "five_hour": { "utilization": 40, "resets_at": null } } } })));
        let good = good.await.unwrap();
        assert_eq!((good.usage.as_ref().map(|usage| usage.windows.len()), good.error.clone(), good.at.is_some()), (Some(1), None, true));
        backend.advance(1_000);
        assert_eq!(read(2_000).await.unwrap(), good, "lo de hace un segundo vale");
        for (event, why) in [(answer(json!({ "request_id": "trex-usage", "subtype": "error", "error": "Inicia sesión." })), "Inicia sesión."), (AgentEvent::Exit(Some(1)), "Claude Code se cerró sin dar el uso.")] {
            backend.advance(1_000);
            let bad = read(0);
            settle().await;
            backend.emit(event);
            let bad = bad.await.unwrap();
            assert_eq!((bad.usage, bad.at, bad.error.as_deref()), (good.usage.clone(), good.at, Some(why)));
        }
    }

    #[cfg(all(feature = "claude", feature = "codex"))]
    #[tokio::test]
    async fn each_assistant_is_asked_for_its_usage_and_closed() {
        use super::super::fake::settle;
        use crate::backend::AgentEvent;

        let backend = FakeBackend::new(|_, _| Ok(json!(null)));
        let launcher = Launcher::new(backend.clone());
        // Dos equipos a la vez comparten la lectura.
        let read = |provider, command: &'static str| {
            let launcher = launcher.clone();
            tokio::spawn(async move { launcher.account_usage(provider, &account(command), "/p").await })
        };
        let both = [read(Provider::Claude, "claude"), read(Provider::Claude, "claude")];
        settle().await;
        let window = json!({ "utilization": 40, "resets_at": "2026-12-31T20:00:00Z" });
        backend.emit(AgentEvent::Line("ruido del shell".into()));
        backend.emit(AgentEvent::Line(json!({ "type": "control_response", "response": { "request_id": "trex-usage", "subtype": "success", "response": { "rate_limits": { "five_hour": window } } } }).to_string()));
        for reading in both { assert_eq!(reading.await.unwrap().map(|usage| usage.windows.len()), Some(1)); }
        settle().await;
        assert_eq!((backend.count("agent_spawn"), backend.count("agent_kill")), (1, 1));
        assert_eq!(backend.args("agent_spawn")[0]["flags"][6], "--strict-mcp-config");

        let codex = read(Provider::Codex, "codex");
        settle().await;
        backend.emit(AgentEvent::Line(json!({ "id": 1, "result": {} }).to_string()));
        settle().await;
        backend.emit(AgentEvent::Line(json!({ "id": 2, "result": { "rateLimits": { "primary": { "usedPercent": 12, "windowDurationMins": 300, "resetsAt": 1_800_000_000 } } } }).to_string()));
        assert_eq!(codex.await.unwrap().map(|usage| usage.windows[0].percent), Some(12.0));
        settle().await;
        assert_eq!(backend.count("agent_kill"), 2);
        let written: Vec<String> = backend.args("agent_write").iter().map(|write| write["line"].as_str().unwrap_or("").to_string()).collect();
        assert!(written[0].contains("get_usage") && written[3].contains("account/rateLimits/read"), "{written:?}");
    }
}
