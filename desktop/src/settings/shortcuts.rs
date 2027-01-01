//! Los atajos del teclado y cómo se graban. De `src/components/ShortcutSettings.tsx`; lo que se puede elegir está en
//! [`crate::shortcuts`].
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::draft::Draft;
use super::pages::Page;
use super::parts;
use crate::look::{Look, MONO};
use crate::shortcuts::{label, pressed, Shortcuts, ACTIONS};
use crate::ui::{press, u, Kind};

/// El de pegar no está entre las acciones: se guarda aparte.
const PASTING: (&str, &str) = ("paste", "Pegar texto e imágenes");

const GROUPS: [(&str, &[&str]); 4] = [
    ("Navegación", &["commandPalette", "focusSearch", "openProject", "openInExplorer", "toggleOffice", "toggleSettings"]),
    ("Chats", &["newClaudeTab", "newGeneralChat", "closeTab", "nextTab", "prevTab", "recoverSessions"]),
    ("Terminal", &["newShellTab", "toggleSplit", "focusOtherPane", "terminalSearch", "copySelection"]),
    ("Interfaz", &["toggleSidebar", "toggleTopBar", "toggleTheme", "increaseFont", "decreaseFont", "resetFont"]),
];

/// Los de un grupo, en el orden de la lista de acciones.
fn of(group: &str, ids: &[&str]) -> impl Iterator<Item = (&'static str, &'static str)> {
    let own: Vec<_> = ACTIONS.iter().filter(|action| ids.contains(&action.id)).map(|action| (action.id, action.label)).collect();
    own.into_iter().chain((group == "Terminal").then_some(PASTING))
}

/// Las acciones, para que el buscador también las encuentre.
pub fn entries() -> Vec<(Page, SharedString, SharedString)> { ACTIONS.iter().map(|action| (Page::Shortcuts, action.label.into(), action.id.into())).collect() }

/// Lo que hay que hacer con una tecla mientras se graba.
#[derive(Debug, PartialEq)]
enum Heard { Pass, Leave, Wrong(SharedString), Taken(Shortcuts) }

fn hear(keystroke: &Keystroke, id: &str, keys: &Shortcuts) -> Heard {
    let held = &keystroke.modifiers;
    if keystroke.key == "tab" && !held.control && !held.alt && !held.platform { return Heard::Pass; }
    if keystroke.key == "escape" { return Heard::Leave; }
    // AltGr llega como Ctrl y Alt a la vez, y con la letra que escribe.
    if held.control && held.alt && keystroke.key_char.is_some() { return Heard::Wrong("AltGr se reserva para escribir caracteres.".into()); }
    let Some(key) = pressed(keystroke) else { return Heard::Wrong("Usa una combinación con Ctrl, Alt o Meta.".into()) };
    let mut keys = keys.clone();
    if id == PASTING.0 { keys.paste = key; } else { keys.set(id, key); }
    match keys.error() { Some(why) => Heard::Wrong(why.into()), None => Heard::Taken(keys) }
}

struct Recording { id: &'static str, _listening: Subscription }

pub struct Keys { draft: Entity<Draft>, fields: Vec<(&'static str, FocusHandle)>, recording: Option<Recording>, error: Option<SharedString> }

impl Keys {
    pub fn new(draft: Entity<Draft>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&draft, |_, _, cx| cx.notify()).detach();
        let fields: Vec<_> = GROUPS.iter().flat_map(|(group, ids)| of(group, ids)).map(|(id, _)| (id, cx.focus_handle().tab_stop(true))).collect();
        for (id, field) in &fields {
            let id = *id;
            cx.on_focus(field, window, move |page, _, cx| page.record(id, cx)).detach();
            cx.on_blur(field, window, move |page, _, cx| if page.recording.as_ref().is_some_and(|recording| recording.id == id) { page.recording = None; cx.notify(); }).detach();
        }
        Self { draft, fields, recording: None, error: None }
    }

    fn record(&mut self, id: &'static str, cx: &mut Context<Self>) {
        let page = cx.entity().downgrade();
        // Antes que nadie: la combinación que se graba puede ser justo la que ya hace otra cosa.
        let listening = cx.intercept_keystrokes(move |event, _, cx| {
            let passed = page.update(cx, |page, cx| page.heard(&event.keystroke, cx)).unwrap_or(true);
            if !passed { cx.stop_propagation(); }
        });
        self.recording = Some(Recording { id, _listening: listening });
        cx.notify();
    }

    /// Dice si la tecla sigue su camino.
    fn heard(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.recording.as_ref().map(|recording| recording.id) else { return true };
        match hear(keystroke, id, &Shortcuts::read(self.draft.read(cx).all())) {
            Heard::Pass => return true,
            Heard::Leave => self.recording = None,
            Heard::Wrong(why) => self.error = Some(why),
            Heard::Taken(keys) => { self.error = None; self.recording = None; self.keep(&keys, cx); }
        }
        cx.notify();
        false
    }

    fn keep(&self, keys: &Shortcuts, cx: &mut Context<Self>) { self.draft.update(cx, |draft, cx| { draft.set("shortcuts", keys.value(), cx); draft.set("pasteShortcut", keys.paste.clone(), cx); }); }

    fn row(&self, id: &'static str, name: &'static str, keys: &Shortcuts, look: Look, cx: &mut Context<Self>) -> Div {
        let live = self.recording.as_ref().is_some_and(|recording| recording.id == id);
        let shown = if live { "Pulsa tu atajo…".into() } else { label(if id == PASTING.0 { &keys.paste } else { keys.get(id) }) };
        let handle = self.fields.iter().find(|(of, _)| *of == id).map(|(_, handle)| handle.clone());
        let field = press(SharedString::from(format!("atajo-{id}")), format!("{name}: {shown}"), look).when_some(handle, |field, handle| field.track_focus(&handle)).w(u(160.)).h(u(38.)).px(u(12.)).rounded(u(12.)).border_color(if live { look.accent_strong } else { look.edge }).bg(look.surface).font_family(MONO).text_size(u(11.)).text_color(look.text)
            // Con esta marca la ventana deja pasar todas las teclas: si no, haría lo que ya hace esa combinación.
            .when(live, |field| field.key_context("AtajoNuevo").shadow(vec![BoxShadow { color: look.accent.opacity(0.14), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(3.), inset: false }])).when(!live, |field| field.hover(move |field| field.border_color(look.strong)))
            .child(shown).on_click(cx.listener(move |page, _, _, cx| page.record(id, cx)));
        div().flex().flex_wrap().items_center().justify_between().gap(u(12.)).py(u(12.)).text_size(u(12.)).text_color(look.muted).child(div().flex_1().min_w(u(120.)).line_height(relative(1.5)).child(name)).child(field)
    }
}

impl Render for Keys {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let keys = Shortcuts::read(self.draft.read(cx).all());
        let groups = GROUPS.iter().map(|(group, ids)| {
            let rows: Vec<_> = of(group, ids).map(|(id, name)| { let row = self.row(id, name, &keys, look, cx); parts::spot(id, &self.draft, look, row, cx).into_any_element() }).collect();
            div().flex().flex_col().gap(u(12.)).child(parts::head(*group, None, look, window, cx)).child(parts::rows(rows, look).px(u(16.)).py(u(4.)))
        }).collect::<Vec<_>>();
        div().flex().flex_col().gap(u(24.)).children(groups)
            .children(self.error.clone().map(|why| div().id("fallo-del-atajo").role(Role::Alert).my(u(-12.)).text_size(u(11.)).line_height(relative(1.5)).text_color(look.danger).child(why)))
            .child(parts::action("restablecer-atajos", None, "Restablecer", Kind::Plain, look).w_full().min_h(u(38.)).on_click(cx.listener(|page, _, _, cx| {
                (page.recording, page.error) = (None, None);
                page.keep(&Shortcuts::default(), cx);
                cx.notify();
            })))
            .child(parts::note("Fijos: Ctrl+1…9 cambia de sesión; Ctrl+C, Ctrl+D y Ctrl+Z son del shell.", look).text_size(u(11.)))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn every_action_is_in_one_group() {
        let shown: Vec<_> = GROUPS.iter().flat_map(|(group, ids)| of(group, ids)).map(|(id, _)| id).collect();
        assert_eq!(shown.len(), ACTIONS.len() + 1);
        assert!(ACTIONS.iter().all(|action| shown.iter().filter(|id| **id == action.id).count() == 1));
    }

    #[test]
    fn what_is_recorded_is_checked_before_it_is_taken() {
        let keys = Shortcuts::default();
        let of = |key: &'static str, id: &str| hear(&Keystroke::parse(key).expect(key), id, &keys);
        assert_eq!([of("tab", "closeTab"), of("shift-tab", "closeTab"), of("escape", "closeTab")], [Heard::Pass, Heard::Pass, Heard::Leave]);
        assert_eq!(of("k", "closeTab"), Heard::Wrong("Usa una combinación con Ctrl, Alt o Meta.".into()));
        assert_eq!(of("ctrl-k", "closeTab"), Heard::Wrong("Cerrar sesión y Paleta de comandos usan Ctrl+K. Elige atajos distintos.".into()));
        assert!(matches!(of("ctrl-tab", "nextTab"), Heard::Taken(keys) if keys == Shortcuts::default()));
        assert!(matches!(of("ctrl-alt-w", "closeTab"), Heard::Taken(keys) if keys.get("closeTab") == "Ctrl+Alt+W"));
        assert!(matches!(of("shift-insert", "paste"), Heard::Taken(keys) if keys.paste == "Shift+Insert"));
        let written = Keystroke { key_char: Some("@".into()), ..Keystroke::parse("ctrl-alt-2").expect("tecla") };
        assert!(matches!(hear(&written, "closeTab", &keys), Heard::Wrong(why) if why.starts_with("AltGr")));
    }
}
