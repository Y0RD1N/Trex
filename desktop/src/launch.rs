//! El lanzador de proyectos: se escribe el nombre de una carpeta, Tab elige con quién y Entrar abre el chat. De
//! `src/components/ProjectLauncher.tsx`; qué se ofrece y en qué orden está en [`crate::launcher`].
use gpui_kit::component::input::{IndentInline, InputEvent, InputState, MoveDown, MoveUp, OutdentInline};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::{config::Project, Provider};

use crate::far;
use crate::home::{emblem, Home};
use crate::launcher::{candidates, rank, Candidate, Folder, Launcher, SHOWN};
use crate::link::run;
use crate::look::{icon, Look};
use crate::nav;
use crate::over::{self, Sheet};
use crate::palette::{finder, foot, head, none, result};
use crate::shelf::usual_profile;
use crate::shortcuts::{label as keys, Shortcuts};
use crate::ui::{button, press, u, Kind};

struct Agent { id: String, name: String, provider: Provider }

pub struct Launch {
    search: Entity<InputState>,
    roots: Vec<String>,
    all: Vec<Candidate>,
    agents: Vec<Agent>,
    agent: usize,
    at: usize,
    reading: bool,
    /// Lo que no se pudo leer.
    warning: Option<String>,
    key: Option<String>,
    scroll: ScrollHandle,
}

pub fn open(window: &mut Window, cx: &mut App) {
    let Some(home) = nav::home(cx) else { return };
    let launcher = Launcher::read(home.settings.rest.get("projectLauncher").unwrap_or(&Value::Null));
    let usual = usual_profile(home, "").unwrap_or_default().to_string();
    let chosen = launcher.profile(home.agents().map(|profile| profile.id.as_str()), &usual).to_string();
    let agents: Vec<Agent> = home.agents().map(|profile| Agent { id: profile.id.clone(), name: profile.name.clone(), provider: profile.provider }).collect();
    let key = (!launcher.roots.is_empty()).then(|| keys(Shortcuts::read(&home.settings.rest).get("openProject")));
    let all = candidates(&here(home), &[]);
    let search = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar proyecto…"));
    let first = search.focus_handle(cx);
    let view = cx.new(|cx| {
        cx.subscribe_in(&search, window, |launch: &mut Launch, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => { launch.at = 0; launch.scroll.set_offset(Point::default()); cx.notify(); }
            InputEvent::PressEnter { .. } => launch.start(launch.at, window, cx),
            _ => {}
        }).detach();
        let agent = agents.iter().position(|agent| agent.id == chosen).unwrap_or(0);
        let launch = Launch { search, reading: !launcher.roots.is_empty(), roots: launcher.roots, all, agents, agent, at: 0, warning: None, key, scroll: ScrollHandle::new() };
        if launch.reading { launch.read(cx); }
        launch
    });
    over::open(Sheet::bare("Abrir proyecto", 640., Some(600.)), view, Some(first), cx);
}

/// El lanzador busca en las carpetas de este equipo.
fn here(home: &Home) -> Vec<Project> { home.projects.iter().filter(|project| far::server_of(&project.id).is_none()).cloned().collect() }

impl Launch {
    fn read(&self, cx: &mut Context<Self>) {
        let answer = run("list_project_folders", json!({ "roots": self.roots }), cx);
        cx.spawn(async move |launch, cx| {
            let answer = answer.await;
            let _ = launch.update(cx, |launch, cx| {
                launch.reading = false;
                match answer {
                    Ok(Ok(found)) => {
                        let folders: Vec<Folder> = serde_json::from_value(found["folders"].clone()).unwrap_or_default();
                        let missing: Vec<&str> = found["missing"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                        if let Some(home) = nav::home(cx) { launch.all = candidates(&here(home), &folders); }
                        launch.warning = (!missing.is_empty()).then(|| format!("No se encontró {} {}. Revísalas en Ajustes → Proyectos.", if missing.len() == 1 { "la carpeta" } else { "las carpetas" }, missing.join(", ")));
                    }
                    _ => launch.warning = Some("No se pudieron leer las carpetas de proyectos.".into()),
                }
                cx.notify();
            });
        }).detach();
    }

    fn ranked(&self, cx: &App) -> Vec<&Candidate> { rank(&self.all, &self.search.read(cx).value()) }

    fn start(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.ranked(cx).into_iter().take(SHOWN).nth(at).map(|one| one.path.clone()) else { return };
        let Some(agent) = self.agents.get(self.agent).map(|agent| agent.id.clone()) else { return };
        over::then(window, cx, move |_, cx| nav::add_folder(path, Some(agent), cx));
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.ranked(cx).len().min(SHOWN);
        if count == 0 { return; }
        self.at = (self.at.min(count - 1) as isize + by).rem_euclid(count as isize) as usize;
        self.scroll.scroll_to_item(self.at + usize::from(self.setup(cx)));
        cx.stop_propagation();
        cx.notify();
    }

    fn turn(&mut self, by: isize, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if self.agents.len() > 1 { self.agent = (self.agent as isize + by).rem_euclid(self.agents.len() as isize) as usize; cx.notify(); }
    }

    /// Aún no se eligió dónde están los proyectos.
    fn setup(&self, cx: &App) -> bool { self.roots.is_empty() && self.search.read(cx).value().trim().is_empty() }
}

impl Render for Launch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (seeking, setup) = (!self.search.read(cx).value().trim().is_empty(), self.setup(cx));
        let ranked = self.ranked(cx);
        let (all, shown) = (ranked.len(), ranked.len().min(SHOWN));
        let at = self.at.min(shown.saturating_sub(1));
        let summary = if seeking { "Resultados".into() } else { match self.roots.len() { 0 => "Proyectos de trex".to_string(), 1 => "1 carpeta de proyectos y los proyectos de trex".into(), many => format!("{many} carpetas de proyectos y los proyectos de trex") } };
        let count = if self.reading { "Leyendo carpetas…".into() } else if all == 1 { "1 proyecto".to_string() } else { format!("{all} proyectos") };
        let agents = self.agents.iter().enumerate().map(|(at, agent)| {
            let on = at == self.agent;
            press(SharedString::from(format!("con-{}", agent.id)), agent.name.clone(), look).role(Role::RadioButton).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).tab_stop(false)
                .h(u(28.)).px(u(10.)).gap(u(6.)).rounded(u(12.)).text_size(u(11.)).font_weight(FontWeight::MEDIUM)
                .map(|pill| if on { pill.border_color(look.chosen_edge).bg(look.chosen).text_color(look.text) } else { pill.border_color(look.border).text_color(look.muted).hover(move |pill| pill.bg(look.hover).text_color(look.text)) })
                .child(icon(emblem(agent.provider), 14.).text_color(if on { look.accent_strong } else { look.muted })).child(agent.name.clone())
                .on_click(cx.listener(move |launch, _, window, cx| { launch.agent = at; launch.search.update(cx, |search, cx| search.focus(window, cx)); cx.notify(); }))
        }).collect::<Vec<_>>();
        let rows = ranked.iter().take(SHOWN).enumerate().map(|(position, one)| {
            let on = position == at;
            let mark = match &one.project { Some(id) => crate::sidebar::folder(id, 18., if on { look.text } else { look.muted }).into_any_element(), None => icon("folder", 18.).text_color(if on { look.accent_strong } else { look.muted }).into_any_element() };
            let tag = one.project.is_some().then(|| div().text_size(u(11.)).text_color(look.dim).child("en trex").into_any_element());
            result(position, on, mark, &one.name, Some(&one.path), tag.into_iter().collect(), look)
                .on_mouse_move(cx.listener(move |launch, _, _, cx| if launch.at != position { launch.at = position; cx.notify(); }))
                .on_click(cx.listener(move |launch, _, window, cx| launch.start(position, window, cx)))
        }).collect::<Vec<_>>();
        let mut hints = vec![("↑ ↓", "Elegir"), ("↵", "Abrir")];
        if self.agents.len() > 1 { hints.push(("Tab", "Cambiar agente")); }
        hints.push(("Esc", "Cerrar"));
        let card = |line: Div| line.flex_none().mb(u(8.)).px(u(14.)).py(u(10.)).rounded(u(12.)).border_1().text_size(u(11.)).line_height(relative(1.6)).text_color(look.muted);
        div().size_full().flex().flex_col().text_color(look.text)
            .capture_action(cx.listener(|launch, _: &MoveUp, _, cx| launch.step(-1, cx))).capture_action(cx.listener(|launch, _: &MoveDown, _, cx| launch.step(1, cx)))
            .capture_action(cx.listener(|launch, _: &IndentInline, _, cx| launch.turn(1, cx))).capture_action(cx.listener(|launch, _: &OutdentInline, _, cx| launch.turn(-1, cx)))
            .child(head("Abrir proyecto", look)).child(finder(&self.search, "Buscar un proyecto por su nombre", look, cx))
            .child(div().id("con-quien").role(Role::RadioGroup).aria_label("Agente con el que se abre").flex_none().flex().flex_wrap().items_center().gap(u(6.)).px(u(18.)).pt(u(10.))
                .child(div().mr(u(4.)).text_size(u(11.)).text_color(look.dim).child("Abrir con")).children(agents))
            .child(div().flex_none().h(u(36.)).px(u(18.)).flex().items_center().justify_between().gap(u(12.)).text_size(u(11.)).text_color(look.muted).child(summary).child(div().id("cuantos").role(Role::Status).child(count)))
            .children(self.warning.clone().map(|why| card(div().mx(u(14.)).border_color(look.border)).id("no-leidas").role(Role::Status).child(why)))
            .child(div().id("resultados").role(Role::ListBox).aria_label("Proyectos").track_scroll(&self.scroll).flex_1().min_h_0().overflow_y_scroll().mx(u(14.)).pr(u(4.)).pb(u(8.)).flex().flex_col().gap(u(4.))
                .when(setup, |list| list.child(card(div().flex().flex_wrap().items_center().justify_between().gap(u(10.)).border_dashed().border_color(look.strong)).child(div().flex_1().min_w(u(200.)).child("Elige la carpeta que contiene tus proyectos."))
                    .child(button("anadir-raiz", "Añadir carpeta de proyectos", Kind::Plain, look).on_click(|_, window, cx| over::then(window, cx, |window, cx| crate::shell::settings(crate::settings::Page::Projects, window, cx))))))
                .children(rows)
                .when(all > shown, |list| list.child(div().px(u(10.)).py(u(6.)).text_size(u(11.)).text_color(look.dim).child(format!("Y {} más: sigue escribiendo para afinar.", all - shown))))
                .when(all == 0 && !self.reading && (seeking || !self.roots.is_empty()), |list| list.child(if seeking { none("Ningún proyecto se llama así", "Prueba con parte del nombre.", look) } else { none("No hay proyectos todavía", "Las carpetas elegidas están vacías.", look) })))
            .child(foot(&hints, self.key.clone().map(|key| (key, "abre esta ventana")), look))
    }
}
