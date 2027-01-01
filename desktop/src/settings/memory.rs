//! Memoria. De `MemorySettings.tsx`. Se enciende y se apaga en el momento: no es de los ajustes que se guardan juntos.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use super::parts::{self, Name};
use crate::link;
use crate::look::Look;

pub struct Memory { on: Option<bool>, busy: bool, trouble: Option<SharedString> }

impl Memory {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut page = Self { on: None, busy: false, trouble: None };
        page.ask("memory_enabled", json!({}), None, cx);
        page
    }

    fn ask(&mut self, order: &str, args: Value, wanted: Option<bool>, cx: &mut Context<Self>) {
        (self.busy, self.trouble) = (true, None);
        let answer = link::run(order, args, cx);
        cx.spawn(async move |page, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into()));
            let _ = page.update(cx, |page, cx| {
                page.busy = false;
                match answer { Ok(value) => page.on = wanted.or(value.as_bool()), Err(why) => page.trouble = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

impl Render for Memory {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (page, idle) = (cx.entity(), self.busy || self.on.is_none());
        let name = Name::new("Memoria global y por proyecto").hint("Permite que los agentes guarden y consulten recuerdos. Los archivos se conservan al desactivarla.");
        let row = parts::toggle("memoria", name, self.on == Some(true), look, window, cx, move |on, _, cx| page.update(cx, |page, cx| if !page.busy && page.on.is_some() { page.ask("memory_set_enabled", json!({ "enabled": on }), Some(on), cx); }));
        parts::surface(look).child(row.when(idle, |row| row.opacity(0.55))).children(self.trouble.clone().map(|why| parts::trouble("memoria-fallo", why, look)))
    }
}
