//! Qué mensajes de la cola se entregan durante el turno. De `src/hooks/useTurnDelivery.ts`.
//!
//! Lo usa quien aloja el chat, no la sesión.
use std::collections::HashSet;
use std::sync::{Arc, Mutex, Weak};

use super::{deliver_during_turn, ChatQueue, QueuedDelivery, QueuedMessage};
use crate::backend::{BoxFuture, Failure};
use crate::chat::{ChatState, OutgoingImage, Tone};
use crate::launch::lock;
use crate::session::{ChatSession, Delivery, Outgoing};

/// Solo los mensajes que se encolaron aquí durante este turno pueden entrar en él. Al parar, al empezar
/// otro turno o al volver a abrir el chat, los que quedaran esperan en la cola: nunca se repite una entrega.
pub struct TurnDelivery {
    session: Weak<dyn ChatSession>,
    queue: Arc<ChatQueue>,
    turn: Mutex<Turn>,
}

#[derive(Default)]
struct Turn {
    /// El mensaje que abrió el turno en curso, que lo distingue de los demás.
    token: Option<String>,
    /// Cambia cuando la persona detiene el turno.
    generation: u64,
    pending: HashSet<String>,
    sending: Option<String>,
    busy: bool,
    closed: bool,
}

fn token(state: &ChatState) -> Option<String> {
    if state.pending_turns > 0 && state.interrupted_message_ids.is_empty() { state.pending_message_ids.first().cloned() } else { None }
}

impl From<QueuedMessage> for Outgoing {
    fn from(message: QueuedMessage) -> Self { Self { text: message.text, images: message.images, previews: message.previews, display: None } }
}

impl TurnDelivery {
    pub fn new(session: &Arc<dyn ChatSession>) -> Arc<Self> {
        Arc::new(Self { session: Arc::downgrade(session), queue: session.queue(), turn: Mutex::default() })
    }

    /// El mensaje que se está entregando.
    pub fn sending(&self) -> Option<String> { lock(&self.turn).sending.clone() }

    /// Guarda un mensaje en la cola. Con la entrega automática (`enabled`) y un turno en marcha, entrará en él
    /// en cuanto se pueda; si no, espera al siguiente.
    pub fn enqueue(self: &Arc<Self>, text: String, images: Vec<OutgoingImage>, previews: Vec<String>, enabled: bool) -> BoxFuture<Result<(), Failure>> {
        let delivery = enabled.then(|| if self.sync().is_some() { QueuedDelivery::Auto } else { QueuedDelivery::After });
        self.keep(text, images, previews, delivery)
    }

    /// Guarda un mensaje para el turno siguiente, aunque la entrega automática esté activada: lo eligió la persona.
    pub fn enqueue_after(self: &Arc<Self>, text: String, images: Vec<OutgoingImage>, previews: Vec<String>) -> BoxFuture<Result<(), Failure>> {
        self.keep(text, images, previews, Some(QueuedDelivery::After))
    }

    fn keep(self: &Arc<Self>, text: String, images: Vec<OutgoingImage>, previews: Vec<String>, delivery: Option<QueuedDelivery>) -> BoxFuture<Result<(), Failure>> {
        let message = self.queue.message(text, images, previews, delivery);
        let id = message.id.clone();
        if delivery == Some(QueuedDelivery::Auto) { lock(&self.turn).pending.insert(id.clone()); }
        let (this, saving) = (self.clone(), self.queue.enqueue(message));
        Box::pin(async move { saving.await.map(|_| ()).inspect_err(|_| { lock(&this.turn).pending.remove(&id); }) })
    }

    /// Hay que llamarla tras cada cambio de la sesión o de la cola. `busy` es que el chat está ocupado con otra
    /// operación (guardando la cola, traspasando…) y ahora no se entrega nada. Que la entrega automática se
    /// apague no retira lo que ya estaba pendiente de este turno.
    pub fn observe(self: &Arc<Self>, _enabled: bool, busy: bool) {
        lock(&self.turn).busy = busy;
        self.advance();
    }

    /// La persona detuvo el turno.
    pub fn stop(&self) {
        let mut turn = lock(&self.turn);
        turn.generation += 1;
        turn.pending.clear();
    }

    pub fn close(&self) {
        let mut turn = lock(&self.turn);
        turn.closed = true;
        turn.pending.clear();
    }

    /// El turno en curso. Si no es el último que se vio, lo que esperaba para aquel ya no entra en este.
    fn sync(&self) -> Option<String> {
        let current = self.session.upgrade().and_then(|session| session.read(token));
        let mut turn = lock(&self.turn);
        if turn.token != current {
            turn.token = current.clone();
            turn.pending.clear();
        }
        current
    }

    /// El siguiente mensaje que puede entrar en este turno, ya marcado como en camino.
    fn next(&self) -> Option<QueuedMessage> {
        if !self.queue.ready() { return None; }
        let mut turn = lock(&self.turn);
        if turn.closed || turn.busy || turn.sending.is_some() || turn.pending.is_empty() { return None; }
        let next = self.queue.inspect(|queue| {
            if !queue.outbox.is_empty() { return None; }
            queue.messages.iter().find(|message| turn.pending.contains(&message.id)).cloned()
        })?;
        turn.pending.remove(&next.id);
        turn.sending = Some(next.id.clone());
        Some(next)
    }

    /// Avisa una sola vez de lo que haya llegado a un asistente que lee la cola él mismo. Con un recibo a medias no: esos
    /// mensajes saldrán en la siguiente lectura.
    fn announce(self: &Arc<Self>, session: Arc<dyn ChatSession>, current_turn: String) {
        let generation = {
            let mut turn = lock(&self.turn);
            if turn.closed || turn.busy || !self.queue.ready() { return; }
            let waiting = self.queue.inspect(|queue| {
                let free = queue.outbox.is_empty() && queue.receipt.is_none();
                queue.messages.iter().filter(|message| free && turn.pending.contains(&message.id)).map(|message| message.id.clone()).collect::<Vec<_>>()
            });
            if waiting.is_empty() { return; }
            for id in &waiting { turn.pending.remove(id); }
            turn.generation
        };
        let (this, notified) = (self.clone(), session.clone().notify_inbox());
        tokio::spawn(async move {
            if notified.await.is_err() && this.is_current(&current_turn, generation) {
                session.notice(Tone::Info, "Tu indicación quedó guardada para el próximo turno.");
            }
        });
    }

    fn is_current(&self, turn: &str, generation: u64) -> bool {
        let same = self.session.upgrade().and_then(|session| session.read(token)).as_deref() == Some(turn);
        let state = lock(&self.turn);
        same && !state.closed && state.generation == generation
    }

    fn advance(self: &Arc<Self>) {
        let (Some(session), Some(current_turn)) = (self.session.upgrade(), self.sync()) else { return };
        if session.reads_inbox() { return self.announce(session, current_turn); }
        let Some(message) = self.next() else { return };
        let (this, generation) = (self.clone(), lock(&self.turn).generation);
        tokio::spawn(async move {
            let current = || this.is_current(&current_turn, generation);
            let steer = |message: QueuedMessage| { let steering = session.clone().steer(message.into()); async move { Ok(steering.await) } };
            match deliver_during_turn(&this.queue, &message, steer, current).await {
                Ok(Delivery::Defer) if current() => {
                    lock(&this.turn).pending.clear();
                    session.notice(Tone::Info, "La indicación se conserva para el próximo turno.");
                }
                Err(reason) if current() => session.notice(Tone::Warn, &reason.to_string()),
                _ => {}
            }
            lock(&this.turn).sending = None;
            // Los cambios de la cola llegaron mientras este seguía en camino: puede haber otro esperando.
            this.advance();
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use serde_json::json;
    use tokio::sync::{oneshot, watch};

    use super::*;
    use crate::chat::{ChatItem, QuestionChoice};
    use crate::launch::fake::settle;
    use crate::queue::tests::{message, Store};
    use crate::session::{Provider, SessionOptions};

    /// Un chat que apunta lo que se le indica en mitad de un turno y contesta lo que diga la prueba.
    struct Busy {
        state: Mutex<ChatState>,
        queue: Arc<ChatQueue>,
        steered: Mutex<Vec<String>>,
        answers: Mutex<VecDeque<oneshot::Receiver<Delivery>>>,
        /// Si lee la cola él mismo, lo que contesta cuando se le avisa, y cuántas veces se le avisó.
        inbox: Mutex<Option<Result<(), String>>>,
        announced: Mutex<usize>,
    }

    impl Busy {
        fn turn(&self, id: Option<&str>) {
            let mut state = lock(&self.state);
            state.pending_turns = usize::from(id.is_some());
            state.pending_message_ids = id.map(str::to_string).into_iter().collect();
        }
        /// La próxima indicación espera a que la prueba la resuelva.
        fn hold(&self) -> oneshot::Sender<Delivery> { let (done, wait) = oneshot::channel(); lock(&self.answers).push_back(wait); done }
        fn reply(&self, delivery: Delivery) { let _ = self.hold().send(delivery); }
        fn steered(&self) -> Vec<String> { lock(&self.steered).clone() }
        fn reads(&self, answer: Result<(), &str>) { *lock(&self.inbox) = Some(answer.map_err(str::to_string)); }
        fn announced(&self) -> usize { *lock(&self.announced) }
        fn notices(&self) -> Vec<(Tone, String)> {
            lock(&self.state).items.iter().filter_map(|item| if let ChatItem::Notice(notice) = item { Some((notice.tone, notice.text.clone())) } else { None }).collect()
        }
    }

    impl ChatSession for Busy {
        fn provider(&self) -> Provider { Provider::Codex }
        fn inspect(&self, look: &mut dyn FnMut(&ChatState)) { look(&lock(&self.state)) }
        fn changes(&self) -> watch::Receiver<u64> { watch::channel(0).1 }
        fn queue(&self) -> Arc<ChatQueue> { self.queue.clone() }
        fn configure(&self, _: &mut dyn FnMut(&mut SessionOptions)) {}
        fn show(self: Arc<Self>) {}
        fn start(self: Arc<Self>) -> BoxFuture<()> { Box::pin(async {}) }
        fn send(self: Arc<Self>, _: Outgoing) -> BoxFuture<bool> { Box::pin(async { true }) }
        fn steer(self: Arc<Self>, message: Outgoing) -> BoxFuture<Delivery> {
            lock(&self.steered).push(message.text);
            let answer = lock(&self.answers).pop_front();
            Box::pin(async move { match answer { Some(answer) => answer.await.unwrap(), None => Delivery::Accepted } })
        }
        fn reads_inbox(&self) -> bool { lock(&self.inbox).is_some() }
        fn notify_inbox(self: Arc<Self>) -> BoxFuture<Result<(), String>> {
            *lock(&self.announced) += 1;
            let answer = lock(&self.inbox).clone().unwrap();
            Box::pin(async { answer })
        }
        fn edit(self: Arc<Self>, _: String, _: Outgoing) -> BoxFuture<Result<(), String>> { Box::pin(async { Ok(()) }) }
        fn deliver_queued(self: Arc<Self>) -> BoxFuture<bool> { Box::pin(async { true }) }
        fn reset(self: Arc<Self>) {}
        fn refresh_skills(self: Arc<Self>) -> BoxFuture<Result<(), String>> { Box::pin(async { Ok(()) }) }
        fn notice(&self, tone: Tone, text: &str) { lock(&self.state).items.push(ChatItem::notice("n", tone, text)) }
        fn interrupt(self: Arc<Self>) {}
        fn answer(self: Arc<Self>, _: &str, _: bool, _: bool, _: Option<Vec<QuestionChoice>>) {}
        fn set_mode(self: Arc<Self>, _: &str) {}
        fn set_model(self: Arc<Self>, _: &str) {}
        fn set_effort(self: Arc<Self>, _: &str) {}
        fn set_fast(self: Arc<Self>, _: bool) {}
        fn close(self: Arc<Self>) {}
    }

    struct Desk { store: Store, chat: Arc<Busy>, delivery: Arc<TurnDelivery> }

    impl Desk {
        async fn new(waiting: &[QueuedMessage]) -> Self {
            let store = Store::new(waiting);
            let queue = store.queue();
            queue.load().await.unwrap();
            let chat = Arc::new(Busy { state: Mutex::new(ChatState::new(None, None, None, None)), queue, steered: Mutex::default(), answers: Mutex::default(),
                inbox: Mutex::default(), announced: Mutex::default() });
            chat.turn(Some("en-marcha"));
            let session: Arc<dyn ChatSession> = chat.clone();
            Self { store, chat, delivery: TurnDelivery::new(&session) }
        }
        async fn write(&self, text: &str) { self.delivery.enqueue(text.into(), Vec::new(), Vec::new(), true).await.unwrap(); }
        async fn look(&self) { self.delivery.observe(true, false); settle().await; }
        fn waiting(&self) -> Vec<String> { self.store.saved().messages.into_iter().map(|message| message.text).collect() }
    }

    #[tokio::test]
    async fn only_what_was_written_during_this_turn_enters_it() {
        let desk = Desk::new(&[message("antes")]).await;
        desk.write("corrige").await;
        desk.write("y prueba").await;
        desk.look().await;
        assert_eq!(desk.chat.steered(), ["corrige", "y prueba"], "uno detrás de otro, sin esperar otro cambio");
        assert_eq!((desk.waiting().len(), desk.store.saved().outbox.len(), desk.delivery.sending()), (1, 0, None));
        // Con la entrega automática apagada, o sin un turno en marcha, espera al siguiente.
        desk.delivery.enqueue("luego".into(), Vec::new(), Vec::new(), false).await.unwrap();
        desk.chat.turn(None);
        desk.write("después").await;
        desk.chat.turn(Some("otro"));
        desk.look().await;
        assert_eq!(desk.chat.steered().len(), 2);
        assert_eq!(json!(desk.store.saved().messages.iter().map(|message| message.delivery).collect::<Vec<_>>()), json!([null, null, "after"]));
    }

    #[tokio::test]
    async fn a_stop_another_turn_or_a_close_leave_the_rest_waiting() {
        for how in ["stop", "turn", "close"] {
            let desk = Desk::new(&[]).await;
            desk.write("corrige").await;
            match how { "stop" => desk.delivery.stop(), "turn" => desk.chat.turn(Some("otro")), _ => desk.delivery.close() }
            desk.look().await;
            assert_eq!((desk.chat.steered().len(), desk.waiting()), (0, vec!["corrige".to_string()]), "{how}");
        }
    }

    #[tokio::test]
    async fn nothing_enters_while_the_chat_is_busy_or_one_is_on_its_way() {
        let desk = Desk::new(&[]).await;
        let done = desk.chat.hold();
        desk.write("uno").await;
        desk.write("dos").await;
        desk.delivery.observe(true, true);
        settle().await;
        assert!(desk.chat.steered().is_empty(), "el chat está con otra operación");
        desk.look().await;
        desk.look().await;
        assert_eq!(desk.chat.steered(), ["uno"]);
        assert!(desk.delivery.sending().is_some());
        done.send(Delivery::Accepted).unwrap();
        settle().await;
        assert_eq!((desk.chat.steered(), desk.waiting().len()), (vec!["uno".to_string(), "dos".into()], 0));
    }

    #[tokio::test]
    async fn an_assistant_that_cannot_take_it_now_keeps_it_for_the_next_turn() {
        let desk = Desk::new(&[]).await;
        desk.chat.reply(Delivery::Defer);
        desk.write("uno").await;
        desk.write("dos").await;
        desk.look().await;
        assert_eq!((desk.chat.steered(), desk.waiting().len()), (vec!["uno".to_string()], 2));
        assert_eq!(desk.chat.notices(), [(Tone::Info, "La indicación se conserva para el próximo turno.".to_string())]);
    }

    #[tokio::test]
    async fn a_queue_that_fails_says_why() {
        let desk = Desk::new(&[]).await;
        desk.write("uno").await;
        desk.store.fail("claim_direct", "disco lleno");
        desk.look().await;
        assert!(desk.chat.steered().is_empty());
        let notices = desk.chat.notices();
        assert!(matches!(&notices[..], [(Tone::Warn, reason)] if reason.contains("disco lleno")), "{notices:?} {:?}", desk.store.calls());
    }

    #[tokio::test]
    async fn an_assistant_that_reads_the_queue_gets_one_signal_per_batch() {
        let desk = Desk::new(&[message("antes")]).await;
        desk.chat.reads(Ok(()));
        desk.look().await;
        assert_eq!(desk.chat.announced(), 0, "lo de otro turno no se avisa");
        desk.write("corrige").await;
        desk.write("y prueba").await;
        for _ in 0..2 { desk.look().await; }
        assert_eq!((desk.chat.announced(), desk.chat.steered().len(), desk.waiting().len()), (1, 0, 3), "los mensajes los lee él");
        // Con un recibo a medias espera a que se confirme.
        let receipt = desk.chat.queue.read(None).await.unwrap().receipt.unwrap();
        desk.write("y el correo").await;
        desk.look().await;
        assert_eq!(desk.chat.announced(), 1);
        desk.chat.queue.ack(&receipt.id, || true).await.unwrap();
        desk.look().await;
        assert_eq!((desk.chat.announced(), desk.chat.notices().len()), (2, 0));
    }

    #[tokio::test]
    async fn a_signal_that_fails_leaves_the_message_for_the_next_turn() {
        for stopped in [false, true] {
            let desk = Desk::new(&[]).await;
            desk.chat.reads(Err("El turno ya terminó."));
            desk.write("corrige").await;
            desk.delivery.observe(true, false);
            if stopped { desk.delivery.stop(); }
            settle().await;
            desk.look().await;
            let told = if stopped { vec![] } else { vec![(Tone::Info, "Tu indicación quedó guardada para el próximo turno.".to_string())] };
            assert_eq!((desk.chat.announced(), desk.waiting().len(), desk.chat.notices()), (1, 1, told), "no se vuelve a avisar en este turno");
        }
    }
}
