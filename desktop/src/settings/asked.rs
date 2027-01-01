//! Algo que una página le pide al servidor y que tarda: lo último que se supo, si se está pidiendo y por qué falló. Solo vale la
//! respuesta a lo último que se pidió.
use gpui_kit::*;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::oneshot;

use crate::link;

pub struct Asked<T> { turn: u64, pub value: Option<T>, pub trouble: Option<SharedString>, pub busy: bool }

impl<T> Default for Asked<T> { fn default() -> Self { Self { turn: 0, value: None, trouble: None, busy: false } } }

impl<T: DeserializeOwned + 'static> Asked<T> {
    /// Olvida lo que se sabía, y lo que esté por llegar.
    pub fn forget(&mut self) { *self = Self { turn: self.turn + 1, ..Self::default() }; }

    /// Pide una de las órdenes del servidor. Mientras contesta se sigue viendo lo de antes.
    pub fn run<P: 'static>(page: &mut P, of: fn(&mut P) -> &mut Self, order: &str, args: Value, cx: &mut Context<P>) { let answer = link::run(order, args, cx); Self::wait(page, of, answer, |_, _| {}, cx); }

    /// Espera una respuesta y, si salió bien, hace algo más con la página.
    pub fn wait<P: 'static>(page: &mut P, of: fn(&mut P) -> &mut Self, answer: oneshot::Receiver<Result<Value, String>>, then: impl FnOnce(&mut P, &mut Context<P>) + 'static, cx: &mut Context<P>) {
        let asked = of(page);
        asked.turn += 1;
        (asked.busy, asked.trouble) = (true, None);
        let turn = asked.turn;
        cx.spawn(async move |page, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into())).and_then(|value| serde_json::from_value(value).map_err(|error| error.to_string()));
            let _ = page.update(cx, |page, cx| {
                let asked = of(page);
                if asked.turn != turn { return; }
                asked.busy = false;
                match answer { Ok(value) => { asked.value = Some(value); then(page, cx); } Err(why) => asked.trouble = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use serde_json::json;

    use super::*;

    #[derive(Default)]
    struct Page { asked: Asked<u32>, done: usize }

    #[gpui_kit::test]
    async fn only_the_last_answer_counts(cx: &mut TestAppContext) {
        let page = cx.new(|_| Page::default());
        let ask = |cx: &mut TestAppContext| { let (send, answer) = oneshot::channel(); page.update(cx, |page, cx| Asked::wait(page, |page| &mut page.asked, answer, |page, _| page.done += 1, cx)); send };
        let (old, new) = (ask(cx), ask(cx));
        let _ = old.send(Ok(json!(1)));
        cx.run_until_parked();
        assert!(page.read_with(cx, |page, _| page.asked.busy && page.asked.value.is_none()));
        let _ = new.send(Ok(json!(2)));
        cx.run_until_parked();
        assert_eq!(page.read_with(cx, |page, _| (page.asked.value, page.asked.busy, page.done)), (Some(2), false, 1));
        // Un fallo no borra lo que se sabía.
        let _ = ask(cx).send(Err("no".into()));
        cx.run_until_parked();
        assert_eq!(page.read_with(cx, |page, _| (page.asked.value, page.asked.trouble.clone(), page.done)), (Some(2), Some("no".into()), 1));
        // Una conexión cortada tampoco se queda esperando.
        drop(ask(cx));
        cx.run_until_parked();
        assert!(page.read_with(cx, |page, _| page.asked.trouble.is_some() && !page.asked.busy));
    }
}
