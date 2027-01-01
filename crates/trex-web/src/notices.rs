//! Avisos con la app cerrada: el navegador da a este móvil una dirección y el equipo le manda ahí cada aviso, cifrado
//! (`crates/trex-core/src/push.rs`). Lo enseña `remote-sw.js`, que tiene que ser JavaScript: así lo piden los navegadores.
use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use js_sys::{Promise, Uint8Array, JSON};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Notification, NotificationPermission, PushSubscription, PushSubscriptionOptionsInit, ServiceWorkerRegistration};
use yew::prelude::*;

use crate::art;
use crate::client::{mailbox, Post};
use crate::page;
use crate::viewport::{is_apple_phone, is_installed};

const WORKER: &str = "/remote-sw.js";
/// La persona los apagó aquí: no se vuelven a activar solos aunque el sistema siga dando permiso.
const OFF: &str = "trex-remote-notices-off";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status { Checking, /** Aquí no se puede, y qué falta. */ Missing(&'static str), Off, On, /** La persona los bloqueó en el sistema. */ Blocked }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notices { pub status: Status, pub busy: bool, pub error: Option<String> }

/// Por qué no puede haber avisos en este navegador.
fn why_not(secure: bool, push: bool, apple: bool, installed: bool) -> Option<&'static str> {
    if !secure { return Some("Los avisos necesitan HTTPS. Con Tailscale, activa «Publicar con HTTPS» en el equipo y abre la dirección https."); }
    if push { return None; }
    Some(if apple && !installed { "En el iPhone, toca Compartir › Añadir a pantalla de inicio y abre trex desde ahí para activar los avisos." } else { "Este navegador no admite avisos con la app cerrada." })
}

impl Notices {
    pub fn new() -> Self {
        let window = page::window();
        let push = page::has(&page::navigator(), "serviceWorker") && page::has(&window, "PushManager") && page::has(&window, "Notification");
        let missing = why_not(window.is_secure_context(), push, is_apple_phone(), is_installed());
        Self { status: missing.map_or(Status::Checking, Status::Missing), busy: false, error: None }
    }
}

/// La suscripción de este móvil con la clave del equipo. La de un equipo anterior no le sirve.
async fn subscribe(key: &str) -> Result<PushSubscription, String> {
    let workers = page::navigator().service_worker();
    page::done(Ok(workers.register(WORKER))).await?;
    let worker: ServiceWorkerRegistration = page::done(workers.ready()).await?.unchecked_into();
    let push = worker.push_manager().map_err(page::reason)?;
    let known: Option<PushSubscription> = page::done(push.get_subscription()).await?.dyn_into().ok();
    if let Some(known) = known {
        let used = known.options().application_server_key().ok().flatten().map(|used| BASE64_URL_SAFE_NO_PAD.encode(Uint8Array::new(&used).to_vec()));
        if used.as_deref() == Some(key) { return Ok(known); }
        page::done(known.unsubscribe()).await?;
    }
    let options = PushSubscriptionOptionsInit::new();
    options.set_user_visible_only(true);
    options.set_application_server_key_opt_str(Some(key));
    Ok(page::done(push.subscribe_with_options(&options)).await?.unchecked_into())
}

fn told(subscription: &PushSubscription, greet: bool) -> Result<Post, String> {
    let json = subscription.to_json().map_err(page::reason)?;
    let text = JSON::stringify(&json).map_err(page::reason)?;
    Ok(Post::Start { subscription: serde_json::from_str(&String::from(text)).map_err(|error| error.to_string())?, greet })
}

/// Cómo están los avisos, al conectar con el equipo. `tell` va contando lo que se sabe.
pub async fn check(tell: Callback<Result<Status, String>>) {
    let mine = match mailbox(Post::Ask).await { Ok(mine) => mine, Err(error) => return tell.emit(Err(error)) };
    let allowed = Notification::permission();
    if allowed == NotificationPermission::Denied { return tell.emit(Ok(Status::Blocked)); }
    // Con el permiso ya dado en este navegador, un equipo que aún no tiene su dirección la recibe sin preguntar.
    if allowed != NotificationPermission::Granted || page::recall(OFF).is_some() { return tell.emit(Ok(Status::Off)); }
    // Solo se dice que están activados cuando el equipo tiene una dirección.
    if mine.endpoint.is_some() { tell.emit(Ok(Status::On)); }
    let renewed = async {
        // El navegador puede cambiar la dirección por su cuenta: se le dice la de ahora.
        let now = subscribe(&mine.key).await?;
        if mine.endpoint.as_deref() != Some(&now.endpoint()) { mailbox(told(&now, false)?).await?; }
        Ok::<_, String>(Status::On)
    };
    let renewed = renewed.await;
    if renewed.is_err() && mine.endpoint.is_none() { tell.emit(Ok(Status::Off)); }
    tell.emit(renewed);
}

/// Lo primero es preguntar: el sistema solo lo hace en respuesta a un toque.
pub fn ask() -> Result<Promise, JsValue> { Notification::request_permission() }

pub async fn start(asked: Result<Promise, JsValue>) -> Result<Status, String> {
    let answer = page::done(asked).await?.as_string().unwrap_or_default();
    if answer != "granted" { return Ok(if answer == "denied" { Status::Blocked } else { Status::Off }); }
    let key = mailbox(Post::Ask).await?.key;
    mailbox(told(&subscribe(&key).await?, true)?).await?;
    page::forget(OFF);
    Ok(Status::On)
}

pub async fn stop() -> Result<Status, String> {
    page::remember(OFF, "1");
    mailbox(Post::Stop).await?;
    let worker = page::done(Ok(page::navigator().service_worker().get_registration_with_document_url(WORKER))).await?;
    if let Ok(worker) = worker.dyn_into::<ServiceWorkerRegistration>() {
        let known = page::done(worker.push_manager().and_then(|push| push.get_subscription())).await?;
        if let Ok(known) = known.dyn_into::<PushSubscription>() { page::done(known.unsubscribe()).await?; }
    }
    Ok(Status::Off)
}

#[derive(Properties, PartialEq)]
pub struct CardProps { pub notices: Notices, pub start: Callback<MouseEvent>, pub stop: Callback<MouseEvent> }

/// Apagados hasta que la persona los pide en este móvil.
#[component]
pub fn Card(CardProps { notices, start, stop }: &CardProps) -> Html {
    let on = notices.status == Status::On;
    let text = match &notices.status {
        Status::Missing(why) => why,
        Status::Blocked => "Los avisos de trex están bloqueados en este móvil. Permítelos en los ajustes del sistema y vuelve aquí.",
        Status::Checking => if notices.error.is_some() { "No se pudo comprobar si están activados." } else { "Comprobando…" },
        Status::On => "Te avisa cuando una sesión te necesita, termina o falla, aunque la app esté cerrada.",
        Status::Off => "Recibe un aviso cuando una sesión te necesite, termine o falle, aunque la app esté cerrada.",
    };
    html! {
        <>
            <p class="r-note">{ text }</p>
            if matches!(notices.status, Status::On | Status::Off) {
                <button type="button" class="r-btn" disabled={notices.busy} onclick={if on { stop.clone() } else { start.clone() }}>
                    { if notices.busy { art::loader(14) } else if on { "Desactivar avisos".into() } else { "Activar avisos".into() } }
                </button>
            }
            if let Some(error) = &notices.error { <p class="r-note" role="alert">{ error }</p> }
        </>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_what_is_missing() {
        assert!(why_not(false, true, false, false).unwrap().contains("HTTPS"));
        assert_eq!(why_not(true, true, true, false), None);
        assert!(why_not(true, false, true, false).unwrap().contains("pantalla de inicio"));
        assert!(why_not(true, false, true, true).unwrap().contains("no admite"));
        assert!(why_not(true, false, false, false).unwrap().contains("no admite"));
    }
}
