//! Elegir una carpeta de otro equipo para añadirla como proyecto. El sistema solo sabe enseñar las de este, así que las del servidor se
//! le piden a él y se recorren aquí.
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use crate::far;
use crate::launcher::Folder;
use crate::link::ask_near;
use crate::look::{icon, Look, MONO};
use crate::nav;
use crate::over::{self, Sheet};
use crate::settings::parts::{input, trouble};
use crate::ui::{arrows, button, icon_button, off, press, scratch, u, Kind};

pub struct Explorer {
    /// El servidor.
    key: String,
    name: String,
    /// La carpeta de la persona en ese equipo, para entender `~`.
    home: String,
    /// La carpeta que se ve, como la conoce su equipo. Vacía hasta que contesta.
    at: String,
    path: Entity<InputState>,
    folders: Vec<Folder>,
    /// Lo que ya es un proyecto.
    known: Vec<String>,
    reading: bool,
    wrong: Option<SharedString>,
    /// Cada paso anula la respuesta del anterior.
    turn: usize,
    scroll: ScrollHandle,
}

/// Abre la ventana con la carpeta de la persona en ese servidor.
pub fn open(key: &str, window: &mut Window, cx: &mut App) {
    let Some((name, known)) = nav::home(cx).and_then(|home| {
        let far = home.far.iter().find(|far| far.key == key)?;
        Some((far.name.clone(), home.projects.iter().filter(|project| far::server_of(&project.id) == Some(key)).map(|project| far::bare(&project.path).to_string()).collect()))
    }) else { return };
    let path = cx.new(|cx| InputState::new(window, cx).placeholder("~/proyectos"));
    let first = path.focus_handle(cx);
    let view = cx.new(|cx| {
        cx.subscribe_in(&path, window, |explorer: &mut Explorer, path, event: &InputEvent, window, cx| match event {
            InputEvent::Change => if explorer.wrong.take().is_some() { cx.notify(); },
            InputEvent::PressEnter { .. } => { let to = whole(&path.read(cx).value(), &explorer.home); explorer.go(to, window, cx); }
            _ => {}
        }).detach();
        let explorer = Explorer { key: key.into(), name: name.clone(), home: String::new(), at: String::new(), path, folders: Vec::new(), known, reading: true, wrong: None, turn: 0, scroll: ScrollHandle::new() };
        explorer.start(window, cx);
        explorer
    });
    over::open(Sheet::titled(format!("Añadir proyecto en {name}"), 560.), view, Some(first), cx);
}

/// Lo que se escribió, como ruta entera de ese equipo.
fn whole(typed: &str, home: &str) -> String {
    let typed = typed.trim();
    let path = match typed.strip_prefix('~') { Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("{home}{rest}"), _ if typed.is_empty() => home.into(), _ if rooted(typed) => typed.into(), _ => format!("{}/{typed}", home.trim_end_matches('/')) };
    match path.trim_end_matches(['/', '\\']) { "" => "/".into(), clean if clean.ends_with(':') => format!("{clean}\\"), clean => clean.into() }
}

fn rooted(path: &str) -> bool { path.starts_with(['/', '\\']) || path.as_bytes().get(1) == Some(&b':') }

/// La carpeta que la contiene. La raíz no tiene.
fn above(path: &str) -> Option<String> {
    let clean = path.trim_end_matches(['/', '\\']);
    let cut = clean.rfind(['/', '\\'])?;
    Some(match &clean[..cut] { "" => "/".into(), drive if drive.ends_with(':') => format!("{drive}\\"), parent => parent.into() })
}

/// Más corta para enseñarla.
fn short(path: &str, home: &str) -> String { match path.strip_prefix(home) { Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with(['/', '\\'])) => format!("~{rest}"), _ => path.into() } }

impl Explorer {
    fn near(&self, path: &str) -> String { far::tag(Some(&self.key), path) }

    fn start(&self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = ask_near(&self.near(""), "desk.run", json!({ "command": "app_info", "args": {} }), cx);
        cx.spawn_in(window, async move |explorer, cx| {
            let answer = answer.await;
            let _ = explorer.update_in(cx, |explorer, window, cx| match answer {
                Ok(Ok(info)) => { explorer.home = far::bare(info["homeDir"].as_str().unwrap_or("/")).into(); let home = whole("", &explorer.home); explorer.go(home, window, cx); }
                Ok(Err(why)) => explorer.fail(why, cx),
                Err(_) => explorer.fail("Se cortó la conexión con ese equipo.".into(), cx),
            });
        }).detach();
    }

    fn fail(&mut self, why: String, cx: &mut Context<Self>) { (self.reading, self.wrong) = (false, Some(why.into())); cx.notify(); }

    fn go(&mut self, to: String, window: &mut Window, cx: &mut Context<Self>) {
        self.turn += 1;
        (self.reading, self.wrong) = (true, None);
        let (turn, answer) = (self.turn, ask_near(&self.near(""), "desk.run", json!({ "command": "list_project_folders", "args": { "roots": [to] } }), cx));
        cx.spawn_in(window, async move |explorer, cx| {
            let answer = answer.await;
            let _ = explorer.update_in(cx, |explorer, window, cx| if explorer.turn == turn { match answer {
                Ok(Ok(found)) => explorer.put(to, &found, window, cx),
                Ok(Err(why)) => explorer.fail(why, cx),
                Err(_) => explorer.fail("Se cortó la conexión con ese equipo.".into(), cx),
            } });
        }).detach();
        cx.notify();
    }

    fn put(&mut self, at: String, found: &Value, window: &mut Window, cx: &mut Context<Self>) {
        if found["missing"].as_array().is_some_and(|missing| !missing.is_empty()) { return self.fail(format!("No se puede abrir «{}»: no existe o no tienes permiso.", short(&at, &self.home)), cx); }
        self.folders = serde_json::from_value(found["folders"].clone()).unwrap_or_default();
        self.reading = false;
        let text = short(&at, &self.home);
        self.path.update(cx, |path, cx| path.set_value(text, window, cx));
        self.at = at;
        self.scroll.set_offset(Point::default());
        cx.notify();
    }

    fn add(&self, path: &str, window: &mut Window, cx: &mut App) {
        let path = self.near(path);
        over::then(window, cx, move |_, cx| nav::add_folder(path, None, cx));
    }
}

impl Render for Explorer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (parent, there) = (above(&self.at), !self.at.is_empty());
        let already = self.known.contains(&self.at);
        let up = { let parent = parent.clone(); off(icon_button("subir", "arrow-up", "Subir una carpeta", 36., look), parent.is_none()).on_click(cx.listener(move |explorer, _, window, cx| if let Some(parent) = &parent { explorer.go(parent.clone(), window, cx) })) };
        let rows: Vec<AnyElement> = self.folders.iter().enumerate().map(|(at, folder)| {
            let (to, known) = (far::bare(&folder.path).to_string(), self.known.iter().any(|known| known == far::bare(&folder.path)));
            press(SharedString::from(format!("carpeta-{at}")), format!("Abrir la carpeta {}", folder.name), look).w_full().h(u(38.)).flex_none().px(u(10.)).gap(u(10.)).rounded(u(10.)).text_size(u(13.)).hover(move |row| row.bg(look.hover))
                .child(icon("folder", 17.).flex_none().text_color(look.muted)).child(div().flex_1().min_w_0().truncate().child(folder.name.clone()))
                .when(known || folder.git, |row| row.child(div().flex_none().text_size(u(11.)).text_color(look.dim).child(if known { "En Trex" } else { "Git" })))
                .child(crate::ui::chevron(false, 14., look.dim))
                .on_click(cx.listener(move |explorer, _, window, cx| explorer.go(to.clone(), window, cx))).into_any_element()
        }).collect();
        let quiet = |text: &'static str| div().flex_1().flex().items_center().justify_center().gap(u(10.)).text_size(u(12.)).text_color(look.muted).child(text);
        let body = if self.reading && self.folders.is_empty() { quiet("Leyendo las carpetas…").child(scratch("leyendo-carpetas", 14., look.accent_strong, window, cx)).into_any_element() }
            else if rows.is_empty() && there { quiet("Dentro no hay más carpetas.").into_any_element() }
            else { div().flex().flex_col().gap(u(2.)).children(rows).into_any_element() };
        let here = self.at.clone();
        div().px(u(20.)).pt(u(16.)).pb(u(20.)).flex().flex_col().gap(u(14.))
            .child(div().flex().items_center().gap(u(8.)).child(up).child(div().flex_1().min_w_0().child(input(&self.path, format!("Carpeta de {}", self.name), true, self.wrong.is_some(), look, window, cx))))
            .children(self.wrong.clone().map(|why| trouble("carpeta-mal", why, look)))
            .child(div().id("carpetas").role(Role::List).aria_label(format!("Carpetas de {}", self.name)).on_key_down(arrows).track_scroll(&self.scroll).h(u(300.)).overflow_y_scroll().p(u(6.)).rounded(u(14.)).border_1().border_color(look.edge).bg(look.inset).flex().flex_col().when(self.reading, |list| list.opacity(0.7)).child(body))
            .child(div().flex().flex_wrap().items_center().justify_end().gap(u(8.))
                .child(div().flex_1().min_w(u(160.)).truncate().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(if already { "Ya está en Trex".to_string() } else { short(&self.at, &self.home) }))
                .child(button("cancelar-carpeta", "Cancelar", Kind::Plain, look).on_click(|_, _, cx| over::close(cx)))
                .child(off(button("anadir-carpeta", if already { "Ir al proyecto" } else { "Añadir esta carpeta" }, Kind::Primary, look), !there || self.wrong.is_some()).on_click(cx.listener(move |explorer, _, window, cx| if !here.is_empty() && explorer.wrong.is_none() { explorer.add(&here, window, cx) }))))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn what_is_typed_becomes_a_whole_path() {
        for (typed, path) in [("", "/home/pi"), ("~", "/home/pi"), ("~/proyectos/", "/home/pi/proyectos"), ("proyectos", "/home/pi/proyectos"), (" /srv/web ", "/srv/web"), ("/", "/"), ("~otro", "/home/pi/~otro")] { assert_eq!(whole(typed, "/home/pi"), path, "{typed}"); }
        assert_eq!(whole("D:\\", "C:\\Users\\yo"), "D:\\");
    }

    #[test]
    fn one_goes_up_until_the_root() {
        assert_eq!(above("/home/pi").as_deref(), Some("/home"));
        assert_eq!(above("/home").as_deref(), Some("/"));
        assert_eq!(above("/"), None);
        assert_eq!(above("C:\\Users").as_deref(), Some("C:\\"));
        assert_eq!(above("C:\\"), None);
        assert_eq!((short("/home/pi/web", "/home/pi"), short("/home/pilar", "/home/pi"), short("/srv", "/home/pi")), ("~/web".into(), "/home/pilar".into(), "/srv".into()));
    }
}
