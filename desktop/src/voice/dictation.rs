//! Quién dicta ahora y cómo va. De `src/dictationSession.ts` y `src/hooks/useDictation.ts`.
//!
//! Solo hay un micrófono: pasarlo de un chat a otro termina antes lo que se decía en el primero, y lo que llega tarde de un dictado ya
//! cerrado no toca a nadie. Cada cuadro de texto escucha los [`Told`] con su nombre.
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::*;
use serde::Deserialize;
use tokio::sync::oneshot;

/// Lo que se espera a que se abra el micrófono y a que se transcriba lo último.
const OPENING: Duration = Duration::from_secs(10);
const ENDING: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase { Starting, Listening, Finishing }

/// Lo que le llega al cuadro de texto `to`.
#[derive(Clone, Debug, PartialEq)]
pub struct Told { pub to: String, pub what: What }

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// Una frase, o lo que se entiende de ella mientras no está `done`.
    Words { segment: u64, text: String, done: bool },
    Ended(Option<String>),
}

/// Lo que cuenta el motor (`voice://dictation`).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Event { pub target: String, pub id: String, pub kind: String, pub segment: u64, pub text: String, pub error: Option<String> }

pub trait Motor {
    fn start(&self, target: &str, id: &str) -> Result<(), String>;
    /// Con `flush` se transcribe lo que falta. `false` si ese dictado ya no estaba.
    fn stop(&self, id: &str, flush: bool) -> bool;
}

struct Run { target: String, id: String, phase: Phase, next: u64, waiting: Vec<oneshot::Sender<bool>>, limit: Option<Task<()>> }

pub struct Dictation { motor: Rc<dyn Motor>, opening: Option<String>, current: Option<Run>, count: usize }

impl EventEmitter<Told> for Dictation {}

impl Dictation {
    pub fn new(motor: Rc<dyn Motor>) -> Self { Self { motor, opening: None, current: None, count: 0 } }

    /// Cómo va el dictado de un cuadro de texto, si es suyo.
    pub fn phase(&self, target: &str) -> Option<Phase> {
        if self.opening.as_deref() == Some(target) { return Some(Phase::Starting); }
        self.current.as_ref().filter(|run| run.target == target).map(|run| run.phase)
    }

    fn tell(to: String, what: What, cx: &mut Context<Self>) { cx.emit(Told { to, what }); }

    /// Empieza a dictar, o termina si ya se dictaba ahí.
    pub fn toggle(&mut self, target: &str, cx: &mut Context<Self>) {
        if self.phase(target).is_some() { self.stop(target, cx); return; }
        if let Some(other) = self.opening.replace(target.into()) { Self::tell(other, What::Ended(None), cx); }
        // Antes hay que oír el final de lo que se decía en otro chat.
        if self.current.is_some() { self.close(None, cx); } else { self.launch(cx); }
        cx.notify();
    }

    /// Termina de dictar. Contesta cuando todo lo dicho está escrito: `false` si se perdió algo.
    pub fn stop(&mut self, target: &str, cx: &mut Context<Self>) -> Option<oneshot::Receiver<bool>> {
        if let Some(target) = self.opening.take_if(|opening| opening == target) { Self::tell(target, What::Ended(None), cx); }
        cx.notify();
        if self.current.as_ref().is_none_or(|run| run.target != target) { return None; }
        let (done, ended) = oneshot::channel();
        self.close(Some(done), cx);
        Some(ended)
    }

    /// Lo deja sin esperar a lo que falte.
    pub fn cancel(&mut self, target: &str, cx: &mut Context<Self>) {
        self.opening.take_if(|opening| opening == target);
        if let Some(run) = self.current.as_ref().filter(|run| run.target == target) {
            self.motor.stop(&run.id, false);
            self.finish(false, None, cx);
        }
        cx.notify();
    }

    fn close(&mut self, done: Option<oneshot::Sender<bool>>, cx: &mut Context<Self>) {
        let Some(run) = &mut self.current else { return };
        run.waiting.extend(done);
        if run.phase == Phase::Finishing { return; }
        run.phase = Phase::Finishing;
        run.limit = Some(Self::limit(ENDING, run.id.clone(), "El dictado tardó demasiado en terminar. El texto visible se conservó.", cx));
        if !self.motor.stop(&run.id, true) { self.finish(false, Some("El motor de voz ya había cerrado el dictado.".into()), cx); }
    }

    fn limit(after: Duration, id: String, why: &'static str, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |dictation, cx| {
            cx.background_executor().timer(after).await;
            let _ = dictation.update(cx, |dictation, cx| if dictation.current.as_ref().is_some_and(|run| run.id == id) { dictation.motor.stop(&id, false); dictation.finish(false, Some(why.into()), cx); });
        })
    }

    fn launch(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.opening.take() else { return };
        self.count += 1;
        let id = format!("dictado-{}", self.count);
        let limit = Self::limit(OPENING, id.clone(), "El micrófono tardó demasiado en abrirse.", cx);
        self.current = Some(Run { target: target.clone(), id: id.clone(), phase: Phase::Starting, next: 0, waiting: Vec::new(), limit: Some(limit) });
        if let Err(why) = self.motor.start(&target, &id) { self.finish(false, Some(why), cx); }
    }

    fn finish(&mut self, fine: bool, why: Option<String>, cx: &mut Context<Self>) {
        let Some(run) = self.current.take() else { return };
        Self::tell(run.target, What::Ended(why), cx);
        // Lo último que se dijo llega antes que esto: los avisos salen en orden.
        cx.defer(move |_| for waiting in run.waiting { let _ = waiting.send(fine); });
        self.launch(cx);
        cx.notify();
    }

    pub fn hear(&mut self, event: Event, cx: &mut Context<Self>) {
        let Some(run) = self.current.as_mut().filter(|run| run.id == event.id && run.target == event.target) else { return };
        match event.kind.as_str() {
            "started" if run.phase == Phase::Starting => { (run.phase, run.limit) = (Phase::Listening, None); cx.notify(); }
            "ended" => self.finish(event.error.is_none(), event.error, cx),
            kind @ ("partial" | "final") if event.segment >= run.next => {
                let done = kind == "final";
                if done { run.next = event.segment + 1; } else if run.phase != Phase::Listening { return; }
                Self::tell(event.target, What::Words { segment: event.segment, text: event.text, done }, cx);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use core::prelude::v1::test;

    use super::*;

    #[derive(Default)]
    struct Fake { asked: RefCell<Vec<String>>, gone: Cell<bool>, broken: Cell<bool> }
    impl Motor for Fake {
        fn start(&self, target: &str, id: &str) -> Result<(), String> { self.asked.borrow_mut().push(format!("empieza {target} {id}")); if self.broken.get() { Err("No hay micrófono.".into()) } else { Ok(()) } }
        fn stop(&self, id: &str, flush: bool) -> bool { self.asked.borrow_mut().push(format!("termina {id} {flush}")); !self.gone.get() }
    }

    struct Stage { motor: Rc<Fake>, dictation: Entity<Dictation>, heard: Rc<RefCell<Vec<String>>>, _listening: Subscription }

    impl Stage {
        fn new(cx: &mut TestAppContext) -> Self {
            let (motor, heard) = (Rc::new(Fake::default()), Rc::new(RefCell::new(Vec::new())));
            let dictation = cx.new(|_| Dictation::new(motor.clone()));
            let list = heard.clone();
            let listening = cx.update(|cx| cx.subscribe(&dictation, move |_, told, _| list.borrow_mut().push(match &told.what {
                What::Words { text, done, .. } => format!("{}: {text}{}", told.to, if *done { "." } else { "…" }),
                What::Ended(why) => format!("{}: fin {}", told.to, why.as_deref().unwrap_or("bien")),
            })));
            Self { motor, dictation, heard, _listening: listening }
        }
        fn toggle(&self, target: &str, cx: &mut TestAppContext) { self.dictation.update(cx, |dictation, cx| dictation.toggle(target, cx)); cx.run_until_parked(); }
        fn stop(&self, target: &str, cx: &mut TestAppContext) -> Option<oneshot::Receiver<bool>> { let ended = self.dictation.update(cx, |dictation, cx| dictation.stop(target, cx)); cx.run_until_parked(); ended }
        fn says(&self, run: usize, target: &str, kind: &str, segment: u64, text: &str, cx: &mut TestAppContext) {
            let event = Event { target: target.into(), id: format!("dictado-{run}"), kind: kind.into(), segment, text: text.into(), error: (kind == "ended" && !text.is_empty()).then(|| text.into()) };
            self.dictation.update(cx, |dictation, cx| dictation.hear(event, cx));
            cx.run_until_parked();
        }
        fn phase(&self, target: &str, cx: &mut TestAppContext) -> Option<Phase> { self.dictation.read_with(cx, |dictation, _| dictation.phase(target)) }
        fn heard(&self) -> Vec<String> { std::mem::take(&mut self.heard.borrow_mut()) }
        fn asked(&self) -> Vec<String> { std::mem::take(&mut self.motor.asked.borrow_mut()) }
    }

    #[gpui_kit::test]
    fn ending_waits_for_the_last_words_and_ignores_the_late_ones(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.toggle("a", cx);
        assert_eq!(stage.phase("a", cx), Some(Phase::Starting));
        stage.says(1, "a", "started", 0, "", cx);
        stage.says(1, "a", "partial", 0, "abre", cx);
        let (mut first, mut again) = (stage.stop("a", cx).unwrap(), stage.stop("a", cx).unwrap());
        assert_eq!((stage.asked(), stage.phase("a", cx)), (vec!["empieza a dictado-1".into(), "termina dictado-1 true".into()], Some(Phase::Finishing)));
        stage.says(1, "a", "partial", 0, "tarde", cx);
        stage.says(1, "a", "final", 0, "abre el archivo", cx);
        stage.says(1, "a", "final", 0, "repetido", cx);
        assert!(first.try_recv().is_err());
        stage.says(1, "a", "ended", 0, "", cx);
        assert_eq!((first.try_recv(), again.try_recv()), (Ok(true), Ok(true)));
        assert_eq!(stage.heard(), ["a: abre…", "a: abre el archivo.", "a: fin bien"]);
        assert_eq!(stage.phase("a", cx), None);
    }

    #[gpui_kit::test]
    fn moving_the_microphone_ends_the_other_chat_first(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.toggle("a", cx);
        stage.says(1, "a", "started", 0, "", cx);
        stage.toggle("b", cx);
        assert_eq!((stage.asked(), stage.phase("b", cx)), (vec!["empieza a dictado-1".into(), "termina dictado-1 true".into()], Some(Phase::Starting)));
        stage.says(1, "a", "final", 0, "Solo en A", cx);
        stage.says(1, "a", "ended", 0, "", cx);
        assert_eq!(stage.asked(), ["empieza b dictado-2"]);
        stage.says(1, "a", "final", 1, "Algo viejo", cx);
        stage.says(2, "b", "started", 0, "", cx);
        stage.says(2, "b", "partial", 0, "Solo en B", cx);
        assert_eq!(stage.heard(), ["a: Solo en A.", "a: fin bien", "b: Solo en B…"]);
        stage.dictation.update(cx, |dictation, cx| dictation.cancel("b", cx));
        assert_eq!((stage.asked(), stage.phase("b", cx)), (vec!["termina dictado-2 false".into()], None));
    }

    #[gpui_kit::test]
    fn a_failure_ends_it_and_says_why(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.toggle("a", cx);
        let mut ended = stage.stop("a", cx).unwrap();
        stage.says(1, "a", "ended", 0, "Micrófono desconectado", cx);
        assert_eq!((ended.try_recv(), stage.heard()), (Ok(false), vec!["a: fin Micrófono desconectado".into()]));
        stage.motor.broken.set(true);
        stage.toggle("a", cx);
        assert_eq!((stage.phase("a", cx), stage.heard()), (None, vec!["a: fin No hay micrófono.".into()]));
        stage.motor.broken.set(false);
        stage.motor.gone.set(true);
        stage.toggle("a", cx);
        stage.stop("a", cx);
        assert_eq!(stage.heard(), ["a: fin El motor de voz ya había cerrado el dictado."]);
    }

    #[gpui_kit::test]
    fn nobody_waits_forever_for_the_microphone(cx: &mut TestAppContext) {
        let stage = Stage::new(cx);
        stage.toggle("a", cx);
        cx.executor().advance_clock(OPENING);
        cx.run_until_parked();
        assert_eq!((stage.phase("a", cx), stage.heard()), (None, vec!["a: fin El micrófono tardó demasiado en abrirse.".into()]));
        stage.toggle("a", cx);
        stage.says(2, "a", "started", 0, "", cx);
        cx.executor().advance_clock(OPENING);
        assert_eq!(stage.phase("a", cx), Some(Phase::Listening), "mientras se habla no hay límite");
        let mut ended = stage.stop("a", cx).unwrap();
        cx.executor().advance_clock(ENDING);
        cx.run_until_parked();
        assert_eq!(ended.try_recv(), Ok(false));
        assert!(stage.heard()[0].contains("tardó demasiado en terminar"));
    }
}
