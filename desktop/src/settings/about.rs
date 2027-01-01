//! Acerca de trex: su versión, dónde guarda los ajustes y las versiones de Claude Code y Codex, que se actualizan desde aquí. De
//! `SettingsPanel.tsx`.
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};
use trex_engine::chat::format::format_clock;

use super::draft::Draft;
use super::parts;
use crate::link;
use crate::look::{icon, Look, MONO};
use crate::sidebar::skull;
use crate::ui::{copy_button, off, u, Kind};
use crate::updates::{self, Updates, CLIS};

pub struct About { draft: Entity<Draft>, app: Option<Value>, updates: Option<Entity<Updates>> }

impl About {
    pub fn new(draft: Entity<Draft>, cx: &mut Context<Self>) -> Self {
        let app = link::run("app_info", json!({}), cx);
        cx.spawn(async move |page, cx| if let Ok(Ok(app)) = app.await { let _ = page.update(cx, |page: &mut Self, cx| { page.app = Some(app); cx.notify(); }); }).detach();
        let updates = updates::of(cx);
        if let Some(updates) = &updates {
            cx.observe(updates, |_, _, cx| cx.notify()).detach();
            if updates.read(cx).at.is_none() { updates.update(cx, |updates, cx| updates.check(cx)); }
        }
        Self { draft, app: None, updates }
    }

    fn cli(&self, at: usize, look: Look, cx: &App) -> Option<Div> {
        let (cli, shared) = (&CLIS[at], self.updates.clone()?);
        let updates = shared.read(cx);
        let (info, installed, updating, next, published) = (updates.info(at), updates.installed(at), updates.is_updating(cli.kind), updates.next(at), updates.published(cli.kind).is_some());
        let text = |name: &str| info.and_then(|info| info[name].as_str()).map(String::from);
        let found = info.is_some_and(|info| info["found"] == true);
        let state = if info.is_none() { "Comprobando…".into() } else if !found { "No instalado".into() } else {
            format!("Versión {}{}", installed.or_else(|| text("version")).unwrap_or_else(|| "desconocida".into()), text("source").map(|source| format!(" · {source}")).unwrap_or_default())
        };
        let side = match next {
            Some(latest) => off(parts::action(SharedString::from(format!("actualizar-{}", cli.kind.id())), None, if updating { "Actualizando…".into() } else { format!("Actualizar a {latest}") }, Kind::Primary, look), updating)
                .when(!updating, |button| { let shared = shared.clone(); button.on_click(move |_, _, cx| shared.update(cx, |updates, cx| updates.run(cli.kind, cx))) }).into_any_element(),
            None => div().text_size(u(11.)).text_color(look.dim).child(if found && published { "Al día" } else { "" }).into_any_element(),
        };
        Some(div().flex().flex_wrap().items_center().gap(u(10.)).p(u(14.)).when(at > 0, |row| row.border_t_1().border_color(look.edge)).child(icon(cli.mark, 16.).text_color(look.muted))
            .child(div().flex_1().min_w(u(120.)).flex().flex_col().gap(u(2.)).text_size(u(11.)).child(div().text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(look.text).child(cli.name)).child(div().text_color(look.muted).child(state))
                .children(text("path").map(|path| div().truncate().font_family(MONO).text_color(look.dim).child(path))))
            .child(side))
    }
}

impl Render for About {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let app = |name: &str| self.app.as_ref().and_then(|app| app[name].as_str()).map(String::from);
        let detail = |name: &'static str, value: Option<String>| div().flex().gap(u(12.)).text_size(u(12.)).line_height(relative(1.5)).child(div().flex_none().w(u(92.)).text_color(look.dim).child(name)).child(div().flex_1().min_w_0().child(value.unwrap_or_else(|| "No disponible".into())));
        let brand = div().flex().items_center().gap(u(14.)).child(skull(48., look)).child(div().text_size(u(24.)).font_weight(FontWeight::SEMIBOLD).child("trex"));
        let config = app("configPath");
        let path = div().flex().items_start().gap(u(8.)).p(u(12.)).rounded(u(12.)).border_1().border_color(look.edge)
            .child(div().flex_1().min_w_0().font_family(MONO).text_size(u(11.)).line_height(relative(1.7)).text_color(look.muted).child(config.clone().unwrap_or_else(|| "Ruta no disponible".into())))
            .children(config.map(|config| copy_button("copiar-ruta", config.into(), "Copiar ruta", 24., look, window, cx)));
        let file = parts::block(look).p(u(16.)).rounded(u(20.)).bg(look.fill).child(parts::head("Archivo de configuración", None, look, window, cx)).child(path);
        let (checking, at) = self.updates.as_ref().map_or((false, None), |updates| { let updates = updates.read(cx); (updates.checking, updates.at) });
        let search = off(parts::action("buscar-actualizaciones", None, if checking { "Buscando…" } else { "Buscar actualizaciones" }, Kind::Plain, look), checking).when(!checking, |button| button.on_click(cx.listener(|page, _, _, cx| if let Some(updates) = &page.updates { updates.update(cx, |updates, cx| updates.check(cx)); })));
        let rows = [self.cli(0, look, cx), self.cli(1, look, cx)];
        let updates = parts::block(look).child(div().flex().flex_wrap().items_center().gap(u(12.)).child(parts::head("Claude Code y Codex", None, look, window, cx).w_auto().flex_1()).child(search))
            .child(div().flex().flex_col().rounded(u(20.)).border_1().border_color(look.edge).bg(look.fill).children(rows.into_iter().flatten()))
            .children(at.map(|at| div().text_size(u(11.)).text_color(look.dim).child(format!("Comprobado a las {}", format_clock(at)))));
        div().flex().flex_col().gap(u(24.)).child(parts::spot("version", &self.draft, look, brand, cx)).child(div().flex().flex_col().gap(u(12.)).child(detail("Versión", app("version"))).child(detail("Plataforma", app("platform"))))
            .child(parts::spot("config", &self.draft, look, file, cx)).child(parts::spot("updates", &self.draft, look, updates, cx))
    }
}
