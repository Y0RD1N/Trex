//! Avisos del escritorio. De `src/components/NotificationsSettings.tsx` y `src/desktopNotifications.ts`.
use gpui_kit::*;

use super::draft::Draft;
use super::parts::{self, Name};
use crate::look::Look;
use crate::ui::{u, Kind};

pub struct Notifications { draft: Entity<Draft>, sent: bool }

impl Notifications {
    pub fn new(draft: Entity<Draft>, cx: &mut Context<Self>) -> Self { cx.observe(&draft, |_, _, cx| cx.notify()).detach(); Self { draft, sent: false } }

    fn test(&mut self, cx: &mut Context<Self>) {
        cx.show_system_notification(SystemNotification { tag: "trex-prueba".into(), title: "TREX · Notificaciones listas".into(), body: "Te avisaremos cuando una tarea termine o necesite tu atención.".into(), actions: Vec::new() });
        self.sent = true;
        cx.notify();
    }
}

impl Render for Notifications {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let desktop = parts::slim("desktopNotifications", Name::new("Notificaciones del escritorio").hint("al terminar, pedir atención o fallar"), &self.draft, look, window, cx);
        let front = parts::slim("notifyWhenFocused", "Avisar también con trex en primer plano", &self.draft, look, window, cx);
        let test = div().pt(u(16.)).pb(u(28.)).flex().flex_col().items_start().gap(u(12.)).child(parts::action("aviso-de-prueba", None, "Enviar aviso de prueba", Kind::Plain, look).min_h(u(36.)).px(u(14.)).text_color(look.muted).on_click(cx.listener(|page, _, _, cx| page.test(cx))))
            // El sistema no dice si lo enseñó: si no sale, lo que falta es su permiso.
            .children(self.sent.then(|| parts::note("Aviso enviado. Si no lo ves, activa las notificaciones de TREX en los ajustes del sistema.", look).id("aviso-enviado").role(Role::Status)));
        parts::rows([desktop.into_any_element(), front.into_any_element(), test.into_any_element()], look)
    }
}
