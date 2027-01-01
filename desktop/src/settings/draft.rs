//! Los ajustes mientras se cambian: lo guardado, lo que hay puesto en la pantalla y si se puede guardar.
use gpui_kit::*;
use serde_json::{json, Map, Value};

use super::pages::Page;
use crate::home::Home;
use crate::shortcuts::{Shortcuts, PASTE};
use crate::{link, over};

/// Los de fábrica: el servidor solo guarda lo que alguien cambió alguna vez. De `DEFAULT_SETTINGS` en `src/api.ts`.
pub fn usual() -> Map<String, Value> {
    let Value::Object(all) = json!({
        "timeFormat": "24h", "desktopLive": false, "a11yFast": false, "a11yKeyboard": false, "a11yWindowCapture": false,
        "fontSize": 14, "fontFamily": "", "scrollback": 10000, "cursorBlink": true, "cursorStyle": "auto", "cursorWidth": 1, "copyOnSelect": false,
        "imagePastePreview": true, "desktopNotifications": true, "notifyWhenFocused": false, "confirmCloseTab": true, "restoreOnStart": true, "showGeneral": true,
        "closeToTray": true, "localServer": false, "theme": "#f06a8d", "appearance": "dark", "chatWelcome": "horizon", "colorScheme": "trex",
        "terminalRadius": 22, "terminalMargin": 12, "terminalBorder": true, "autoHideScrollbars": true, "motion": "system", "glass": false,
        "windowBackdrop": "solid", "materialTint": 60, "surfaceHue": 40, "surfaceTint": 100, "shell": "default", "autoRunClaude": true,
        "pasteShortcut": PASTE, "shortcuts": Shortcuts::default().value(),
    }) else { unreachable!() };
    all
}

/// Todos los ajustes del servidor, con los de fábrica donde no dice nada.
pub fn whole(home: &Home) -> Map<String, Value> {
    let mut all = usual();
    if let Value::Object(saved) = json!(home.settings) { all.extend(saved); }
    all
}

/// La carpeta del chat que se veía al abrir los Ajustes: la dice quien los abre. Sin ella, la del último chat que se movió.
pub struct Here(pub String);
impl Global for Here {}

/// Lo que está a la vista de una búsqueda: la página lo enmarca y se desplaza hasta él.
pub(super) struct Found { pub target: SharedString, pub reached: bool }

pub struct Draft {
    pub home: Entity<Home>,
    saved: Map<String, Value>,
    now: Map<String, Value>,
    faults: Vec<(Page, SharedString)>,
    busy: Option<SharedString>,
    pub(super) found: Option<Found>,
    pub(super) scroll: ScrollHandle,
}

impl Draft {
    pub fn new(home: Entity<Home>, cx: &mut Context<Self>) -> Self {
        cx.observe(&home, |draft, home, cx| { let fresh = whole(home.read(cx)); draft.refresh(fresh); cx.notify(); }).detach();
        let saved = whole(home.read(cx));
        Self { home, now: saved.clone(), saved, faults: Vec::new(), busy: None, found: None, scroll: ScrollHandle::new() }
    }

    /// Lo guardado cambió por otro lado: se toma, salvo lo que se está cambiando aquí.
    fn refresh(&mut self, fresh: Map<String, Value>) {
        for (name, value) in &fresh { if self.now.get(name) == self.saved.get(name) { self.now.insert(name.clone(), value.clone()); } }
        self.saved = fresh;
    }

    /// En qué proyecto se miran las cosas que dependen de uno; vacío si no hay ninguno.
    pub fn folder(&self, cx: &App) -> String {
        if let Some(here) = cx.try_global::<Here>() { return here.0.clone(); }
        let home = self.home.read(cx);
        home.chats.iter().max_by_key(|chat| chat.updated_at).map(|chat| home.folder(chat.id()).to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn all(&self) -> &Map<String, Value> { &self.now }
    pub fn get(&self, name: &str) -> &Value { self.now.get(name).unwrap_or(&Value::Null) }
    pub fn flag(&self, name: &str) -> bool { self.get(name).as_bool().unwrap_or(false) }
    pub fn number(&self, name: &str) -> f64 { self.get(name).as_f64().unwrap_or(0.) }
    pub fn text(&self, name: &str) -> &str { self.get(name).as_str().unwrap_or_default() }

    pub fn set(&mut self, name: &str, value: impl Into<Value>, cx: &mut Context<Self>) {
        let value = value.into();
        if self.now.get(name) == Some(&value) { return; }
        self.now.insert(name.into(), value);
        cx.notify();
    }

    /// Por qué no se puede guardar lo que hay en una página. `None` lo da por bueno.
    pub fn fault(&mut self, page: Page, why: Option<impl Into<SharedString>>, cx: &mut Context<Self>) {
        let why = why.map(Into::into);
        if self.faults.iter().find(|(of, _)| *of == page).map(|(_, why)| why) == why.as_ref() { return; }
        self.faults.retain(|(of, _)| *of != page);
        self.faults.extend(why.map(|why| (page, why)));
        cx.notify();
    }

    /// Algo se está guardando por su cuenta, como una conexión: hasta que acabe no se cierra ni se guarda lo demás.
    pub fn busy(&mut self, what: Option<impl Into<SharedString>>, cx: &mut Context<Self>) { self.busy = what.map(Into::into); cx.notify(); }

    pub(super) fn faulty(&self, page: Page) -> bool { self.faults.iter().any(|(of, _)| *of == page) }
    pub(super) fn trouble(&self) -> Option<&(Page, SharedString)> { self.faults.first() }
    pub(super) fn working(&self) -> Option<&SharedString> { self.busy.as_ref() }

    fn changes(&self) -> Map<String, Value> { self.now.iter().filter(|(name, value)| self.saved.get(*name) != Some(value)).map(|(name, value)| (name.clone(), value.clone())).collect() }
    pub fn dirty(&self) -> bool { self.now.iter().any(|(name, value)| self.saved.get(name) != Some(value)) }

    pub(super) fn discard(&mut self, cx: &mut Context<Self>) { self.now = self.saved.clone(); self.faults.clear(); cx.notify(); }

    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        let changes = self.changes();
        if changes.is_empty() || !self.faults.is_empty() || self.busy.is_some() { return; }
        self.busy = Some("Guardando…".into());
        let answer = link::ask("desk.settings", json!({ "changes": changes }), cx);
        cx.spawn(async move |draft, cx| {
            let answer = answer.await;
            let _ = draft.update(cx, |draft, cx| {
                draft.busy = None;
                match answer { Ok(Ok(_)) => draft.saved.extend(changes), Ok(Err(why)) => over::say(why, cx), Err(_) => over::say("No se pudieron guardar los ajustes: se perdió la conexión.", cx) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[gpui_kit::test]
    fn what_is_being_changed_survives_what_changes_elsewhere(cx: &mut TestAppContext) {
        let home = cx.new(|_| Home::default());
        let draft = cx.new(|cx| Draft::new(home.clone(), cx));
        draft.update(cx, |draft, cx| { draft.set("fontSize", 16, cx); assert!(draft.dirty()); });
        home.update(cx, |home, cx| { home.settings.rest.extend([("fontSize".into(), json!(18)), ("glass".into(), json!(true))]); cx.notify(); });
        draft.update(cx, |draft, cx| {
            assert_eq!((draft.number("fontSize"), draft.flag("glass")), (16., true));
            assert_eq!(json!(draft.changes()), json!({ "fontSize": 16 }));
            draft.fault(Page::Terminal, Some("Revisa el historial"), cx);
            assert_eq!(draft.trouble().map(|(page, _)| *page), Some(Page::Terminal));
            draft.discard(cx);
            assert_eq!((draft.number("fontSize"), draft.dirty(), draft.trouble().is_none()), (18., false, true));
        });
    }
}
