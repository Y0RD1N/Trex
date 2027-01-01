//! Servidores: los otros equipos cuyos proyectos se ven en esta ventana. Todo lo que se hace con ellos está en [`crate::servers`]; aquí
//! se ven juntos.
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::draft::Draft;
use super::parts;
use crate::home::{Home, State};
use crate::look::{icon, Look, MONO};
use crate::over::{drops, Item, Line};
use crate::ui::{button, field, icon_button, u, Kind};
use crate::{explore, far, nav, servers};

pub struct Servers { draft: Entity<Draft>, home: Option<Entity<Home>>, editing: Option<(String, Entity<InputState>)> }

impl Servers {
    pub fn new(draft: Entity<Draft>, cx: &mut Context<Self>) -> Self {
        let home = nav::whole(cx);
        if let Some(home) = &home { cx.observe(home, |_, _, cx| cx.notify()).detach(); }
        Self { draft, home, editing: None }
    }

    fn rename(&mut self, key: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let state = cx.new(|cx| InputState::new(window, cx).default_value(name.to_string()));
        cx.subscribe_in(&state, window, |page: &mut Self, state, event: &InputEvent, _, cx| if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
            if let Some((key, _)) = page.editing.take_if(|(_, editing)| editing == state) { servers::rename(&key, &state.read(cx).value(), cx); cx.notify(); }
        }).detach();
        state.update(cx, |state, cx| state.focus(window, cx));
        self.editing = Some((key.into(), state));
        cx.notify();
    }
}

/// Lo que cuenta la línea de debajo: por dónde se entra y qué tiene, o qué le pasa.
fn detail(state: &State, host: &str, projects: usize, chats: usize) -> String {
    if *state != State::On { return format!("{host} · {}", servers::told(state)); }
    let of = |count: usize, one: &str, many: &str| if count == 1 { format!("1 {one}") } else { format!("{count} {many}") };
    format!("{host} · {} · {}", of(projects, "proyecto", "proyectos"), of(chats, "chat abierto", "chats abiertos"))
}

impl Render for Servers {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let all: Vec<_> = self.home.as_ref().map(|home| {
            let home = home.read(cx);
            let of = |id: &str, key: &str| far::server_of(id) == Some(key);
            home.far.iter().map(|far| (far.key.clone(), far.name.clone(), far.host.to_string(), far.state.clone(),
                home.projects.iter().filter(|project| of(&project.id, &far.key) && !crate::shelf::is_general(&project.id)).count(), home.chats.iter().filter(|chat| of(chat.id(), &far.key)).count())).collect()
        }).unwrap_or_default();
        let none = all.is_empty();
        let rows = all.into_iter().map(|(key, name, host, state, projects, chats)| {
            let (color, on) = (match state { State::On => look.ok, State::Entering | State::Installing => look.dim, _ => look.warn }, state == State::On);
            let title = match self.editing.as_ref().filter(|(editing, _)| *editing == key) {
                Some((_, state)) => field(state, "Nombre del servidor", look, window, cx).capture_key_down(cx.listener(|page, event: &KeyDownEvent, _, cx| if event.keystroke.key == "escape" { page.editing = None; cx.notify(); cx.stop_propagation(); })).into_any_element(),
                None => div().truncate().text_size(u(13.)).font_weight(FontWeight::MEDIUM).child(name.clone()).into_any_element(),
            };
            let remedy = servers::remedy(&state).map(|what| button(SharedString::from(format!("arreglar-{key}")), what, Kind::Plain, look).on_click({ let key = key.clone(); move |_, window, cx| servers::visit(&key, window, cx) }));
            let menu = {
                let (page, key, label) = (cx.entity().downgrade(), key.clone(), name.clone());
                drops(icon_button(SharedString::from(format!("opciones-{key}")), "ellipsis", format!("Opciones de {name}"), 32., look), format!("Opciones de {name}"), 240., move |_, _| {
                    let (page, id, label) = (page.clone(), || key.clone(), label.clone());
                    let mut lines = Vec::new();
                    if on {
                        lines.push(Line::from(Item::new("folder-plus", "Añadir proyecto…", { let id = id(); move |window, cx| explore::open(&id, window, cx) })));
                        lines.push(Item::new("download", "Actualizar el servidor…", { let id = id(); move |window, cx| servers::update(&id, None, window, cx) }).into());
                    }
                    lines.push(Item::new("pencil", "Renombrar", { let id = id(); move |window, cx| { let _ = page.update(cx, |page, cx| page.rename(&id, &label, window, cx)); } }).into());
                    lines.push(Line::Rule);
                    lines.push(Item::new("trash", "Quitar de Trex", { let id = id(); move |_, cx| servers::remove(&id, None, cx) }).danger().into());
                    lines
                })
            };
            div().id(SharedString::from(format!("servidor-{key}"))).role(Role::ListItem).aria_label(format!("{name}, {}", servers::told(&state))).min_h(u(56.)).pl(u(14.)).pr(u(8.)).py(u(8.)).flex().items_center().gap(u(12.)).rounded(u(12.)).border_1().border_color(look.edge).bg(look.fill)
                .child(div().flex_none().relative().child(icon("desktop", 18.).text_color(look.muted)).child(div().absolute().right(u(-3.)).bottom(u(-2.)).size(u(8.)).rounded_full().border_1().border_color(look.surface).bg(color)))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(2.)).child(title).child(div().text_size(u(11.)).line_height(relative(1.5)).text_color(look.muted).child(detail(&state, &host, projects, chats))))
                .children(remedy).child(menu).into_any_element()
        }).collect::<Vec<_>>();
        let add = parts::action("anadir-servidor", Some("plus"), "Añadir servidor", Kind::Plain, look).on_click(|_, window, cx| servers::add(window, cx));
        let about = "Trex entra por SSH y enseña los proyectos de ese equipo junto a los de este. Ese equipo no abre ningún puerto nuevo para el escritorio.";
        let list = parts::block(look).child(parts::head("Otros equipos", Some(about), look, window, cx).child(add))
            .map(|block| if none { block.child(parts::note("Añade un equipo al que entres por SSH, como una Raspberry Pi. Si le falta el servidor de Trex, se instala desde aquí.", look)) } else { block.child(div().id("servidores").role(Role::List).aria_label("Servidores").flex().flex_col().gap(u(8.)).children(rows)) })
            .child(parts::note("Los chats de un servidor siguen trabajando allí aunque cierres Trex o apagues este equipo. Los asistentes y las cuentas de cada servidor se configuran en él.", look));
        div().flex().flex_col().gap(u(24.)).child(parts::spot("servers", &self.draft, look, list, cx)).child(div().flex().items_center().gap(u(8.)).text_size(u(11.)).text_color(look.dim).child("Para gestionar el servidor desde su terminal:").child(div().font_family(MONO).text_color(look.muted).child("trex-server")))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn each_one_tells_what_it_has_or_what_is_wrong() {
        assert_eq!(detail(&State::On, "pi@casa", 1, 0), "pi@casa · 1 proyecto · 0 chats abiertos");
        assert_eq!(detail(&State::Locked, "pi@casa", 3, 2), "pi@casa · Pide la contraseña");
    }
}
