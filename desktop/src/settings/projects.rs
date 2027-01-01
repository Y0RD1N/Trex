//! Proyectos: el espacio General, las carpetas del lanzador, con qué se abre y dónde van los espacios de trabajo de Git. De la
//! parte «projects» de `SettingsPanel.tsx`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::config::LauncherProfile;

use super::draft::Draft;
use super::pages::Page;
use super::parts::{self, Name};
use crate::home::emblem;
use crate::launcher::{Launcher, MOST_ROOTS};
use crate::look::{icon, Look, MONO};
use crate::shortcuts::{self, Shortcuts};
use crate::ui::{off, press, select, u, Choice, Kind};

/// Para ir a otra página desde la que se ve.
impl EventEmitter<Page> for Draft {}

pub struct Projects { draft: Entity<Draft>, roots: Option<SharedString>, copies: Option<SharedString> }

impl Projects {
    pub fn new(draft: Entity<Draft>) -> Self { Self { draft, roots: None, copies: None } }

    fn launcher(&self, cx: &App) -> Launcher { Launcher::read(self.draft.read(cx).get("projectLauncher")) }

    fn keep(&mut self, launcher: &Launcher, cx: &mut Context<Self>) { self.draft.update(cx, |draft, cx| draft.set("projectLauncher", json!(launcher), cx)); cx.notify(); }

    fn add_root(&mut self, cx: &mut Context<Self>) {
        self.roots = None;
        self.folder(cx, |page, folder, cx| match folder {
            Ok(folder) => { let mut launcher = page.launcher(cx); if launcher.add(&folder) { page.keep(&launcher, cx); } else { page.roots = Some("Esa carpeta ya está en la lista.".into()); } }
            Err(why) => page.roots = Some(why),
        });
    }

    fn copies_root(&mut self, cx: &mut Context<Self>) {
        self.copies = None;
        self.folder(cx, |page, folder, cx| match folder { Ok(folder) => page.draft.update(cx, |draft, cx| draft.set("worktreeRoot", folder, cx)), Err(why) => page.copies = Some(why) });
    }

    /// Pide una carpeta al sistema. Si se cancela no pasa nada.
    fn folder(&mut self, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Result<String, SharedString>, &mut Context<Self>) + 'static) {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Elegir".into()) });
        cx.spawn(async move |page, cx| {
            let chosen = match asked.await { Ok(Ok(Some(paths))) => match paths.into_iter().next() { Some(path) => Ok(path.to_string_lossy().into_owned()), None => return }, Ok(Err(error)) => Err(error.to_string().into()), _ => return };
            let _ = page.update(cx, |page, cx| { then(page, chosen, cx); cx.notify(); });
        }).detach();
        cx.notify();
    }
}

impl Render for Projects {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let draft = self.draft.clone();
        let launcher = self.launcher(cx);
        let (keys, copies, profiles, usual) = { let draft = draft.read(cx); (Shortcuts::read(draft.all()), draft.text("worktreeRoot").to_string(), serde_json::from_value::<Vec<LauncherProfile>>(draft.get("profiles").clone()).unwrap_or_default(), draft.text("defaultProfileId").to_string()) };

        let general = Name::new("Mostrar General en la barra lateral").info("Un sitio para los chats que no son de ningún proyecto, como limpiar el equipo. Tiene su propia carpeta e historial y usa los permisos de tu perfil. Si lo ocultas, sus chats se conservan y el atajo de «Nuevo chat en General» sigue abriendo uno nuevo.");
        let general = parts::block(look).gap(u(4.)).child(parts::head("Espacio General", None, look, window, cx)).child(parts::flag("showGeneral", general, &draft, look, window, cx));

        let full = launcher.roots.len() >= MOST_ROOTS;
        let add = off(parts::action("anadir-carpeta", Some("plus"), "Añadir carpeta", Kind::Plain, look), full).when(!full, |button| button.on_click(cx.listener(|page, _, _, cx| page.add_root(cx))));
        let list = (!launcher.roots.is_empty()).then(|| div().id("carpetas-proyectos").role(Role::List).aria_label("Carpetas de proyectos").flex().flex_col().gap(u(6.)).children(launcher.roots.iter().enumerate().map(|(at, root)| {
            let gone = root.clone();
            div().min_h(u(38.)).pl(u(12.)).pr(u(6.)).py(u(4.)).flex().items_center().gap(u(10.)).rounded(u(12.)).border_1().border_color(look.edge).bg(look.fill).child(icon("folder", 15.).text_color(look.muted))
                .child(div().flex_1().min_w_0().truncate().font_family(MONO).text_size(u(11.)).child(root.clone()))
                .child(parts::bin(("quitar-carpeta", at), format!("Quitar {root}"), false, look).on_click(cx.listener(move |page, _, _, cx| {
                    let mut launcher = page.launcher(cx);
                    launcher.roots.retain(|root| *root != gone);
                    page.roots = None;
                    page.keep(&launcher, cx);
                })))
        })));
        let folders = parts::block(look).child(parts::head("Carpetas de proyectos", Some("Cada subcarpeta de estas carpetas aparece en el lanzador como un proyecto. Al abrirla con un agente se añade sola a trex."), look, window, cx).child(add))
            .map(|block| match list { Some(list) => block.child(list), None => block.child(parts::note("Añade la carpeta que contiene tus repositorios.", look)) }).children(self.roots.clone().map(|why| parts::note(why, look)));

        let first = profiles.iter().find(|profile| profile.id == usual);
        let choices = [Choice::new("", "Predeterminado").detail(format!("Ahora {}; sigue al perfil predeterminado si lo cambias", first.map_or("ninguno", |profile| &profile.name))).mark(first.map_or("starburst", |profile| emblem(profile.provider)))].into_iter()
            .chain(profiles.iter().map(|profile| Choice::new(profile.id.clone(), profile.name.clone()).mark(emblem(profile.provider)))).collect();
        let (page, chosen) = (cx.entity().downgrade(), launcher.profile(profiles.iter().map(|profile| profile.id.as_str()), "").to_string());
        let with = select("abrir-con", "Abrir con", choices, &chosen, 260., look, move |id, _, cx| { let _ = page.update(cx, |page, cx| { let mut launcher = page.launcher(cx); launcher.profile_id = id.to_string(); page.keep(&launcher, cx); }); });
        let opens = keys.get("openProject");
        let mut shortcut = Name::new("Atajo");
        if opens == "Ctrl+Space" { shortcut = shortcut.hint("en PowerShell, Ctrl+Space también abre su autocompletado"); }
        let change = press("cambiar-atajo", "Cambiar", look).min_h(u(32.)).px(u(11.)).gap(u(8.)).rounded(u(12.)).text_size(u(13.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).hover(move |button| button.bg(look.hover).text_color(look.text))
            .child(div().px(u(6.)).py(px(1.)).rounded(u(4.)).border_1().border_color(look.edge).bg(look.fill).font_family(MONO).text_size(u(11.)).text_color(look.text).child(shortcuts::label(opens))).child("Cambiar")
            .on_click(cx.listener(|page, _, _, cx| page.draft.update(cx, |_, cx| cx.emit(Page::Shortcuts))));
        let page = cx.entity();
        let back = parts::toggle("volver-al-chat", Name::new("Volver al chat que ya está abierto").info("Si el proyecto ya tiene un chat de ese agente, el lanzador va a él en lugar de abrir otro."), launcher.reuse_chat, look, window, cx, move |on, _, cx| page.update(cx, |page, cx| { let mut launcher = page.launcher(cx); launcher.reuse_chat = on; page.keep(&launcher, cx); }));
        let line = |row: Div| row.border_t_1().border_color(look.edge);
        let opener = parts::block(look).gap(u(4.)).child(parts::head("Lanzador", None, look, window, cx)).child(parts::row(Name::new("Abrir con").hint("en el lanzador, Tab cambia de agente"), with, look, window, cx))
            .child(line(parts::row(shortcut, change, look, window, cx))).child(line(back));

        let choose = parts::action("elegir-carpeta", Some("folder"), "Elegir carpeta", Kind::Plain, look).on_click(cx.listener(|page, _, _, cx| page.copies_root(cx)));
        let trees = parts::block(look).child(parts::head("Espacios de trabajo Git", Some("Trex agrupa los worktrees por repositorio y libera los espacios integrados cuando se cierra su último chat. Los cambios locales y los archivos ignorados quedan protegidos."), look, window, cx).child(choose))
            .child(parts::note(if copies.is_empty() { "Ubicación predeterminada · .trex-worktrees junto al repositorio".into() } else { copies.clone() }, look))
            .when(!copies.is_empty(), |block| block.child(div().flex().child(parts::action("ubicacion-usual", None, "Usar ubicación predeterminada", Kind::Ghost, look).on_click(cx.listener(|page, _, _, cx| page.draft.update(cx, |draft, cx| draft.set("worktreeRoot", "", cx)))))))
            .children(self.copies.clone().map(|why| parts::note(why, look)));

        div().flex().flex_col().gap(u(24.)).child(parts::spot("general", &draft, look, general, cx)).child(parts::spot("folders", &draft, look, folders, cx)).child(parts::spot("launcher", &draft, look, opener, cx)).child(parts::spot("worktrees", &draft, look, trees, cx))
    }
}
