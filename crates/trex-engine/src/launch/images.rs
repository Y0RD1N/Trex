//! Imágenes con la cuenta de Codex de la persona. De `src/imageGeneration.ts` y del permiso que da `src/images.ts`.
//!
//! Un chat las recibe en dos partes: el servidor de herramientas (`image_bridge`), que se conecta al arrancar el asistente,
//! y el permiso para usarlo (`ImageGrant`), que sigue a los ajustes y al modo del chat sin reiniciar nada.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{api, lock};
use crate::backend::{Backend, BoxFuture, Failure};
use crate::chat::{allows_all, ChatItem};
use crate::config::{LauncherProfile, Settings};
use crate::json::Fields;
use crate::session::{Provider, SessionOptions};

/// El servidor de imágenes de un chat. Su token viaja en el entorno del asistente (`TREX_IMAGES_TOKEN`), nunca en los argumentos.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ImageBridge { pub command: String, pub args: Vec<String>, pub token: String }

/// El servidor de este chat, o el aviso de por qué no hay: el chat arranca sin él.
pub async fn image_bridge(backend: &dyn Backend, session: &str) -> Result<ImageBridge, String> {
    api::call(backend, "images_mcp", json!({ "session": session })).await.map_err(|reason| format!("No se conectaron las imágenes. {reason}"))
}

/// Cuándo se pregunta antes de crear una imagen: la primera vez de cada chat o siempre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageConfirm { Session, Always }

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImagePreferences { pub enabled: bool, pub profile_id: String, pub agents: Vec<Provider>, pub confirm: ImageConfirm, pub limit: u8 }

pub const IMAGE_PROVIDERS: [Provider; 4] = [Provider::Codex, Provider::Claude, Provider::Antigravity, Provider::Trex];

/// Los ajustes guardados, con lo que falte o no valga en su valor de fábrica: apagadas y para todos los asistentes.
pub fn image_preferences(raw: Option<&Value>) -> ImagePreferences {
    let data = raw.unwrap_or(&Value::Null);
    let limit = data.field("limit").as_f64().filter(|limit| limit.fract() == 0.0 && (1.0..=4.0).contains(limit));
    ImagePreferences {
        enabled: data.field("enabled") == &Value::Bool(true),
        profile_id: data.text("profileId").into(),
        agents: IMAGE_PROVIDERS.into_iter().filter(|provider| data.get("agents").is_none_or(|agents| crate::json::list(agents).iter().any(|name| name == provider.name()))).collect(),
        confirm: if data.text("confirm") == "always" { ImageConfirm::Always } else { ImageConfirm::Session },
        limit: limit.map_or(1, |limit| limit as u8),
    }
}

/// La cuenta de Codex que las crea.
pub fn image_profile(settings: &Settings) -> Option<&LauncherProfile> {
    let id = image_preferences(settings.image_generation.as_ref()).profile_id;
    settings.profiles.iter().find(|profile| profile.provider == Provider::Codex && profile.id == id)
}

pub fn image_account(profile: &LauncherProfile) -> Value { json!({ "id": profile.id, "program": profile.command, "configDir": profile.config_dir }) }

pub fn images_allowed(settings: &Settings, provider: Provider, mode: Option<&str>) -> bool {
    let prefs = image_preferences(settings.image_generation.as_ref());
    prefs.enabled && prefs.agents.contains(&provider) && image_profile(settings).is_some() && !matches!(mode, Some("plan" | "read-only" | "readOnly" | "readonly" | "observe"))
}

/// Si el asistente arranca con el servidor de imágenes (`SessionOptions::images`). Codex tiene las suyas.
pub fn images_offered(settings: &Settings, provider: Provider, options: &SessionOptions) -> bool {
    provider != Provider::Codex && !options.planning_only && !options.peer_reply && images_allowed(settings, provider, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageAccess { Disabled, Confirm, Full }

/// El acceso total solo lo da el modo del chat: nunca es una preferencia guardada.
pub fn image_access(settings: &Settings, provider: Provider, mode: &str, blocked: bool) -> ImageAccess {
    if blocked || !images_allowed(settings, provider, Some(mode)) { ImageAccess::Disabled } else if allows_all(Some(mode)) { ImageAccess::Full } else { ImageAccess::Confirm }
}

/// El permiso de un chat para crear imágenes (`images_bind`). Al soltarlo se le retira y se cancela lo que estuviera en marcha.
pub struct ImageGrant {
    backend: Arc<dyn Backend>,
    session: String,
    /// Lo último que se pidió; nada si este chat nunca las tuvo.
    given: Mutex<Option<(Value, bool)>>,
}

impl ImageGrant {
    pub fn new(backend: Arc<dyn Backend>, session: &str) -> Self { Self { backend, session: session.into(), given: Mutex::default() } }

    /// Se llama al abrir el chat y cuando cambian sus ajustes o su modo (el efectivo, con el del asistente si nadie eligió).
    /// `locked`: el chat no admite mensajes. Si nada de esto cambió no pide nada, para no cortar una imagen en marcha.
    pub fn update(&self, settings: &Settings, provider: Provider, options: &SessionOptions, mode: &str, locked: bool) -> BoxFuture<Result<(), Failure>> {
        let access = image_access(settings, provider, mode, locked || options.planning_only || options.peer_reply);
        let profile = image_profile(settings).filter(|_| access != ImageAccess::Disabled);
        let scope = profile.map_or(Value::Null, |profile| {
            let prefs = image_preferences(settings.image_generation.as_ref());
            let mut scope = json!({ "cwd": options.cwd, "provider": provider, "profile": image_account(profile) });
            if let Some(home) = options.env.as_ref().and_then(|env| env.get("CODEX_HOME")) { scope["nativeHome"] = json!(home); }
            scope["limit"] = json!(prefs.limit);
            scope["confirm"] = json!(prefs.confirm);
            scope
        });
        let wanted = (scope, access == ImageAccess::Full);
        let mut given = lock(&self.given);
        if given.as_ref() == Some(&wanted) || (given.is_none() && wanted.0.is_null()) { return Box::pin(async { Ok(()) }); }
        let request = self.backend.call("images_bind", json!({ "session": self.session, "scope": wanted.0, "fullAccess": wanted.1 }));
        *given = Some(wanted);
        Box::pin(async move { request.await.map(|_| ()) })
    }
}

impl Drop for ImageGrant {
    fn drop(&mut self) {
        if lock(&self.given).is_some() { api::send(&*self.backend, "images_bind", json!({ "session": self.session, "scope": null, "release": true })); }
    }
}

// --- Dónde se ven ---------------------------------------------------------------

/// La foto de la biblioteca a la que apunta una ruta: su archivo se llama como ella.
pub fn library_photo_id(path: &str) -> Option<String> {
    let (id, extension) = path.rsplit(['\\', '/']).next()?.split_at_checked(64)?;
    (extension.eq_ignore_ascii_case(".png") && id.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| id.to_ascii_lowercase())
}

/// De un trabajo de `images_jobs`, lo que decide junto a qué mensaje va.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageJob { pub id: String, pub request_id: String }

/// El elemento que precede a cada trabajo (ninguno si el chat está vacío). El que pidió el asistente va bajo su herramienta; los
/// demás, tras lo último que había al aparecer: `spots` lo recuerda para que lo que llegue después quede debajo.
pub fn place_image_jobs(items: &[ChatItem], jobs: &[ImageJob], spots: &mut HashMap<String, String>) -> Vec<Option<usize>> {
    jobs.iter().map(|job| {
        let spot = spots.get(&job.id).map(String::as_str);
        let index = items.iter().position(|item| matches!(item, ChatItem::Tool(tool) if tool.name.ends_with("generate_image") && tool.input.field("requestId") == job.request_id.as_str()))
            .or_else(|| spot.filter(|spot| !spot.is_empty()).and_then(|spot| items.iter().position(|item| item.id() == spot)))
            // Sin llamada ni sitio conocido (se rehízo el historial) se queda donde va el chat. Un sitio vacío es que se pidió antes
            // del primer mensaje.
            .or_else(|| if spot == Some("") { None } else { items.len().checked_sub(1) });
        spots.insert(job.id.clone(), index.map(|index| items[index].id().to_string()).unwrap_or_default());
        index
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::fake::{settle, FakeBackend};
    use std::collections::BTreeMap;

    fn settings(images: Value) -> Settings {
        let profile = |id, provider| json!({ "id": id, "name": id, "provider": provider, "command": "codex", "configDir": "/home/yo/.codex-2" });
        serde_json::from_value(json!({ "imageGeneration": images, "profiles": [profile("p", "claude"), profile("p", "codex"), profile("otra", "codex")] })).unwrap()
    }
    fn items(list: Value) -> Vec<ChatItem> { serde_json::from_value(list).unwrap() }
    fn say(id: &str) -> Value { json!({ "kind": "text", "id": id, "messageId": id, "text": id, "final": true }) }
    fn tool(id: &str, name: &str, request: Option<&str>) -> Value {
        json!({ "kind": "tool", "id": id, "name": name, "input": request.map_or(json!({}), |request| json!({ "requestId": request })), "status": "done", "output": null, "patch": null })
    }
    fn job(id: &str, request: &str) -> ImageJob { ImageJob { id: id.into(), request_id: request.into() } }

    #[test]
    fn images_are_opt_in_account_specific_and_closed_to_planners() {
        assert_eq!(image_preferences(Some(&json!({ "profileId": "p", "limit": 500 }))),
            ImagePreferences { enabled: false, profile_id: "p".into(), agents: IMAGE_PROVIDERS.into(), confirm: ImageConfirm::Session, limit: 1 });
        assert!(!images_allowed(&settings(json!({ "profileId": "p" })), Provider::Claude, None));
        let on = settings(json!({ "enabled": true, "profileId": "p" }));
        for provider in Provider::ALL {
            assert!(images_allowed(&on, provider, None) && images_allowed(&on, provider, Some("default")));
            for mode in ["plan", "read-only", "readOnly", "readonly", "observe"] { assert!(!images_allowed(&on, provider, Some(mode))); }
        }
        assert!(!images_allowed(&settings(json!({ "enabled": true, "profileId": "p", "agents": ["trex"] })), Provider::Claude, None));
        assert!(!images_allowed(&settings(json!({ "enabled": true, "profileId": "borrada" })), Provider::Trex, None));
        let options = SessionOptions::default();
        assert!(images_offered(&on, Provider::Claude, &options) && !images_offered(&on, Provider::Codex, &options));
        for restricted in [SessionOptions { planning_only: true, ..options.clone() }, SessionOptions { peer_reply: true, ..options }] { assert!(!images_offered(&on, Provider::Claude, &restricted)); }
    }

    #[test]
    fn damaged_preferences_fall_back_one_by_one() {
        for raw in [None, Some(&Value::Null), Some(&json!([])), Some(&json!("x")), Some(&json!({ "enabled": "true", "profileId": 3, "limit": "2", "confirm": "full" }))] {
            let prefs = image_preferences(raw);
            assert_eq!((prefs.enabled, prefs.profile_id.as_str(), prefs.agents.len(), prefs.confirm, prefs.limit), (false, "", 4, ImageConfirm::Session, 1));
        }
        for (limit, expected) in [(json!(1), 1), (json!(4), 4), (json!(3.0), 3), (json!(2.5), 1), (json!(0), 1), (json!(5), 1), (json!(-1), 1)] {
            assert_eq!(image_preferences(Some(&json!({ "limit": limit }))).limit, expected);
        }
        for (agents, expected) in [(json!(null), vec![]), (json!("claude"), vec![]), (json!([]), vec![]), (json!(["trex", "otro", "codex"]), vec![Provider::Codex, Provider::Trex])] {
            assert_eq!(image_preferences(Some(&json!({ "agents": agents }))).agents, expected);
        }
    }

    #[test]
    fn only_full_chat_access_skips_the_confirmation() {
        for confirm in ["always", "session"] {
            let on = settings(json!({ "enabled": true, "profileId": "p", "confirm": confirm }));
            for provider in Provider::ALL {
                let full = if provider == Provider::Claude { "bypassPermissions" } else { "full" };
                assert_eq!((image_access(&on, provider, full, false), image_access(&on, provider, full, true)), (ImageAccess::Full, ImageAccess::Disabled));
                for mode in ["ask", "default", "auto", "acceptEdits", "unknown"] { assert_eq!(image_access(&on, provider, mode, false), ImageAccess::Confirm); }
                for mode in ["plan", "read-only", "readOnly", "observe"] { assert_eq!(image_access(&on, provider, mode, false), ImageAccess::Disabled); }
            }
        }
        assert_eq!(image_access(&settings(json!({ "enabled": true, "profileId": "p", "agents": [] })), Provider::Claude, "bypassPermissions", false), ImageAccess::Disabled);
    }

    #[tokio::test]
    async fn a_chat_without_its_image_server_only_leaves_a_warning() {
        let backend = FakeBackend::new(|_, args| if args["session"] == "t-1" { Ok(json!({ "command": "trex", "args": ["images-mcp"], "token": "secreto" })) } else { Err("puerto ocupado".into()) });
        assert_eq!(image_bridge(&*backend, "t-1").await.unwrap(), ImageBridge { command: "trex".into(), args: vec!["images-mcp".into()], token: "secreto".into() });
        assert_eq!(image_bridge(&*backend, "t-2").await.unwrap_err(), "No se conectaron las imágenes. puerto ocupado");
    }

    #[tokio::test]
    async fn the_permission_follows_the_settings_and_the_mode_of_the_chat() {
        let backend = FakeBackend::new(|_, _| Ok(Value::Null));
        let (off, on) = (settings(json!({ "profileId": "p" })), settings(json!({ "enabled": true, "profileId": "p", "limit": 2, "confirm": "always" })));
        let options = SessionOptions { cwd: "/srv/web".into(), env: Some(BTreeMap::from([("CODEX_HOME".into(), "/home/yo/.codex".into())])), ..SessionOptions::default() };
        let grant = ImageGrant::new(backend.clone(), "t-1");
        grant.update(&off, Provider::Codex, &options, "ask", false).await.unwrap();
        assert_eq!(backend.count("images_bind"), 0, "un chat que nunca las tuvo no pide nada");
        for (settings, mode, locked) in [(&on, "ask", false), (&on, "auto", false), (&on, "full", false), (&on, "plan", false), (&on, "full", true), (&off, "full", false)] {
            grant.update(settings, Provider::Codex, &options, mode, locked).await.unwrap();
        }
        let scope = json!({ "cwd": "/srv/web", "provider": "codex", "profile": { "id": "p", "program": "codex", "configDir": "/home/yo/.codex-2" }, "nativeHome": "/home/yo/.codex", "limit": 2, "confirm": "always" });
        let bind = |scope: &Value, full: bool| json!({ "session": "t-1", "scope": scope, "fullAccess": full });
        let calls = backend.args("images_bind");
        assert_eq!(calls, [bind(&scope, false), bind(&scope, true), bind(&Value::Null, false)]);
        assert_eq!(calls[0]["scope"].to_string(), scope.to_string());
        drop(grant);
        settle().await;
        assert_eq!(backend.args("images_bind")[3], json!({ "session": "t-1", "scope": null, "release": true }));
        let claude = ImageGrant::new(backend.clone(), "t-2");
        claude.update(&on, Provider::Claude, &SessionOptions { env: None, ..options }, "default", false).await.unwrap();
        assert_eq!(backend.args("images_bind")[4]["scope"].get("nativeHome"), None, "el núcleo no admite un null");
    }

    #[test]
    fn an_image_asked_by_the_assistant_stays_under_its_own_tool() {
        let jobs = [job("j1", "one"), job("j2", "two")];
        for name in ["mcp__trex_images__generate_image", "mcp_trex_images_generate_image", "trex_images/generate_image"] {
            let mut spots = HashMap::new();
            let mut thread = vec![say("a"), tool("t1", name, Some("one")), tool("t2", name, Some("two"))];
            assert_eq!(place_image_jobs(&items(json!(thread)), &jobs, &mut spots), [Some(1), Some(2)]);
            thread.extend([say("b"), tool("t3", "Bash", None), say("c")]);
            assert_eq!(place_image_jobs(&items(json!(thread)), &jobs, &mut spots), [Some(1), Some(2)]);
        }
        // La tarjeta puede llegar antes que los datos de la llamada: pasa a ella en cuanto se conoce.
        let mut spots = HashMap::new();
        assert_eq!(place_image_jobs(&items(json!([say("a"), tool("t", "generate_image", None), say("b")])), &jobs[..1], &mut spots), [Some(2)]);
        assert_eq!(place_image_jobs(&items(json!([say("a"), tool("t", "generate_image", Some("one")), say("b")])), &jobs[..1], &mut spots), [Some(1)]);
    }

    #[test]
    fn an_image_asked_from_outside_keeps_its_place() {
        let (mut spots, jobs) = (HashMap::new(), [job("j", "j"), job("k", "k")]);
        assert_eq!(place_image_jobs(&items(json!([say("a"), say("b")])), &jobs[..1], &mut spots), [Some(1)]);
        let later = items(json!([say("a"), say("b"), say("c"), say("d")]));
        assert_eq!(place_image_jobs(&later, &jobs, &mut spots), [Some(1), Some(3)]);
        let mut first = HashMap::new();
        assert_eq!(place_image_jobs(&[], &jobs[..1], &mut first), [None]);
        assert_eq!(place_image_jobs(&later, &jobs[..1], &mut first), [None], "se pidió antes del primer mensaje");
        // Se rehízo el historial con otros id: se coloca una vez y no sigue al chat.
        assert_eq!(place_image_jobs(&items(json!([say("x"), say("y")])), &jobs[..1], &mut spots), [Some(1)]);
        assert_eq!(place_image_jobs(&items(json!([say("x"), say("y"), say("z")])), &jobs[..1], &mut spots), [Some(1)]);
    }

    #[test]
    fn only_the_original_file_of_a_library_photo_identifies_it() {
        let id = "ab12".repeat(16);
        for path in [format!(r"C:\Users\Mi PC\images\library\k\{id}.png"), format!("/home/me/library/{id}.png"), format!("{}.PNG", id.to_uppercase())] {
            assert_eq!(library_photo_id(&path).as_ref(), Some(&id));
        }
        for path in [format!("/x/{id}.preview.png"), format!("/x/a{id}.png"), "/x/foto.png".into(), format!("/x/{id}.json"), format!("/x/{id}/foto.png"), String::new(), "ñ".repeat(40)] {
            assert_eq!(library_photo_id(&path), None, "{path}");
        }
    }
}
