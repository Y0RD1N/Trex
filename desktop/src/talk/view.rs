//! Un chat abierto: su hilo, su compositor y su barra derecha.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chats::{Carried, Stage};

use super::child::Child;
use super::composer::{Composer, Told};
use super::hello::hello;
use super::media::Media;
use super::seat::{Back, Seat};
use super::side::{Side, BESIDE};
use super::studio::Studio;
use super::team::greeting;
use super::thread::{Thread, Wish, WIDTH};
use crate::chat::{Changed, Chat};
use crate::git::Repo;
use crate::home::{agent_name, Home};
use crate::look::{icon, Look};
use crate::nav::{self, Inside};
use crate::over;
use crate::ui::{button, off, shadow, u, Kind};

pub struct View {
    pub chat: Entity<Chat>,
    thread: Entity<Thread>,
    pub composer: Entity<Composer>,
    pub side: Entity<Side>,
    pub studio: Entity<Studio>,
    home: Entity<Home>,
    /// El subagente cuya conversación se ve en vez de la del principal, y dónde estaba el teclado.
    seat: Option<(Entity<Seat>, Option<FocusHandle>)>,
    /// Lo mismo, con uno que lanzó el asistente por su cuenta.
    child: Option<(Entity<Child>, Option<FocusHandle>)>,
    /// El que se eligió en la barra lateral o en el panel.
    inside: Option<Inside>,
    /// Lo último que dijo el grupo: cada cosa se cuenta una vez, y lo de antes de abrir el chat, ninguna.
    said: Option<u64>,
    /// Estaba trabajando la última vez que se miró.
    busy: bool,
}

fn folder(home: &Home, chat: &str) -> String { home.folder(chat).to_string_lossy().into_owned() }

/// Con qué nombre firma el asistente de un chat: el de su perfil.
fn author(home: &Home, chat: &Chat) -> SharedString {
    home.chat(&chat.id).and_then(|open| home.profile_of(open)).map_or_else(|| agent_name(chat.provider).into(), |profile| profile.name.clone().into())
}

impl View {
    pub fn new(chat: Entity<Chat>, home: Entity<Home>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (cwd, name) = { let (home, chat) = (home.read(cx), chat.read(cx)); (folder(home, &chat.id), author(home, chat)) };
        let thread = cx.new(|cx| Thread::new(chat.clone(), cwd, name, cx));
        let repo = cx.new(|cx| Repo::new(chat.clone(), home.clone(), window, cx));
        let side = cx.new(|cx| Side::new(chat.clone(), thread.clone(), repo.clone(), home.clone(), cx));
        cx.observe(&side, |_, _, cx| cx.notify()).detach();
        let composer = cx.new(|cx| Composer::new(chat.clone(), home.clone(), repo.clone(), window, cx));
        let studio = cx.new(|cx| Studio::new(chat.clone(), home.clone(), cx));
        studio.update(cx, |studio, _| studio.attach_to(&composer));
        thread.update(cx, |thread, cx| thread.draws(&studio, cx));
        composer.update(cx, |composer, cx| composer.draws(&studio, cx));
        cx.subscribe(&composer, |view, _, told: &Told, cx| view.thread.update(cx, |thread, cx| match told {
            Told::Sent => thread.follow(cx),
            Told::Editing(id) => thread.edit(id.clone(), cx),
        })).detach();
        cx.subscribe_in(&thread, window, |view, _, wish: &Wish, window, cx| match wish {
            Wish::Edit(id) => view.composer.update(cx, |composer, cx| composer.edit(id, window, cx)),
            Wish::Resend(id) => view.composer.update(cx, |composer, cx| composer.resend(id, window, cx)),
            Wish::Implement => view.composer.update(cx, |composer, cx| composer.implement(window, cx)),
            Wish::Draft(text) => view.composer.update(cx, |composer, cx| composer.append(text, window, cx)),
            // El botón pulsado desaparece con la tarjeta: sin esto, lo siguiente que se escriba se pierde.
            Wish::Answered => view.composer.update(cx, |composer, cx| composer.focus(window, cx)),
            Wish::Member(member) => { let chat = view.chat.read(cx).id.clone(); nav::look(Inside { chat, id: member.clone(), team: true }, cx); }
        }).detach();
        cx.subscribe(&chat, |view, chat, _: &Changed, cx| {
            // Al acabar puede existir ya un archivo que se nombró antes de crearlo.
            let busy = chat.read(cx).talk.working();
            if std::mem::replace(&mut view.busy, busy) && !busy { Media::of(cx).update(cx, |media, cx| { media.look_again(); cx.notify(); }); }
            let Some(crew) = chat.read(cx).crew() else { return };
            let said = crew.said().map_or(0, |said| said.id);
            if view.said.replace(said).is_some_and(|before| before != said) { if let Some(said) = crew.said() { over::say(said.text.clone(), cx); } }
        }).detach();
        cx.observe(&home, |view, home, cx| {
            let (cwd, size, name) = { let (home, chat) = (home.read(cx), view.chat.read(cx)); (folder(home, &chat.id), home.number("fontSize", 14.), author(home, chat)) };
            view.thread.update(cx, |thread, cx| thread.configure(cwd, size, name, cx));
        }).detach();
        Self { chat, thread, composer, side, studio, home, seat: None, child: None, inside: None, said: None, busy: false }
    }

    /// Lleva el hilo a lo que encontró la búsqueda. `None` si la conversación todavía se está cargando; `false` si no está en ella.
    pub fn jump(&mut self, found: &trex_protocol::Found, cx: &mut Context<Self>) -> Option<bool> {
        let (target, ready) = { let state = &self.chat.read(cx).talk.state; (crate::inbox::target(found, &state.items), state.process == trex_engine::chat::state::ProcessState::Ready) };
        if target.is_some_and(|target| self.thread.update(cx, |thread, cx| thread.reveal(&target, cx))) { return Some(true); }
        ready.then_some(false)
    }

    /// Enseña al subagente elegido, o vuelve al chat con `None`. Solo hace algo si cambió. A quien lo abrió con el teclado se le
    /// devuelve a su fila; con el ratón, a donde se escribe.
    pub fn look(&mut self, inside: Option<&Inside>, window: &mut Window, cx: &mut Context<Self>) {
        if self.inside.as_ref() == inside { return; }
        self.inside = inside.cloned();
        let was = self.child.take();
        match inside {
            Some(Inside { id, team: true, .. }) => { if let (Some((_, before)), None) = (was, &self.seat) { self.refocus(before, window, cx); } self.sit(id, window, cx); }
            Some(Inside { chat, id, .. }) => {
                let (cwd, size, title) = { let home = self.home.read(cx); (folder(home, chat), home.number("fontSize", 14.), home.chat(chat).map(|open| open.title.clone()).unwrap_or_default()) };
                let before = was.map(|(_, before)| before).or_else(|| self.seat.take().map(|(_, before)| before)).unwrap_or_else(|| window.focused(cx).filter(|_| window.last_input_was_keyboard()));
                let child = cx.new(|cx| Child::new(self.chat.clone(), id.clone(), title.into(), &cwd, size, cx));
                window.focus(&child.focus_handle(cx), cx);
                self.child = Some((child, before));
                self.side.update(cx, |side, cx| if side.narrow { side.open = None; cx.notify(); });
            }
            None => if let Some(before) = was.map(|(_, before)| before).or_else(|| self.seat.take().map(|(_, before)| before)) { self.refocus(before, window, cx); }
        }
        cx.notify();
    }

    /// El teclado vuelve donde estaba o, si no estaba en nada, a donde se escribe.
    fn refocus(&self, before: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        match before { Some(before) => window.focus(&before, cx), None => self.composer.update(cx, |composer, cx| composer.focus(window, cx)) }
    }

    /// Enseña la conversación de un subagente. Al volver, el teclado sigue donde estaba.
    fn sit(&mut self, member: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.seat.as_ref().is_some_and(|(seat, _)| seat.read(cx).member == member) { return; }
        let (cwd, size) = { let home = self.home.read(cx); (folder(home, &self.chat.read(cx).id), home.number("fontSize", 14.)) };
        let Some(seat) = Seat::open(self.chat.clone(), member, cwd, size, window, cx) else { return };
        cx.subscribe_in(&seat, window, |view, _, _: &Back, window, cx| {
            let Some((_, before)) = view.seat.take() else { return };
            view.refocus(before, window, cx);
            if view.inside.take().is_some() { cx.defer(nav::leave); }
            cx.notify();
        }).detach();
        let before = self.seat.take().map_or_else(|| window.focused(cx).filter(|_| window.last_input_was_keyboard()), |(_, before)| before);
        window.focus(&seat.focus_handle(cx), cx);
        self.seat = Some((seat, before));
        // Encima del hilo, el panel taparía lo que se acaba de abrir.
        self.side.update(cx, |side, cx| if side.narrow { side.open = None; cx.notify(); });
        cx.notify();
    }

    /// El contexto de otro chat, mientras no lo haya recibido este asistente.
    fn carriage(&self, Carried { label, stage, error }: Carried, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let working = self.chat.read(cx).talk.working();
        let text = error.clone().unwrap_or_else(|| match stage {
            Stage::Sending => "Entregando el contexto al asistente…",
            Stage::Review => "El contexto sigue disponible. Revisa el historial antes de volver a enviarlo.",
            Stage::Waiting | Stage::Failed => "Preparando al asistente para continuar el trabajo…",
        }.into());
        div().w_full().flex_none().flex().justify_center().px(u(20.)).pb(u(10.)).child(div().id("traspaso").role(if error.is_some() { Role::Alert } else { Role::Status }).aria_label(format!("Continuación de {label}. {text}"))
            .w_full().max_w(u(WIDTH)).flex().flex_col().items_start().gap(u(10.)).p(u(16.)).rounded(u(18.)).border_1().border_color(look.border).bg(look.surface).text_size(u(12.)).text_color(look.muted)
            .child(div().flex().items_center().gap(u(8.)).text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).text_color(look.text).child(icon("rotate", 16.).text_color(look.accent_strong)).child(format!("Continuación de {label}")))
            .child(div().line_height(relative(1.6)).child(text))
            .when(matches!(stage, Stage::Review | Stage::Failed), |card| card.child(off(button("entregar-contexto", if stage == Stage::Review { "Enviar contexto" } else { "Reintentar continuación" }, Kind::Plain, look), working)
                .when(!working, |button| button.on_click(cx.listener(|view, _, _, cx| view.chat.update(cx, |chat, cx| chat.act(json!({ "do": "carry" }), cx)))))))) 
    }
}

impl Render for View {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        // Con un archivo encima, todo el chat es el sitio donde soltarlo.
        let drop = div().absolute().inset_0().invisible().group_drag_over::<ExternalPaths>("chat", |drop| drop.visible()).p(u(12.)).child(div().size_full().flex().items_center().justify_center().rounded(u(22.)).border_2().border_dashed().border_color(look.accent).bg(look.accent.opacity(0.08))
            .child(div().flex().items_center().gap(u(8.)).px(u(16.)).py(u(10.)).rounded(u(14.)).bg(look.elevated).shadow(shadow(look)).font_weight(FontWeight::MEDIUM).child(icon("paperclip", 16.).text_color(look.accent_strong)).child("Suelta para adjuntar")));
        let (open, narrow, stage) = { let side = self.side.read(cx); (side.shown().is_some(), side.narrow, side.stage(cx)) };
        // El ancho se sabe al colocar el chat; si con él cambia el sitio del panel, se vuelve a dibujar.
        let side = self.side.clone();
        let measure = canvas(move |bounds, window, cx| {
            let room = f32::from(bounds.size.width) / f32::from(u(1.).to_pixels(window.rem_size()));
            if side.read(cx).room != room { cx.defer(move |cx| side.update(cx, |side, cx| { (side.narrow, side.room) = (room <= BESIDE, room); cx.notify(); })); }
        }, |_, _, _, _| {}).absolute().inset_0();
        let (empty, carried) = (self.thread.read(cx).empty(), self.chat.read(cx).carried.clone());
        let greets = empty.then(|| self.chat.read(cx).crew()).flatten();
        let body = match (&self.child, &self.seat) {
            (Some((child, _)), _) => div().flex_1().min_w_0().h_full().child(child.clone()),
            (None, Some((seat, _))) => div().flex_1().min_w_0().h_full().child(seat.clone()),
            (None, None) => div().flex_1().min_w_0().h_full().flex().flex_col()
                .child(match (greets, &carried) {
                    (Some(crew), _) => div().flex_1().min_h_0().child(greeting(&crew, look)),
                    // Todavía no hay nada que enseñar ni que preguntar: primero va el contexto.
                    (None, Some(_)) if empty => div().flex_1(),
                    (None, None) if empty => div().flex_1().min_h_0().child(hello(&self.home, &self.chat, look, window, cx)),
                    _ => div().flex_1().min_h_0().child(self.thread.clone()),
                })
                .children(carried.map(|carried| self.carriage(carried, look, cx))).child(self.composer.clone()),
        };
        let writes = self.seat.is_none() && self.child.is_none();
        div().id("chat").group("chat").relative().size_full().flex().when(writes, |chat| chat.on_drop(cx.listener(|view, files: &ExternalPaths, window, cx| view.composer.update(cx, |composer, cx| composer.attach(files.paths(), window, cx)))))
            .child(measure)
            // El navegador de pruebas ampliado, o en un chat estrecho, deja el hilo detrás.
            .when(!stage.is_some_and(|(_, alone)| alone), |chat| chat.child(body))
            .when(open, |chat| chat.child(if let Some((wide, alone)) = stage { div().h_full().map(|side| if narrow { side.flex_1().min_w_0().p(u(8.)) } else if alone { side.flex_1().min_w_0().pt(u(9.)).pb(u(12.)).px(u(12.)) } else { side.flex_none().w(u(wide + 12.)).pt(u(9.)).pb(u(12.)).pr(u(12.)) }) } else if narrow { div().absolute().top(u(10.)).left(u(12.)).right(u(12.)).h(relative(0.44)) } else { div().flex_none().h_full().pt(u(10.)).pb(u(14.)).pr(u(16.)) }.flex().flex_col().child(self.side.clone())))
            .when(writes, |chat| chat.child(drop))
    }
}
