//! Lo que se ve sin ningún chat delante: el inicio de un proyecto, con quién abrirlo, y la bienvenida cuando todavía no hay
//! ninguno. De `src/components/{ProjectHome,WelcomeScreen}.tsx`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use trex_engine::config::Project;

use crate::far;
use crate::home::{emblem, Home};
use crate::look::{icon, Look, MONO};
use crate::nav;
use crate::settings::Page;
use crate::shelf::{is_general, usual_profile};
use crate::shell;
use crate::shortcuts::{label as keys, Shortcuts};
use crate::sidebar::skull;
use crate::talk::setup;
use crate::ui::{button, low_shadow, press, scratch, tip, u, Kind, Pressable};

/// El marco de lo que no es un chat: un proyecto sin abrir o una terminal, como se haya elegido en Ajustes › Ventana. En una ventana
/// estrecha aprieta los márgenes.
pub fn framed(look: Look, window: &Window) -> Div {
    let narrow = window.viewport_size().width / window.rem_size() * crate::ui::BASE <= 820.;
    let (radius, margin) = (f32::from(look.frame.radius), f32::from(look.frame.margin));
    let margin = u(if narrow { margin.min(8.) } else { margin });
    div().absolute().top(margin).bottom(margin).left(margin).right(margin).rounded(u(if narrow { radius.min(16.) } else { radius })).border_1().bg(look.app)
        .map(|frame| if look.frame.edge { frame.border_color(look.edge).shadow(low_shadow(look)) } else { frame.border_color(transparent_black()) })
}

/// El inicio de un proyecto sin chats.
pub fn project(project: &Project, home: &Home, look: Look, window: &Window) -> AnyElement {
    let general = is_general(&project.id);
    let (usual, shortcuts) = (usual_profile(home, &project.id), Shortcuts::read(&home.settings.rest));
    let hint = |id: &str| div().flex_none().font_family(MONO).text_size(u(11.)).text_color(look.dim).child(keys(shortcuts.get(id)));
    let action = |id: SharedString, mark: &str, label: String, first: bool| -> Pressable {
        press(id, label.clone(), look).w_full().min_h(u(44.)).px(u(12.)).py(u(10.)).gap(u(10.)).rounded(u(16.)).text_size(u(13.)).text_color(look.text)
            .map(|row| if first { row.border_color(look.chosen_edge).bg(look.chosen) } else { row.border_color(look.edge).bg(look.surface) }).hover(move |row| row.border_color(look.strong).bg(look.hover))
            .child(icon(mark, 14.).text_color(look.muted)).child(div().flex_1().min_w_0().child(label))
    };
    let agents = home.agents_of(&project.id).map(|profile| {
        let (first, project, id) = (usual == Some(profile.id.as_str()), project.id.clone(), profile.id.clone());
        action(SharedString::from(format!("abrir-{id}")), emblem(profile.provider), format!("Abrir {}", profile.name), first).when(first, |row| row.child(hint(if general { "newGeneralChat" } else { "newClaudeTab" })))
            .on_click(move |_, _, cx| nav::create(&project, Some(&id), cx))
    }).collect::<Vec<_>>();
    let path = if let Some(far) = home.far_of(&project.id) {
        // La carpeta está en otro equipo: se dice en cuál, y no se abre aquí.
        div().id("ruta").role(Role::Label).aria_label(format!("En {}: {}", far.name, far::bare(&project.path))).min_w_0().py(u(4.)).flex().items_center().gap(u(6.)).text_size(u(11.)).text_color(look.dim)
            .child(icon("desktop", 13.)).child(div().flex_none().child(far.name.clone())).when(!general, |line| line.child("·").child(div().min_w_0().truncate().font_family(MONO).child(far::bare(&project.path).to_string()))).into_any_element()
    } else {
        let id = project.id.clone();
        tip(press("ruta", format!("Abrir carpeta en el explorador: {}", project.path), look), "Abrir carpeta en el explorador").max_w_full().ml(u(-8.)).px(u(8.)).py(u(4.)).gap(u(6.)).rounded(u(10.)).font_family(MONO).text_size(u(11.)).text_color(look.dim)
            .hover(move |path| path.bg(look.hover).text_color(look.text)).child(div().min_w_0().truncate().child(project.path.clone())).child(icon("arrow-right", 12.)).on_click(move |_, _, cx| nav::reveal(&id, cx)).into_any_element()
    };
    let inside = div().w_full().max_w(u(420.)).m_auto().flex().flex_col()
        .child(div().size(u(44.)).mb(u(16.)).flex().items_center().justify_center().child(if general { icon("camp", 27.) } else { icon("folder", 25.) }.text_color(look.text)))
        .child(div().mb(u(8.)).text_size(u(30.)).font_weight(FontWeight::SEMIBOLD).line_height(relative(1.2)).child(project.name.clone()))
        .child(div().flex().child(path))
        .child(div().mt(u(16.)).mb(u(20.)).text_size(u(13.)).line_height(relative(1.6)).text_color(look.muted).child(if general { "Para lo que no es de ningún proyecto. Elige con quién empezar." } else { "Elige cómo abrir el proyecto." }))
        .child(div().flex().flex_col().gap(u(10.)).children(agents)
            .child(action("abrir-terminal".into(), "terminal", "Abrir terminal".into(), false).child(hint("newShellTab")).on_click(|_, window, cx| shell::act("newShellTab", window, cx)))
            .when(!general, |list| list.child({
                let id = project.id.clone();
                action("planear".into(), "map", "Planear y ejecutar con agentes".into(), false).child(icon("arrow-right", 14.)).on_click(move |_, window, cx| setup::open(&id, window, cx))
            })))
        .child(div().mt(u(24.)).flex().items_center().gap(u(8.)).text_size(u(11.)).text_color(look.dim).child(hint("commandPalette")).child("Paleta de comandos"));
    framed(look, window).id("inicio").role(Role::Group).aria_label(format!("Inicio de {}", project.name)).overflow_y_scroll().flex().px(u(24.)).py(u(32.)).child(inside).into_any_element()
}

/// La bienvenida: los pasos para empezar y qué asistentes se han encontrado.
pub fn welcome(home: &Home, look: Look, window: &mut Window, cx: &mut App) -> AnyElement {
    let shortcuts = Shortcuts::read(&home.settings.rest);
    let quiet = |id: &'static str, label: String| press(id, label.clone(), look).rounded(u(4.)).font_family(MONO).text_size(u(12.)).text_color(look.muted).hover(move |text| text.text_color(look.accent_strong)).child(label);
    let step = |number: &'static str, text: &'static str, end: AnyElement| div().w_full().min_h(u(40.)).px(u(16.)).py(u(14.)).flex().items_center().rounded(u(16.)).border_1().border_color(look.edge).bg(look.fill)
        .child(div().flex_none().w(u(32.)).text_color(look.accent_strong).child(number)).child(div().flex_1().min_w_0().child(text)).child(end);
    let note = |text: String| div().font_family(MONO).text_size(u(12.)).text_color(look.dim).child(text);
    // Los dos con los que se suele empezar, estén o no, y los demás que haya.
    let known = home.assistants.as_deref();
    let mut found = Vec::new();
    for (provider, name) in [("claude", "Claude Code"), ("codex", "Codex"), ("antigravity", "Antigravity"), ("trex", "Trex CLI")] {
        let one = known.and_then(|all| all.iter().find(|one| one.provider == provider));
        let there = one.is_some_and(|one| one.installed);
        if !there && !matches!(provider, "claude" | "codex") { continue; }
        let state = div().w(u(160.)).flex().items_center().gap(u(6.));
        let state = match known {
            None => state.text_color(look.dim).child(scratch(name, 12., look.dim, window, cx)).child("comprobando"),
            Some(_) if there => state.text_color(look.ok).child(icon("dot", 12.)).child("disponible"),
            Some(_) => state.text_color(look.dim).child(icon("dot", 12.)).child("no detectado"),
        };
        found.push(div().min_h(u(32.)).flex().items_center().child(div().w(u(140.)).child(name)).child(state).child(note(one.and_then(|one| one.version.clone()).unwrap_or_default())));
    }
    let top = (window.viewport_size().height / window.rem_size() * crate::ui::BASE * 0.12).max(32.);
    div().id("bienvenida").role(Role::Group).aria_label("Bienvenida").size_full().overflow_y_scroll().px(u(32.)).pt(u(top)).pb(u(32.)).child(
        div().w_full().max_w(u(680.)).mx_auto().flex().flex_col().items_start().gap(u(12.))
            .child(div().mb(u(20.)).child(skull(36., look)))
            .child(div().text_size(u(24.)).font_weight(FontWeight::MEDIUM).line_height(relative(1.25)).child("Aquí empieza el primer yacimiento."))
            .child(div().text_color(look.muted).line_height(relative(1.6)).child("Elige una carpeta para empezar."))
            .child(div().w_full().mt(u(20.)).mb(u(12.)).flex().flex_col().gap(u(6.)).font_family(MONO).text_size(u(13.))
                .child(step("1", "Añade una carpeta", button("anadir", "Añadir proyecto", Kind::Primary, look).on_click(|_, _, cx| nav::add_project(cx)).into_any_element()))
                .child(step("2", "Elige con qué asistente trabajar", quiet("a-asistentes", format!("Ajustes › Asistentes ({})", keys(shortcuts.get("toggleSettings")))).on_click(|_, window, cx| shell::settings(Page::Profiles, window, cx)).into_any_element()))
                .child(step("3", "Abre la primera sesión", note("№ 01".into()).into_any_element())))
            .child(div().w_full().mt(u(12.)).flex().items_center().gap(u(12.)).child(note("Asistentes detectados".into())).child(div().flex_1().h(px(1.)).bg(look.border)))
            .child(div().w_full().mb(u(4.)).flex().flex_col().font_family(MONO).text_size(u(13.)).children(found))
            .child(quiet("comprobar", "Volver a comprobar".into()).on_click(|_, _, cx| shell::detect(cx)))).into_any_element()
}
