//! Las copias del proyecto en las que trabajan otros chats: cómo está cada una y cuáles se pueden limpiar.
use std::collections::HashMap;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::repository::{ManagedWorktree, WorktreeCleanup};

use super::pulls::standing;
use super::{answer, empty, failed, hint, Moved, Repo};
use crate::files;
use crate::far;
use crate::link::{ask_near, run};
use crate::look::{icon, Look, MONO};
use crate::ui::{button, chevron, icon_button, off, press, tip, u, Kind};

pub struct Spaces {
    repo: Entity<Repo>,
    /// De qué proyecto son los que hay leídos.
    project: String,
    known: Option<Vec<ManagedWorktree>>,
    /// El nombre del chat para el que se hizo cada espacio.
    titles: HashMap<String, String>,
    open: Option<String>,
    error: Option<SharedString>,
    notice: Option<SharedString>,
    pending: bool,
    round: u64,
}

/// Cuántos se limpiaron, en una frase.
fn freed(count: usize) -> String { match count { 0 => "No hay espacios listos para limpiar.".into(), 1 => "Se liberó un espacio integrado.".into(), count => format!("Se liberaron {count} espacios integrados.") } }

impl Spaces {
    pub fn new(repo: Entity<Repo>, cx: &mut Context<Self>) -> Self {
        // Abrir o cerrar un chat cambia qué espacios están en uso.
        let home = repo.read(cx).home.clone();
        cx.observe(&home, |spaces, _, cx| if spaces.known.is_some() { spaces.read(cx); }).detach();
        cx.subscribe(&repo, |spaces, _, _: &Moved, cx| if spaces.known.is_some() { spaces.read(cx); }).detach();
        Self { repo, project: String::new(), known: None, titles: HashMap::new(), open: None, error: None, notice: None, pending: false, round: 0 }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let (project, paths) = { let repo = self.repo.read(cx); (repo.project(cx).unwrap_or_default(), repo.open_paths(cx)) };
        self.project.clone_from(&project);
        self.round += 1;
        let round = self.round;
        let (asked, requests) = (run("worktree_list", json!({ "project": project, "openPaths": paths }), cx), ask_near(&project, "desk.run", json!({ "command": "project_requests_snapshot", "args": {} }), cx));
        cx.spawn(async move |spaces, cx| {
            let read = answer::<Vec<ManagedWorktree>>(asked).await;
            let requests = answer::<Value>(requests).await.unwrap_or_default();
            let _ = spaces.update(cx, |spaces, cx| {
                if spaces.round != round { return; }
                match read { Ok(known) => (spaces.known, spaces.error) = (Some(known), None), Err(why) => spaces.error = Some(why.into()) }
                spaces.titles = requests.as_array().or(requests["requests"].as_array()).into_iter().flatten().filter_map(|request| Some((far::bare(request["id"].as_str()?).into(), request["chatTitle"].as_str()?.into()))).collect();
                cx.notify();
            });
        }).detach();
    }

    fn clean(&mut self, cx: &mut Context<Self>) {
        if self.pending { return; }
        (self.pending, self.notice, self.error) = (true, None, None);
        let (project, paths, github) = { let repo = self.repo.read(cx); (repo.project(cx).unwrap_or_default(), repo.open_paths(cx), repo.github(cx)) };
        let asked = run("worktree_cleanup", json!({ "projects": [project], "openPaths": paths, "github": github }), cx);
        cx.spawn(async move |spaces, cx| {
            let done = answer::<WorktreeCleanup>(asked).await;
            let _ = spaces.update(cx, |spaces, cx| {
                spaces.pending = false;
                match done {
                    Ok(done) => { spaces.read(cx); spaces.notice = Some(freed(done.removed.len()).into()); spaces.error = done.warnings.into_iter().next().map(Into::into); }
                    Err(why) => spaces.error = Some(why.into()),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn card(&self, space: &ManagedWorktree, first: bool, look: Look, cx: &mut Context<Self>) -> Div {
        let open = self.open.as_ref() == Some(&space.id);
        // La carpeta de otro equipo no se puede abrir en este.
        let here = far::server_of(&space.path).is_none();
        let title = self.titles.get(&space.id).filter(|title| !title.is_empty());
        let name = title.cloned().or_else(|| space.branch.clone()).unwrap_or_else(|| space.id.clone());
        let (id, path) = (space.id.clone(), space.path.clone());
        let summary = tip(press(SharedString::from(format!("espacio-{}", space.id)), format!("{name} · {}", space.label()), look), space.path.clone()).aria_expanded(open).w_full().gap(u(8.)).py(u(4.)).rounded(u(8.))
            .child(icon("branch", 15.)).child(div().flex_1().min_w_0().font_weight(FontWeight::SEMIBOLD).child(name)).child(standing(space.label(), if space.status == "integrated" { look.added } else { look.muted }, look).flex_none()).child(chevron(open, 13., look.text))
            .on_click(cx.listener(move |spaces, _, _, cx| { spaces.open = if spaces.open.as_ref() == Some(&id) { None } else { Some(id.clone()) }; cx.notify(); }));
        let small = || div().min_w_0().text_size(u(11.)).text_color(look.dim);
        div().flex().flex_col().gap(u(5.)).px(u(4.)).py(u(10.)).when(!first, |card| card.border_t_1().border_color(look.subtle)).text_size(u(13.)).child(summary)
            .when(open, |card| card.children(title.and(space.branch.as_ref()).map(|branch| small().truncate().font_family(MONO).child(branch.clone())))
                .child(div().mt(u(6.)).flex().items_center().justify_between().gap(u(8.)).children(space.base.as_ref().map(|base| small().child(format!("Base · {base}"))))
                    .when(here, |row| row.child(press(SharedString::from(format!("carpeta-{}", space.id)), format!("Abrir carpeta de {}", space.branch.as_ref().unwrap_or(&space.id)), look).gap(u(6.)).min_h(u(24.)).rounded(u(4.)).text_color(look.accent_strong).hover(|link| link.underline()).child("Abrir carpeta").child(icon("folder", 14.)).on_click(move |_, _, cx| files::open(&path, cx))))))
    }
}

impl Render for Spaces {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        // La primera vez que se ve, y cada vez que el chat cambia de proyecto.
        if self.project != self.repo.read(cx).project(cx).unwrap_or_default() { self.known = None; let spaces = cx.entity(); cx.defer(move |cx| spaces.update(cx, |spaces, cx| spaces.read(cx))); }
        let known = self.known.clone();
        let stuck = self.pending || known.as_ref().is_none_or(Vec::is_empty);
        let blank = match &known { None if self.error.is_none() => Some("Consultando espacios…"), Some(known) if known.is_empty() => Some("Sin espacios de trabajo en este proyecto."), _ => None };
        let cards: Vec<Div> = known.iter().flatten().enumerate().map(|(at, space)| self.card(space, at == 0, look, cx)).collect();
        let pending = self.pending;
        div().id("panel-de-espacios").role(Role::TabPanel).aria_label("Espacios").flex().flex_col().p(u(12.))
            .child(div().flex().items_center().justify_between()
                .child(off(button("limpiar-espacios", if pending { "Comprobando…" } else { "Limpiar integrados" }, Kind::Plain, look), stuck).when(!stuck, |button| button.on_click(cx.listener(|spaces, _, _, cx| spaces.clean(cx)))))
                .child(off(icon_button("actualizar-espacios", "refresh", "Actualizar espacios", 28., look), pending).when(!pending, |button| button.on_click(cx.listener(|spaces, _, _, cx| spaces.read(cx))))))
            .children(self.notice.clone().map(|text| hint(text, look).mt(u(8.)))).children(self.error.clone().map(|why| failed("fallo-de-espacios", why, look).mt(u(8.))))
            .children(blank.map(|text| empty("sin-espacios", text, look).px(u(4.)).py(u(12.))))
            .when(!cards.is_empty(), |panel| panel.child(div().id("espacios-de-trabajo").role(Role::List).aria_label("Espacios de trabajo Git").mt(u(8.)).flex().flex_col().children(cards)))
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn cleaning_says_how_many_spaces_were_freed() {
        assert_eq!([0, 1, 3].map(freed), ["No hay espacios listos para limpiar.", "Se liberó un espacio integrado.", "Se liberaron 3 espacios integrados."]);
    }
}
