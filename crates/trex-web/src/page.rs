//! Lo que la página le pide al navegador, sin que cada parte tenga que saber cómo.
use std::fmt::Display;

use js_sys::{Function, Promise, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Document, Element, HtmlElement, Navigator, Storage, Window};

pub fn window() -> Window { web_sys::window().expect("la página vive en una ventana") }

pub fn document() -> Document { window().document().expect("la ventana tiene un documento") }

pub fn root() -> HtmlElement { document().document_element().expect("el documento tiene raíz").unchecked_into() }

pub fn navigator() -> Navigator { window().navigator() }

pub fn first(selector: &str) -> Option<Element> { document().query_selector(selector).ok().flatten() }

/// La hora del móvil, en milisegundos desde 1970.
pub fn now() -> u64 { js_sys::Date::now() as u64 }

/// Un reloj que solo avanza, para medir cuánto tarda algo.
pub fn clock() -> f64 { window().performance().map_or(0., |clock| clock.now()) }

/// Lo que cuenta un fallo del navegador.
pub fn reason(error: JsValue) -> String {
    error.dyn_ref::<js_sys::Error>().map(|error| String::from(error.message())).or_else(|| error.as_string()).unwrap_or_else(|| format!("{error:?}"))
}

pub async fn done(promise: Result<Promise, JsValue>) -> Result<JsValue, String> {
    match promise { Ok(promise) => JsFuture::from(promise).await.map_err(reason), Err(error) => Err(reason(error)) }
}

/// Si el navegador tiene esa pieza.
pub fn has(place: &JsValue, name: &str) -> bool { Reflect::has(place, &name.into()).unwrap_or(false) }

pub fn is_true(place: &JsValue, name: &str) -> bool { Reflect::get(place, &name.into()).is_ok_and(|value| value == true) }

pub fn matches(query: &str) -> bool { window().match_media(query).ok().flatten().is_some_and(|query| query.matches()) }

// --- Lo que se recuerda en este navegador -------------------------------------------

/// Sin almacenamiento (una ventana privada, por ejemplo) no se recuerda nada y todo lo demás funciona.
fn storage() -> Option<Storage> { window().local_storage().ok().flatten() }

pub fn recall(key: &str) -> Option<String> { storage()?.get_item(key).ok().flatten() }

/// `false` si este navegador no deja guardar nada.
pub fn remember(key: &str, value: &str) -> bool { storage().is_some_and(|storage| storage.set_item(key, value).is_ok()) }

pub fn forget(key: &str) { if let Some(storage) = storage() { let _ = storage.remove_item(key); } }

// --- La dirección ------------------------------------------------------------------

/// El valor de `name` en `#name=valor&…`.
pub fn from_hash(hash: &str, name: &str) -> Option<String> {
    let value = hash.trim_start_matches('#').split(['&', '#']).find_map(|part| part.strip_prefix(name)?.strip_prefix('='))?;
    (!value.is_empty()).then(|| value.to_string())
}

/// Deja la dirección limpia: lo que traía era para una vez.
pub fn clean_address() {
    let page = window();
    if let Ok(history) = page.history() { let _ = history.replace_state_with_url(&JsValue::NULL, "", page.location().pathname().ok().as_deref()); }
}

// --- Medidas y estilo ---------------------------------------------------------------

pub fn set_style(element: &HtmlElement, name: &str, value: impl Display) { let _ = element.style().set_property(name, &value.to_string()); }

pub fn toggle_class(element: &Element, name: &str, on: bool) { let _ = element.class_list().toggle_with_force(name, on); }

/// Llama a `work` en el próximo dibujo de la pantalla.
pub fn next_frame(work: impl FnOnce() + 'static) {
    let work: Function = wasm_bindgen::closure::Closure::once_into_js(work).unchecked_into();
    let _ = window().request_animation_frame(&work);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_read_from_the_address() {
        assert_eq!(from_hash("#pair=AB12-CD", "pair").as_deref(), Some("AB12-CD"));
        assert_eq!(from_hash("#a=1&chat=x%20y", "chat").as_deref(), Some("x%20y"));
        assert_eq!([from_hash("", "pair"), from_hash("#pair=", "pair"), from_hash("#repair=AB12", "pair")], [None, None, None]);
    }
}
