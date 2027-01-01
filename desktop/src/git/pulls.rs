//! Las solicitudes de cambios vinculadas al chat y las que hay abiertas para su rama. Solo se consultan: nada se escribe en GitHub.
use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;
use trex_engine::chat::format::format_clock;
use trex_engine::chat::pulls::{BranchPullRequests, LinkSource, PullRequestLink, PullRequestRef, PullRequestSnapshot, PullTone};

use super::{answer, empty, failed, framed, Repo};
use crate::clock::now;
use crate::link::run;
use crate::look::{icon, Look, MONO};
use crate::ui::{button, field, icon_button, off, press, scratch, tip, u, Kind};

/// Cada cuánto se vuelve a preguntar por las vinculadas y por las de la rama.
const LINKED: u64 = 45_000;
const BRANCH: u64 = 60_000;
const BEAT: Duration = Duration::from_secs(5);

pub struct Pulls {
    repo: Entity<Repo>,
    address: Entity<InputState>,
    writing: bool,
    wrong: Option<&'static str>,
    errors: HashMap<String, SharedString>,
    checking: bool,
    /// Se pidió otra vuelta mientras había una en marcha.
    again: bool,
    /// El remoto y la rama con los que se buscan las de la rama actual, y lo que se encontró para ellos.
    target: Option<(String, String)>,
    found: Option<Result<Option<BranchPullRequests>, SharedString>>,
    /// Cuándo se preguntó por última vez, y por qué vínculos.
    asked: u64,
    looked: u64,
    about: (String, usize),
    drawn: u64,
    round: u64,
    watch: Option<Task<()>>,
}

impl Pulls {
    pub fn new(repo: Entity<Repo>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("https://github.com/…/pull/42"));
        cx.subscribe_in(&address, window, |pulls, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => { pulls.wrong = None; cx.notify(); }
            InputEvent::PressEnter { .. } => pulls.submit(window, cx),
            _ => {}
        }).detach();
        cx.observe(&repo, |_, _, cx| cx.notify()).detach();
        Self { repo, address, writing: false, wrong: None, errors: HashMap::new(), checking: false, again: false, target: None, found: None, asked: 0, looked: 0, about: Default::default(), drawn: 0, round: 0, watch: None }
    }

    /// Con qué rama del remoto se buscan. Lo encontrado para otra no vale.
    pub fn aim(&mut self, target: Option<(String, String)>, cx: &mut Context<Self>) {
        if self.target == target { return; }
        (self.target, self.found, self.looked) = (target, None, 0);
        self.round += 1;
        cx.notify();
    }

    /// Mientras se dibuja se mira de vez en cuando; sin verse, la vuelta se acaba sola.
    fn attend(&mut self, cx: &mut Context<Self>) {
        self.drawn = now();
        if self.watch.is_some() { return; }
        self.watch = Some(cx.spawn(async move |pulls, cx| loop {
            let more = pulls.update(cx, |pulls, cx| { let seen = now().saturating_sub(pulls.drawn) < 2 * BEAT.as_millis() as u64; if seen { pulls.beat(cx); cx.notify(); } else { pulls.watch = None; } seen });
            if !more.unwrap_or(false) { return; }
            cx.background_executor().timer(BEAT).await;
        }));
    }

    fn beat(&mut self, cx: &mut Context<Self>) {
        let about = { let repo = self.repo.read(cx); (repo.updated.clone(), repo.links.len()) };
        let changed = about != self.about;
        self.about = about;
        if changed || now().saturating_sub(self.asked) >= LINKED { self.check(changed, cx); }
        if changed || now().saturating_sub(self.looked) >= BRANCH { self.discover(cx); }
    }

    /// Lee el estado de las vinculadas. Una ya fusionada no cambia: solo se vuelve a leer si se pide.
    fn check(&mut self, force: bool, cx: &mut Context<Self>) {
        self.asked = now();
        if self.checking { self.again |= force; return; }
        let links: Vec<PullRequestLink> = self.repo.read(cx).links.iter().filter(|link| force || link.snapshot.as_ref().is_none_or(|snapshot| snapshot.pull.state != "MERGED")).cloned().collect();
        if links.is_empty() { return; }
        self.checking = true;
        let asked: Vec<_> = links.into_iter().map(|link| { let read = run("github_pull_request", json!({ "repo": link.at.repo, "number": link.at.number }), cx); (link, read) }).collect();
        cx.spawn(async move |pulls, cx| {
            for (link, read) in asked {
                let read = answer::<PullRequestSnapshot>(read).await;
                let _ = pulls.update(cx, |pulls, cx| {
                    match read {
                        Ok(snapshot) => { pulls.errors.remove(&link.at.key()); let link = PullRequestLink { snapshot: Some(snapshot), checked_at: Some(now()), ..link }; pulls.repo.update(cx, |repo, cx| repo.add(vec![link], cx)); }
                        Err(why) => { pulls.errors.insert(link.at.key(), why.into()); }
                    }
                    cx.notify();
                });
            }
            let _ = pulls.update(cx, |pulls, cx| { pulls.checking = false; if std::mem::take(&mut pulls.again) { pulls.check(true, cx); } cx.notify(); });
        }).detach();
        cx.notify();
    }

    fn discover(&mut self, cx: &mut Context<Self>) {
        self.looked = now();
        let Some((remote, branch)) = self.target.clone() else { return };
        self.round += 1;
        let round = self.round;
        let read = run("github_branch_pull_requests", json!({ "cwd": self.repo.read(cx).cwd, "remote": remote, "branch": branch }), cx);
        cx.spawn(async move |pulls, cx| {
            let read = answer::<Option<BranchPullRequests>>(read).await;
            let _ = pulls.update(cx, |pulls, cx| if pulls.round == round { pulls.found = Some(read.map_err(Into::into)); cx.notify(); });
        }).detach();
    }

    fn link(&mut self, at: PullRequestRef, cx: &mut Context<Self>) {
        self.repo.update(cx, |repo, cx| repo.add(vec![PullRequestLink { at, source: LinkSource::Manual, snapshot: None, checked_at: None }], cx));
        self.beat(cx);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = PullRequestRef::parse(&self.address.read(cx).value()) else { self.wrong = Some("Pega una URL de pull request de github.com."); cx.notify(); return };
        if self.repo.read(cx).links.iter().any(|link| link.at.key() == at.key()) { self.wrong = Some("Esta PR ya está vinculada a este chat."); cx.notify(); return; }
        self.link(at, cx);
        (self.writing, self.wrong) = (false, None);
        self.address.update(cx, |address, cx| address.set_value("", window, cx));
        cx.notify();
    }

    fn card(&self, link: &PullRequestLink, first: bool, look: Look) -> Div {
        let small = || div().min_w_0().text_size(u(11.)).text_color(look.dim);
        let pull = link.snapshot.as_ref().map(|snapshot| &snapshot.pull);
        let (state, tone) = pull.map_or_else(|| (if self.checking { "Consultando…" } else { "Estado sin confirmar" }.into(), PullTone::Draft), |pull| pull.standing());
        let title = pull.map_or_else(|| link.at.repo.clone(), |pull| pull.title.clone());
        let url = link.at.url();
        let review = pull.and_then(|pull| match pull.review_decision.as_deref()? { "APPROVED" => Some("Aprobada"), "REVIEW_REQUIRED" => Some("Revisión pendiente"), "CHANGES_REQUESTED" => Some("Cambios solicitados"), _ => None });
        let count = |count: u32, one: &str, many: &str, ink: Hsla| (count > 0).then(|| div().text_color(ink).child(format!("{count} {}", if count == 1 { one } else { many })));
        let details = link.snapshot.as_ref().map(|snapshot| {
            let clash = snapshot.pull.state == "OPEN" && snapshot.mergeable.as_deref() == Some("CONFLICTING");
            small().flex().flex_wrap().gap_x(u(8.)).gap_y(u(4.)).children(review).when(clash, |row| row.child(div().text_color(look.danger).child("Conflictos")))
                .children(count(snapshot.checks.passing, "check aprobado", "checks aprobados", look.added)).children(count(snapshot.checks.failing, "check fallido", "checks fallidos", look.danger)).children(count(snapshot.checks.pending, "check pendiente", "checks pendientes", look.dim))
        });
        let wrong = self.errors.get(&link.at.key()).map(|why| failed(SharedString::from(format!("fallo-{}", link.at.key())), format!("{why}{}", link.checked_at.map(|at| format!(" Última consulta válida a las {}.", format_clock(at))).unwrap_or_default()), look).mt(u(4.)));
        div().flex().flex_col().min_w_0().gap(u(5.)).px(u(4.)).py(u(10.)).when(!first, |card| card.border_t_1().border_color(look.subtle)).text_size(u(13.))
            .child(div().flex().items_center().justify_between().gap(u(8.))
                .child(tip(press(SharedString::from(format!("abrir-{}", link.at.key())), format!("Abrir {} #{} en GitHub", link.at.repo, link.at.number), look), format!("Abrir {} #{} en GitHub", link.at.repo, link.at.number)).role(Role::Link).gap(u(6.)).min_h(u(24.)).rounded(u(4.)).text_color(look.accent_strong).font_family(MONO).hover(|link| link.underline()).child(format!("#{}", link.at.number)).child(icon("external", 12.)).on_click(move |_, _, cx| cx.open_url(&url)))
                .child(standing(state, match tone { PullTone::Open => look.added, PullTone::Merged => look.accent_strong, PullTone::Closed => look.removed, PullTone::Draft => look.muted }, look)))
            .child(div().min_w_0().font_weight(FontWeight::SEMIBOLD).child(title))
            .children(pull.map(|pull| small().truncate().font_family(MONO).child(format!("{} → {}", pull.head_ref_name, pull.base_ref_name))))
            .child(small().child(if link.source == LinkSource::Agent { "Creada en este chat" } else { "Vinculada al chat" })).children(details).children(wrong)
    }
}

/// Cómo está una solicitud o un espacio de trabajo.
pub(super) fn standing(text: impl Into<SharedString>, ink: Hsla, look: Look) -> Div { div().min_w_0().px(u(6.)).py(u(2.)).rounded(u(8.)).bg(look.surface).text_color(ink).truncate().child(text.into()) }

impl Render for Pulls {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        self.attend(cx);
        let links = self.repo.read(cx).links.clone();
        let stuck = self.checking || links.is_empty() && self.target.is_none();
        let open = self.writing;
        let refresh = if self.checking { div().size(u(28.)).flex().items_center().justify_center().child(scratch("leyendo-solicitudes", 13., look.muted, window, cx)).into_any_element() }
            else { off(icon_button("actualizar-solicitudes", "refresh", "Actualizar pull requests", 28., look), stuck).when(!stuck, |button| button.on_click(cx.listener(|pulls, _, _, cx| { pulls.check(true, cx); pulls.discover(cx); }))).into_any_element() };
        let empty_address = self.address.read(cx).value().trim().is_empty();
        let form = open.then(|| div().mt(u(8.)).flex().flex_col().gap(u(8.)).p(u(12.)).rounded(u(12.)).border_1().border_color(look.subtle).bg(look.inset).text_size(u(11.)).child("URL de la pull request")
            .child(field(&self.address, "URL de la pull request", look, window, cx)).children(self.wrong.map(|why| failed("url-no-valida", why, look)))
            .child(off(button("vincular-al-chat", "Vincular al chat", Kind::Primary, look), empty_address).when(!empty_address, |button| button.on_click(cx.listener(|pulls, _, window, cx| pulls.submit(window, cx))))));
        let cards = if links.is_empty() { empty("sin-solicitudes", "Este chat aún no tiene PR vinculadas.", look).px(u(4.)).py(u(12.)).into_any_element() }
            else { div().id("solicitudes").role(Role::List).aria_label("Pull requests de este chat").mt(u(8.)).flex().flex_col().children(links.iter().rev().enumerate().map(|(at, link)| self.card(link, at == 0, look))).into_any_element() };
        let near = match &self.found { Some(Ok(Some(found))) => found.pulls.iter().filter_map(|pull| Some((PullRequestRef::new(&found.repo, pull.number.into())?, pull.title.clone()))).filter(|(at, _)| links.iter().all(|link| link.at.key() != at.key())).collect(), _ => Vec::new() };
        let near = (!near.is_empty()).then(|| div().mt(u(12.)).flex().flex_col().gap(u(8.)).p(u(12.)).rounded(u(12.)).border_1().border_color(look.subtle).bg(look.inset).child(div().text_size(u(11.)).font_weight(FontWeight::MEDIUM).text_color(look.muted).child("PR de la rama actual"))
            .children(near.into_iter().map(|(at, title)| div().flex().items_center().justify_between().gap(u(8.)).child(div().min_w_0().truncate().text_size(u(11.)).child(format!("#{} {title}", at.number)))
                .child(button(SharedString::from(format!("vincular-{}", at.number)), "Vincular", Kind::Plain, look).aria_label(format!("Vincular PR #{} al chat", at.number)).on_click(cx.listener(move |pulls, _, _, cx| pulls.link(at.clone(), cx)))))));
        let lost = match &self.found { Some(Err(why)) if links.is_empty() => Some(framed(failed("fallo-de-solicitudes", why.clone(), look), look)), _ => None };
        div().id("panel-de-solicitudes").role(Role::TabPanel).aria_label("PRs").flex().flex_col().p(u(12.))
            .child(div().flex().items_center().justify_between().child(button("vincular-pr", "Vincular PR", Kind::Plain, look).aria_expanded(open).on_click(cx.listener(|pulls, _, window, cx| {
                (pulls.writing, pulls.wrong) = (!pulls.writing, None);
                if pulls.writing { let focus = pulls.address.focus_handle(cx); window.focus(&focus, cx); }
                cx.notify();
            }))).child(refresh)).children(form).child(cards).children(near).children(lost)
    }
}
