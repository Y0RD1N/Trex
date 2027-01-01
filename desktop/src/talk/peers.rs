//! Las otras sesiones que trabajan en el proyecto: qué hace cada una y qué tiene reservado. Las reservas solo avisan y caducan
//! solas; aquí se puede soltar cualquiera.
use std::collections::HashSet;
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::coordination::{peers_of, reservation_groups, ClaimKind, PeerBoard, PeerClaim, PeerSession, WAKE_LIMIT};
use trex_engine::Provider;

use crate::chat::Chat;
use crate::clock::now;
use crate::git::{answer, Repo};
use crate::home::emblem;
use crate::look::{icon, Look, MONO};
use crate::ui::{button, chevron, icon_button, off, press, scratch, u, Kind, Pressable};

/// Cada cuánto se vuelve a mirar quién más está.
const BEAT: Duration = Duration::from_secs(5);
/// A partir de esta longitud, lo que hace una sesión se pliega a dos líneas.
const LONG: usize = 96;

/// Cerró la ayuda desde dentro.
pub struct Helped;

pub struct Peers {
    chat: Entity<Chat>,
    repo: Entity<Repo>,
    board: Option<PeerBoard>,
    pub help: bool,
    /// Los plegables abiertos.
    open: HashSet<SharedString>,
    releasing: Option<String>,
    trouble: Option<SharedString>,
    asked: u64,
    followed: bool,
}

impl EventEmitter<Helped> for Peers {}

fn left(claim: &PeerClaim, now: u64) -> String {
    match claim.expires.saturating_sub(now).div_ceil(60_000) { 0 => "Caducada".into(), 1 => "1 min restante".into(), minutes => format!("{minutes} min restantes") }
}

fn reserved(claims: &[PeerClaim]) -> String {
    let kind = match (claims[0].kind, claims.len()) { (ClaimKind::Resource, 1) => "recurso reservado", (ClaimKind::Resource, _) => "recursos reservados", (ClaimKind::Path, 1) => "archivo reservado", (ClaimKind::Path, _) => "archivos reservados" };
    format!("{} {kind}", claims.len())
}

/// La carpeta de un archivo, que se lee más apagada, y su nombre.
fn halves(claim: &PeerClaim) -> (&str, &str) {
    if claim.kind == ClaimKind::Path { claim.name.split_at(claim.name.rfind(['/', '\\']).map_or(0, |at| at + 1)) } else { ("", &claim.name) }
}

impl Peers {
    pub fn new(chat: Entity<Chat>, repo: Entity<Repo>, cx: &mut Context<Self>) -> Self {
        // Al volver a un chat se mira enseguida, sin esperar al siguiente repaso.
        cx.observe(&chat, |peers, chat, cx| {
            let followed = chat.read(cx).followed();
            if std::mem::replace(&mut peers.followed, followed) != followed && followed { peers.read(cx); }
        }).detach();
        cx.spawn(async move |peers, cx| loop {
            cx.background_executor().timer(BEAT).await;
            if peers.update(cx, |peers: &mut Peers, cx| if peers.followed { peers.read(cx); }).is_err() { return; }
        }).detach();
        let followed = chat.read(cx).followed();
        let mut peers = Self { chat, repo, board: None, help: false, open: HashSet::new(), releasing: None, trouble: None, asked: 0, followed };
        if followed { peers.read(cx); }
        peers
    }

    pub fn others(&self, cx: &App) -> Vec<PeerSession> { peers_of(self.board.as_ref(), &self.chat.read(cx).id) }

    /// Sin presencias propias es solo una lectura: las de los chats las mantiene el servidor.
    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.repo.read(cx).project(cx) else { return };
        self.asked += 1;
        let (asked, read) = (self.asked, crate::link::run("coordination_sync", json!({ "project": project, "sessions": [] }), cx));
        cx.spawn(async move |peers, cx| {
            let Ok(board) = answer::<PeerBoard>(read).await else { return };
            // Los minutos que quedan también cambian: se vuelve a pintar aunque el registro sea el mismo.
            let _ = peers.update(cx, |peers, cx| if peers.asked == asked && (peers.board.as_ref() != Some(&board) || !board.claims.is_empty()) { peers.board = Some(board); cx.notify(); });
        }).detach();
    }

    fn release(&mut self, claim: String, cx: &mut Context<Self>) {
        let Some(project) = self.repo.read(cx).project(cx) else { return };
        let done = crate::link::run("coordination_release", json!({ "project": project, "claim": claim }), cx);
        (self.releasing, self.trouble) = (Some(claim), None);
        cx.notify();
        cx.spawn(async move |peers, cx| {
            let done = answer::<serde_json::Value>(done).await;
            let _ = peers.update(cx, |peers, cx| {
                peers.releasing = None;
                match done { Ok(_) => peers.read(cx), Err(why) => peers.trouble = Some(format!("No se pudo liberar la reserva: {why}").into()) }
                cx.notify();
            });
        }).detach();
    }

    /// La cabecera de un plegable. Lo que lleva dentro va en medio; la flecha, al final.
    fn fold(&self, key: SharedString, label: impl Into<SharedString>, look: Look, cx: &mut Context<Self>) -> (bool, Pressable) {
        let open = self.open.contains(&key);
        (open, press(key.clone(), label, look).aria_expanded(open).w_full().gap(u(6.)).min_h(u(32.)).rounded(u(8.)).hover(move |row| row.bg(look.hover))
            .on_click(cx.listener(move |peers, _, _, cx| { if !peers.open.remove(&key) { peers.open.insert(key.clone()); } cx.notify(); })))
    }

    fn claims(&self, claims: &[PeerClaim], look: Look, cx: &mut Context<Self>) -> Vec<Div> {
        let now = now();
        reservation_groups(claims).into_iter().map(|batch| {
            let (first, name, left) = (batch[0].clone(), reserved(&batch), left(&batch[0], now));
            let (open, head) = self.fold(format!("reserva-{}", first.id).into(), format!("{name} · {left}"), look, cx);
            div().mt(u(4.)).flex().flex_col().text_size(u(12.))
                .child(head.py(u(4.)).font_weight(FontWeight::MEDIUM).child(icon("shield", 14.).text_color(look.dim)).child(div().min_w_0().child(name))
                    .child(div().ml_auto().text_size(u(11.)).font_weight(FontWeight::NORMAL).text_color(look.muted).child(left)).child(chevron(open, 12., look.dim)))
                .when(open, |group| group.when(!first.reason.is_empty(), |group| group.child(div().my(u(4.)).text_color(look.muted).child(first.reason.clone())))
                    .child(div().my(u(4.)).flex().flex_col().children(batch.iter().enumerate().map(|(at, claim)| {
                        let ((folder, file), leaving, busy) = (halves(claim), self.releasing.as_ref() == Some(&claim.id), self.releasing.is_some());
                        let text = StyledText::new(format!("{folder}{file}")).with_highlights([(0..folder.len(), HighlightStyle { color: Some(look.muted), ..Default::default() })]);
                        let id = claim.id.clone();
                        div().flex().items_center().gap(u(8.)).py(u(4.)).when(at > 0, |row| row.border_t_1().border_color(look.subtle))
                            .child(div().flex_1().min_w_0().font_family(MONO).text_size(u(11.)).line_height(relative(1.6)).child(text))
                            .child(off(button(SharedString::from(format!("liberar-{id}")), if leaving { "Liberando…" } else { "Liberar" }, Kind::Ghost, look), busy).aria_label(format!("Liberar la reserva de {} ({})", claim.name, claim.holder))
                                .flex_none().min_h(u(28.)).px(u(10.)).py(u(4.)).text_size(u(12.)).text_color(look.accent_strong).when(!busy, |button| button.on_click(cx.listener(move |peers, _, _, cx| peers.release(id.clone(), cx)))))
                    }))))
        }).collect()
    }

    fn peer(&self, at: usize, peer: &PeerSession, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (agent, topic) = peer.label.split_once(" · ").unwrap_or((&peer.label, ""));
        let task = peer.task.as_deref().map(str::trim).filter(|task| !task.is_empty() && *task != topic).map(|task| {
            let text = div().text_size(u(12.)).text_color(look.muted);
            if task.chars().count() <= LONG && !task.contains('\n') { return text.my(u(4.)).child(task.to_string()); }
            let (open, head) = self.fold(format!("tarea-de-{}", peer.id).into(), task.to_string(), look, cx);
            text.my(u(4.)).child(head.items_center().child(div().flex_1().min_w_0().when(!open, |text| text.line_clamp(2).text_ellipsis()).child(task.to_string())).child(chevron(open, 12., look.dim)))
        });
        let mark = Provider::ALL.into_iter().find(|provider| provider.name() == peer.agent).map(|provider| icon(emblem(provider), 16.));
        let mine: Vec<PeerClaim> = self.board.iter().flat_map(|board| &board.claims).filter(|claim| claim.session == peer.id).cloned().collect();
        div().py(u(12.)).flex().flex_col().when(at > 0, |row| row.border_t_1().border_color(look.subtle))
            .child(div().flex().items_center().gap(u(8.)).children(mark).child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(agent.to_string()))
                .child(div().ml_auto().flex_none().flex().items_center().gap(u(4.)).text_size(u(11.)).text_color(if peer.working { look.accent_strong } else { look.dim })
                    .when(peer.working, |state| state.child(scratch(SharedString::from(format!("trabaja-{}", peer.id)), 11., look.accent_strong, window, cx))).child(if peer.working { "Trabajando" } else { "En espera" })))
            .when(!topic.is_empty(), |row| row.child(div().mt(u(6.)).child(topic.to_string()))).children(task).children(self.claims(&mine, look, cx))
    }
}

/// La ayuda: tres frases con su icono.
fn hint(look: Look, cx: &mut Context<Peers>) -> Div {
    let line = move |mark, text: String| div().flex().items_center().gap(u(9.)).py(u(4.)).text_color(look.muted).child(icon(mark, 14.).text_color(look.accent_strong)).child(div().min_w_0().child(text));
    div().flex_none().mx(u(12.)).mt(u(4.)).mb(u(8.)).px(u(12.)).py(u(9.)).rounded(u(12.)).border_1().border_color(look.subtle).bg(look.surface)
        .child(div().flex().items_center().justify_between().child(div().font_weight(FontWeight::BOLD).child("Cómo se coordinan"))
            .child(icon_button("cerrar-ayuda", "close", "Cerrar ayuda", 28., look).on_click(cx.listener(|peers, _, _, cx| { peers.help = false; cx.emit(Helped); cx.notify(); }))))
        .child(line("sessions", format!("Hasta {WAKE_LIMIT} mensajes seguidos"))).child(line("bell", "Aviso si editan el mismo archivo".into())).child(line("history", "Reservas temporales sin bloqueo".into()))
}

impl Render for Peers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let others = self.others(cx);
        let own = self.chat.read(cx).id.clone();
        let mine: Vec<PeerClaim> = self.board.iter().flat_map(|board| &board.claims).filter(|claim| claim.session == own).cloned().collect();
        let rows: Vec<_> = others.iter().enumerate().map(|(at, peer)| self.peer(at, peer, look, window, cx)).collect();
        let mine = (!mine.is_empty()).then(|| {
            let (open, head) = self.fold("mis-reservas".into(), format!("Mis reservas · {}", mine.len()), look, cx);
            div().px(u(16.)).py(u(8.)).border_t_1().border_color(look.subtle).flex().flex_col().child(head.text_color(look.muted).font_weight(FontWeight::MEDIUM).child(format!("Mis reservas · {}", mine.len())).child(chevron(open, 13., look.dim).ml_auto()))
                .when(open, |all| all.children(self.claims(&mine, look, cx)))
        });
        div().id("sesiones-del-proyecto").flex_initial().min_h_0().min_w_0().overflow_y_scroll().flex().flex_col().pt(u(12.)).pb(u(4.)).text_size(u(13.)).line_height(relative(1.5)).text_color(look.text)
            .when(self.help, |panel| panel.child(hint(look, cx)))
            .child(div().id("lista-de-sesiones").role(Role::List).aria_label("Sesiones del proyecto").flex_none().px(u(16.)).flex().flex_col().children(rows)).children(mine)
            .children(self.trouble.clone().map(|why| div().id("fallo-de-sesiones").role(Role::Alert).aria_label(why.clone()).px(u(16.)).py(u(8.)).text_size(u(11.)).text_color(look.danger).child(why)))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn claim(kind: ClaimKind, name: &str, expires: u64) -> PeerClaim { PeerClaim { id: "r".into(), session: "a".into(), holder: "Codex".into(), kind, name: name.into(), reason: String::new(), at: 0, expires } }

    #[test]
    fn the_time_left_rounds_up_and_ends_as_expired() {
        assert_eq!([0, 1, 60_000, 60_001, 600_000].map(|expires| left(&claim(ClaimKind::Path, "a", expires), 0)), ["Caducada", "1 min restante", "1 min restante", "2 min restantes", "10 min restantes"]);
        assert_eq!(left(&claim(ClaimKind::Path, "a", 5), 10), "Caducada");
    }

    #[test]
    fn a_batch_is_counted_by_what_it_reserves() {
        let (file, port) = (claim(ClaimKind::Path, "src/a.rs", 0), claim(ClaimKind::Resource, "puerto/80", 0));
        assert_eq!([reserved(std::slice::from_ref(&file)), reserved(&[file.clone(), file.clone()]), reserved(std::slice::from_ref(&port)), reserved(&[port.clone(), port.clone()])], ["1 archivo reservado", "2 archivos reservados", "1 recurso reservado", "2 recursos reservados"]);
        assert_eq!((halves(&file), halves(&port)), (("src/", "a.rs"), ("", "puerto/80")));
    }
}
