//! Lo que comparten el navegador y el acceso remoto: un estado que se vuelve a leer mientras se ve la página, el código que caduca, los
//! pasos para usarlo y la lista de lo emparejado. De `ChromeBridgeSettings.tsx`, `RemoteSettings.tsx` y sus `.css`.
use std::cell::Cell;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::oneshot;

use super::parts::{self, action, input};
use crate::clock;
use crate::look::{icon, Look, MONO};
use crate::ui::{off, press, u, Kind, Pressable};

type Answer = oneshot::Receiver<Result<Value, String>>;

/// Un estado del servidor que cambia solo y al pedir algo. Las respuestas pueden llegar desordenadas: solo vale la de lo último que se
/// pidió.
pub struct Live<T> { asked: u64, taken: u64, pub value: Option<T>, pub trouble: Option<SharedString>, pub busy: bool }

impl<T> Default for Live<T> { fn default() -> Self { Self { asked: 0, taken: 0, value: None, trouble: None, busy: false } } }

impl<T: DeserializeOwned + 'static> Live<T> {
    fn take(&mut self, turn: u64, value: T) { if turn >= self.taken { (self.taken, self.value) = (turn, Some(value)); } }

    fn turn(&mut self) -> u64 { self.asked += 1; self.asked }

    /// Lo lee sin que se note. Un fallo solo importa si todavía no se sabe nada.
    pub fn read<P: 'static>(page: &mut P, of: fn(&mut P) -> &mut Self, answer: Answer, then: fn(&mut P, &mut Context<P>), cx: &mut Context<P>) {
        let turn = of(page).turn();
        cx.spawn(async move |page, cx| {
            let answer = heard(answer.await).and_then(told);
            let _ = page.update(cx, |page, cx| {
                match answer { Ok(value) => { of(page).take(turn, value); then(page, cx); } Err(why) => { let live = of(page); if live.value.is_none() { live.trouble = Some(why.into()); } } }
                cx.notify();
            });
        }).detach();
    }

    /// Pide un cambio y espera su respuesta. `then` recibe lo que contestó el servidor.
    pub fn act<P: 'static>(page: &mut P, of: fn(&mut P) -> &mut Self, answer: Answer, then: impl FnOnce(&mut P, Value, &mut Context<P>) + 'static, cx: &mut Context<P>) {
        let live = of(page);
        (live.busy, live.trouble) = (true, None);
        cx.spawn(async move |page, cx| {
            let answer = heard(answer.await);
            let _ = page.update(cx, |page, cx| {
                of(page).busy = false;
                match answer { Ok(value) => then(page, value, cx), Err(why) => of(page).trouble = Some(why.into()) }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Lo mismo cuando la respuesta es el estado nuevo.
    pub fn change<P: 'static>(page: &mut P, of: fn(&mut P) -> &mut Self, answer: Answer, then: fn(&mut P, &mut Context<P>), cx: &mut Context<P>) {
        let turn = of(page).turn();
        Self::act(page, of, answer, move |page, value, cx| match told(value) { Ok(value) => { of(page).take(turn, value); then(page, cx); } Err(why) => of(page).trouble = Some(why.into()) }, cx);
    }
}

fn heard(answer: Result<Result<Value, String>, oneshot::error::RecvError>) -> Result<Value, String> { answer.unwrap_or_else(|_| Err("Se perdió la conexión con el servidor.".into())) }
fn told<T: DeserializeOwned>(value: Value) -> Result<T, String> { serde_json::from_value(value).map_err(|error| error.to_string()) }

/// Llama a `run` cada segundo mientras viva lo que devuelve, con los segundos que lleva.
pub fn each_second<P: 'static>(cx: &mut Context<P>, run: fn(&mut P, u64, &mut Context<P>)) -> Task<()> {
    cx.spawn(async move |page, cx| for turn in 1.. {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        if page.update(cx, |page, cx| run(page, turn, cx)).is_err() { return; }
    })
}

/// Un código que se escribe en el otro lado y que caduca.
#[derive(Clone)]
pub struct Code { pub code: String, pub until: u64 }

impl Code {
    pub fn over(&self, now: u64) -> bool { self.until <= now }

    /// Lo que le queda, en minutos y segundos.
    fn left(&self, now: u64) -> String { let seconds = (self.until.saturating_sub(now) + 500) / 1000; format!("{}:{:02}", seconds / 60, seconds % 60) }

    /// El código en grande, los pasos y lo que le queda. `more` va a la izquierda, como el QR.
    pub fn panel(&self, steps: Vec<AnyElement>, more: Option<AnyElement>, look: Look, cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
        let (first, last) = self.code.split_at(self.code.char_indices().nth(3).map_or(self.code.len(), |(at, _)| at));
        // Las letras van separadas; el guion, pegado.
        let spread = |text: &str| div().flex().gap(u(3.6)).children(text.chars().map(|letter| letter.to_string()).collect::<Vec<_>>());
        div().flex().flex_wrap().items_start().gap(u(20.)).p(u(16.)).rounded(u(16.)).border_1().border_color(look.border).bg(look.sidebar).children(more)
            .child(div().flex_1().min_w(u(220.)).flex().flex_col().gap(u(12.)).child(self::steps(steps, look))
                .child(div().id("codigo-emparejar").role(Role::Status).aria_label(format!("Código {}", self.code)).flex().items_center().gap(u(6.)).font_family(MONO).font_weight(FontWeight::MEDIUM).text_size(u(26.)).line_height(relative(1.)).text_color(look.text)
                    .child(spread(first)).child(div().text_color(look.dim).child("–")).child(spread(last)))
                .child(div().flex().items_center().justify_between().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(format!("Caduca en {}", self.left(clock::now()))).child(action("cancelar-emparejado", None, "Cancelar", Kind::Ghost, look).font_family(crate::look::SANS).on_click(cancel))))
    }
}

/// Unos pasos numerados.
pub fn steps(steps: Vec<AnyElement>, look: Look) -> Div {
    div().flex().flex_col().gap(u(6.)).text_size(u(12.)).line_height(relative(1.5)).text_color(look.muted).children(steps.into_iter().enumerate().map(|(at, step)| div().flex().gap(u(10.)).child(div().flex_none().pt(px(1.)).font_family(MONO).text_size(u(11.)).text_color(look.dim).child(format!("{:02}", at + 1))).child(div().flex_1().min_w_0().child(step))))
}

/// La cabecera de un bloque: el icono, si lleva, el nombre con su explicación y cómo está.
#[allow(clippy::too_many_arguments)]
pub fn head(mark: Option<&'static str>, name: &'static str, info: Option<&'static str>, end: Option<AnyElement>, look: Look, window: &mut Window, cx: &mut App) -> Div {
    let (about, more) = parts::explain(&name.into(), info, look, window, cx);
    div().min_w_0().flex().flex_col().child(div().min_w_0().flex().flex_wrap().items_center().gap(u(12.)).children(mark.map(|mark| div().flex_none().size(u(40.)).flex().items_center().justify_center().rounded(u(12.)).bg(look.hover).text_color(look.accent_strong).child(icon(mark, 20.))))
        .child(div().flex_1().min_w_0().flex().items_center().gap(u(6.)).text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).child(div().min_w_0().child(name)).children(about)).children(end)).children(more)
}

/// Un interruptor de un bloque, más bajo que las filas de los ajustes. Se aplica al momento.
pub fn turn(id: &'static str, label: &'static str, name: impl IntoElement, on: bool, still: bool, look: Look) -> Pressable {
    off(press(id, label, look).role(Role::Switch).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }), still).w_full().min_h(u(36.)).gap(u(16.)).rounded(u(8.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM)
        .child(div().flex_1().min_w_0().child(name)).child(parts::switch(on, look))
}

/// Una nota de un bloque.
pub fn remark(text: impl Into<SharedString>, look: Look) -> Div { div().text_size(u(13.)).line_height(relative(1.5)).text_color(look.muted).child(text.into()) }

/// Algo emparejado: cómo se llama, si está conectado y cómo está.
pub struct Paired { pub id: String, pub name: String, pub on: bool, pub state: String }

pub fn paired(all: Vec<Paired>, still: bool, look: Look, unlink: impl Fn(String, &mut Window, &mut App) + Clone + 'static) -> Div {
    let last = all.len().saturating_sub(1);
    div().flex().flex_col().children(all.into_iter().enumerate().map(|(at, one)| {
        let (id, unlink) = (one.id.clone(), unlink.clone());
        div().flex().items_center().gap(u(12.)).min_h(u(40.)).when(at < last, |row| row.pb(px(3.)).mb(px(3.)).border_b_1().border_color(look.subtle))
            .child(div().flex_1().min_w_0().truncate().text_size(u(13.)).child(one.name.clone())).child(div().flex_none().font_family(MONO).text_size(u(11.)).when(one.on, |state| state.font_weight(FontWeight::MEDIUM)).text_color(if one.on { look.ok } else { look.dim }).child(one.state))
            .child(off(action(SharedString::from(format!("desvincular-{}", one.id)), None, "Desvincular", Kind::Ghost, look).aria_label(format!("Desvincular {}", one.name)), still).when(!still, |button| button.on_click(move |_, window, cx| unlink(id.clone(), window, cx))))
    }))
}

/// El campo del puerto. Lo escrito se aplica al salir del campo o con Intro; mientras no se escriba enseña el que hay.
///
/// `shown`: el último que se puso. Solo se pone otro cuando cambia, para no pisar lo que se está escribiendo.
pub struct Port { pub field: Entity<InputState>, typed: bool, shown: Cell<Option<u16>> }

impl Port {
    pub fn new<P: 'static>(window: &mut Window, cx: &mut Context<P>, of: fn(&mut P) -> &mut Self, apply: fn(&mut P, u16, &mut Context<P>)) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&field, window, move |page, field, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let text = field.read(cx).value();
                let clean: String = text.chars().filter(char::is_ascii_digit).take(5).collect();
                if clean != text.as_ref() { field.update(cx, |field, cx| field.set_value(clean, window, cx)); }
                of(page).typed = true;
                cx.notify();
            }
            InputEvent::Blur | InputEvent::PressEnter { .. } => if let Some(port) = of(page).leave(cx) { apply(page, port, cx); cx.notify(); },
            _ => {}
        }).detach();
        Self { field, typed: false, shown: Cell::new(None) }
    }

    /// El que hay escrito, si vale.
    fn read(&self, cx: &App) -> Option<u16> { self.field.read(cx).value().parse().ok().filter(|port| *port >= 1024) }

    /// Uno que no vale se queda escrito y marcado.
    fn leave(&mut self, cx: &App) -> Option<u16> { let port = self.read(cx).filter(|_| self.typed)?; self.typed = false; self.shown.set(None); Some(port) }

    pub fn show(&self, port: u16, label: &'static str, look: Look, window: &mut Window, cx: &mut App) -> Div {
        if !self.typed && self.shown.get() != Some(port) { self.shown.set(Some(port)); self.field.update(cx, |field, cx| field.set_value(port.to_string(), window, cx)); }
        div().flex_none().w(u(96.)).child(input(&self.field, label, true, self.read(cx).is_none(), look, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use serde_json::json;

    use super::*;

    #[derive(Default)]
    struct Page { live: Live<u32> }

    #[gpui_kit::test]
    async fn a_late_answer_does_not_undo_a_newer_one(cx: &mut TestAppContext) {
        let page = cx.new(|_| Page::default());
        let (old, first) = oneshot::channel();
        let (new, second) = oneshot::channel();
        page.update(cx, |page, cx| { Live::read(page, |page| &mut page.live, first, |_, _| {}, cx); Live::change(page, |page| &mut page.live, second, |_, _| {}, cx); });
        let _ = new.send(Ok(json!(2)));
        cx.run_until_parked();
        let _ = old.send(Ok(json!(1)));
        cx.run_until_parked();
        assert_eq!(page.read_with(cx, |page, _| (page.live.value, page.live.busy)), (Some(2), false));
        // Leer no borra el fallo de lo que se pidió, y si falla leyendo se sigue viendo lo de antes.
        let (bad, answer) = oneshot::channel();
        page.update(cx, |page, cx| Live::change(page, |page| &mut page.live, answer, |_, _| {}, cx));
        let _ = bad.send(Err("no".into()));
        cx.run_until_parked();
        let (cut, answer) = oneshot::channel();
        page.update(cx, |page, cx| Live::read(page, |page| &mut page.live, answer, |_, _| {}, cx));
        drop(cut);
        cx.run_until_parked();
        assert_eq!(page.read_with(cx, |page, _| (page.live.value, page.live.trouble.clone())), (Some(2), Some("no".into())));
    }

    #[gpui_kit::test]
    fn the_code_counts_down() {
        let code = Code { code: "123456".into(), until: 300_000 };
        assert_eq!([0, 1_000, 239_600, 299_900, 400_000].map(|now| code.left(now)), ["5:00", "4:59", "1:00", "0:00", "0:00"]);
        assert!(code.over(300_000) && !code.over(299_999));
    }
}
