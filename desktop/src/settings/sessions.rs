//! Inicio y cierre. De `SettingsPanel.tsx`.
use gpui_kit::*;

use super::draft::Draft;
use super::parts::{self, Name};
use crate::look::Look;
use crate::ui::u;

pub struct Sessions(Entity<Draft>);

impl Sessions {
    pub fn new(draft: Entity<Draft>, cx: &mut Context<Self>) -> Self { cx.observe(&draft, |_, _, cx| cx.notify()).detach(); Self(draft) }
}

impl Render for Sessions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let mut flag = |setting: &'static str, name: Name, cx: &mut Context<Self>| parts::flag(setting, name, &self.0, look, window, cx).into_any_element();
        let start = [
            flag("autoRunClaude", Name::new("Abrir con un asistente").info("Si no hay sesiones que restaurar, abre el perfil predeterminado. Apagado, abre una terminal normal."), cx),
            flag("restoreOnStart", Name::new("Reabrir lo que dejaste abierto"), cx),
        ];
        let mut exit = vec![flag("confirmCloseTab", Name::new("Preguntar antes de cerrar una sesión activa"), cx)];
        if cfg!(windows) {
            exit.push(flag("closeToTray", Name::new("Al cerrar la ventana, seguir en la bandeja").info("trex sigue de fondo con la ventana cerrada: los chats y agentes abiertos, el control remoto y los avisos. Vuelves con su icono junto al reloj; «Salir» en ese menú, o en «Más opciones», lo cierra del todo."), cx));
        }
        exit.push(flag("localServer", Name::new("Los chats siguen al cerrar trex").info("Los chats de Claude y Codex pasan a un servidor de este equipo. Si cierras trex, o falla, siguen trabajando y los puedes llevar desde el móvil; al volver, los encuentras donde estén. Los que ya tienes abiertos pasan a él la próxima vez que abras trex."), cx));
        div().flex().flex_col().gap(u(24.)).child(parts::title("Al iniciar trex", look)).child(parts::spot("start", &self.0, look, parts::rows(start, look), cx))
            .child(parts::title("Al cerrar", look)).child(parts::spot("exit", &self.0, look, parts::rows(exit, look), cx))
    }
}
