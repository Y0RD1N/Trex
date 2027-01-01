//! Lo que asoma al acercar el puntero a un borde de la ventana y se esconde al alejarlo: la barra lateral plegada y la cabecera.
//! Se decide por dónde está el puntero, no por lo que hay debajo, así que un menú o algo que se mueve no la hacen parpadear. La
//! zona que la mantiene abierta es mayor que la que la abre. De `src/hooks/useHoverReveal.ts`.
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;

/// La franja que la abre, contada desde el borde: los primeros píxeles los usa el sistema para cambiar el tamaño de la ventana.
const STRIP: f32 = 16.;
/// Cuánto se puede salir el puntero sin que se cierre.
const SLACK: f32 = 10.;
/// Cada cuánto se vuelve a mirar si ya se puede esconder.
const AGAIN: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Edge { Left, Top }

pub struct Reveal {
    edge: Edge,
    /// Solo entonces se esconde sola. Apagado, no hace nada.
    on: bool,
    pub shown: bool,
    /// Lo que ocupa abierta.
    pub extent: Pixels,
    /// Desde dónde vale el borde: deja una esquina libre para la otra.
    from: Pixels,
    delays: (Duration, Duration),
    /// Abrir o cerrar, y la cuenta que lo hará.
    pending: Option<(bool, Task<()>)>,
    along: Pixels,
    /// Algo la mantiene abierta aunque el puntero no esté.
    hold: Rc<Hold>,
}

type Hold = dyn Fn(&Window, &App) -> bool;

impl Reveal {
    pub fn new(edge: Edge, from: f32, (open, close): (u64, u64), hold: impl Fn(&Window, &App) -> bool + 'static) -> Self {
        Self { edge, on: false, shown: false, extent: px(0.), from: px(from), delays: (Duration::from_millis(open), Duration::from_millis(close)), pending: None, along: Pixels::MAX, hold: Rc::new(hold) }
    }

    /// Al encenderlo se parte de escondida, o se enseña un momento para que se vea a dónde va.
    pub fn enable(&mut self, on: bool, intro: Option<Duration>, window: &Window, cx: &mut Context<Self>) {
        if self.on == on { return; }
        (self.on, self.pending, self.shown) = (on, None, on && intro.is_some());
        if let Some(intro) = intro.filter(|_| on) { self.count(false, intro, window, cx); }
        cx.notify();
    }

    /// La esconde ya, como después de elegir algo en ella.
    pub fn hide(&mut self, cx: &mut Context<Self>) { self.pending = None; if self.shown { self.shown = false; cx.notify(); } }

    /// El teclado llegó a ella.
    pub fn show(&mut self, cx: &mut Context<Self>) { if self.on { self.pending = None; if !self.shown { self.shown = true; cx.notify(); } } }

    fn inside(&self) -> bool { self.along <= self.extent.max(px(STRIP)) + px(SLACK) }

    fn count(&mut self, open: bool, wait: Duration, window: &Window, cx: &mut Context<Self>) {
        let handle = window.window_handle();
        self.pending = Some((open, cx.spawn(async move |this, cx| {
            let mut wait = wait;
            loop {
                cx.background_executor().timer(wait).await;
                let done = handle.update(cx, |_, window, cx| {
                    let Some(me) = this.upgrade() else { return true };
                    let held = !open && { let me = me.read(cx); me.inside() || (me.hold.clone())(window, cx) };
                    if held { return false; }
                    me.update(cx, |me, cx| { me.pending = None; me.shown = open; cx.notify(); });
                    true
                });
                if done.unwrap_or(true) { return; }
                wait = AGAIN;
            }
        })));
    }

    fn moved(&mut self, at: Point<Pixels>, pressed: bool, window: &Window, cx: &mut Context<Self>) {
        let across;
        (self.along, across) = match self.edge { Edge::Left => (at.x, at.y), Edge::Top => (at.y, at.x) };
        if !self.on { return; }
        let pending = self.pending.as_ref().map(|(open, _)| *open);
        if self.shown {
            if self.inside() { if pending == Some(false) { self.pending = None; } } else if pending != Some(false) { self.count(false, self.delays.1, window, cx); }
        } else if self.along <= px(STRIP) && across >= self.from && !pressed {
            if pending != Some(true) { self.count(true, self.delays.0, window, cx); }
        } else if pending == Some(true) { self.pending = None; }
    }

    fn left(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.along = Pixels::MAX;
        match (self.on && self.shown, self.pending.as_ref().map(|(open, _)| *open)) {
            (true, pending) if pending != Some(false) => self.count(false, self.delays.1, window, cx),
            (false, Some(true)) => self.pending = None,
            _ => {}
        }
    }
}

/// Sigue al puntero por toda la ventana. No se ve: se pone una vez donde esté lo que asoma.
pub fn watch(reveal: &Entity<Reveal>) -> impl IntoElement {
    let reveal = reveal.clone();
    canvas(|_, _, _| {}, move |_, _, window, _| {
        let moving = reveal.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| if phase == DispatchPhase::Capture { moving.update(cx, |reveal, cx| reveal.moved(event.position, event.pressed_button.is_some(), window, cx)); });
        window.on_mouse_event(move |_: &MouseExitEvent, phase, window, cx| if phase == DispatchPhase::Capture { reveal.update(cx, |reveal, cx| reveal.left(window, cx)); });
    }).absolute().size_0()
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use std::cell::Cell;

    use super::*;

    struct Blank;
    impl Render for Blank { fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement { div() } }

    #[gpui_kit::test]
    fn it_opens_at_the_edge_and_stays_until_the_pointer_goes_away(cx: &mut TestAppContext) {
        let held = Rc::new(Cell::new(false));
        let (_, cx) = cx.add_window_view(|_, _| Blank);
        let hold = held.clone();
        let reveal = cx.new(|_| Reveal::new(Edge::Left, 0., (70, 340), move |_, _| hold.get()));
        let to = |x: f32, pressed: bool, cx: &mut VisualTestContext| cx.update(|window, cx| reveal.update(cx, |reveal, cx| reveal.moved(point(px(x), px(200.)), pressed, window, cx)));
        let after = |ms: u64, cx: &mut VisualTestContext| { cx.executor().advance_clock(Duration::from_millis(ms)); cx.run_until_parked(); reveal.read_with(cx, |reveal, _| reveal.shown) };
        // Apagada no hace caso.
        to(2., false, cx);
        assert!(!after(500, cx));
        cx.update(|window, cx| reveal.update(cx, |reveal, cx| { reveal.extent = px(250.); reveal.enable(true, None, window, cx); }));
        // Un barrido rápido o con un botón pulsado no la abre.
        to(2., false, cx);
        to(300., false, cx);
        assert!(!after(500, cx));
        to(2., true, cx);
        assert!(!after(500, cx));
        to(2., false, cx);
        assert!(after(80, cx));
        // Dentro de ella no se cierra; fuera sí, salvo que algo la sujete.
        to(240., false, cx);
        assert!(after(1000, cx));
        held.set(true);
        to(400., false, cx);
        assert!(after(1000, cx));
        held.set(false);
        assert!(!after(500, cx));
    }
}
