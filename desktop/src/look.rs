//! Los colores, las letras y los iconos de Trex: los mismos que `src/tokens.css`, con el tono, el acento y lo demás que se elige en
//! los ajustes. Con [`wear`] la ventana se viste con unos ajustes y con [`try_on`] se prueban sin guardarlos.
use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::{set_reduce_motion_preference, ReduceMotionPreference};
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{Root, Theme, ThemeMode, ThemeToken};
use gpui_kit::*;
use serde_json::{json, Map, Value};

use crate::memo::Memo;
use crate::theme::{Accent, Appearance, Backdrop, Design, Frame, Rgb, Scheme, Surfaces};
use crate::ui::{u, BASE};
use crate::{backdrop, link, over};

/// Letra de lectura, letra de estructura (horas, etiquetas, comandos) y letra del terminal.
pub const SANS: &str = "IBM Plex Sans";
pub const MONO: &str = "IBM Plex Mono";
pub const TERM: &str = "JetBrains Mono";

#[derive(Clone, Copy)]
pub struct Look {
    pub app: Hsla,
    pub sidebar: Hsla,
    pub surface: Hsla,
    pub elevated: Hsla,
    pub inset: Hsla,
    pub border: Hsla,
    pub strong: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub dim: Hsla,
    pub selected: Hsla,
    pub hover: Hsla,
    pub subtle: Hsla,
    pub accent: Hsla,
    pub accent_strong: Hsla,
    pub accent_ink: Hsla,
    pub accent_soft: Hsla,
    /// Los estados: el color de la letra y, en [`Tint`], el del fondo y el borde.
    pub ok: Hsla,
    pub warn: Hsla,
    pub danger: Hsla,
    pub info: Hsla,
    pub ok_tint: Tint,
    pub warn_tint: Tint,
    pub danger_tint: Tint,
    pub info_tint: Tint,
    pub danger_solid: Hsla,
    pub added: Hsla,
    pub removed: Hsla,
    pub added_back: Hsla,
    pub removed_back: Hsla,
    pub code: Hsla,
    /// El borde de las tarjetas, el de lo que flota y el relleno suave de los mensajes.
    pub edge: Hsla,
    pub floating: Hsla,
    pub fill: Hsla,
    /// Los tonos de los diagramas, en el orden de [`Look::tone`].
    tones: [Hsla; 5],
    pub paper: Hsla,
    pub ink: Hsla,
    pub dark: bool,
    /// El fondo y el borde de lo que está elegido.
    pub chosen: Hsla,
    pub chosen_edge: Hsla,
    /// Los fondos de la ventana, de la barra lateral y del área de trabajo. Con Mica o acrílico dejan ver lo de detrás; sin ellos son
    /// `app`, `sidebar` y nada.
    pub ground: Hsla,
    pub rail: Hsla,
    pub layer: Hsla,
    /// El marco de los paneles y los colores de los comandos.
    pub frame: Frame,
    pub scheme: &'static Scheme,
}

/// El color vivo de un estado con su fondo y su borde.
#[derive(Clone, Copy)]
pub struct Tint { pub solid: Hsla, pub back: Hsla, pub edge: Hsla }

fn tint(color: u32, back: f32, edge: f32) -> Tint { Tint { solid: hex(color), back: hex(color).opacity(back), edge: hex(color).opacity(edge) } }

impl Global for Look {}

fn hex(color: u32) -> Hsla { rgb(color).into() }

impl From<Rgb> for Hsla { fn from(color: Rgb) -> Self { hex(color.number()) } }

impl From<Hsla> for Rgb { fn from(color: Hsla) -> Self { let color = Rgba::from(color); Self([color.r, color.g, color.b].map(|part| (part * 255.).round() as u8)) } }

/// Los colores del código: los `--hl-*` de `src/tokens.css`.
fn inks(dark: bool) -> Arc<HighlightTheme> {
    let [comment, keyword, string, number, title, kind, attribute, tag, punctuation] = if dark {
        ["#837b66", "#cf8a6e", "#a3ba80", "#d9a23f", "#88a7cb", "#d8b66c", "#80b7a8", "#dc7a65", "#a39b86"]
    } else {
        ["#7a725d", "#9a4a2e", "#4a6a2a", "#8a5a08", "#2f5d8f", "#7a5a10", "#1f6b5c", "#a33a28", "#5e5748"]
    };
    let mut syntax = serde_json::Map::new();
    let mut paint = |color: &str, names: &[&str]| for name in names { syntax.insert((*name).into(), json!({ "color": color })); };
    paint(keyword, &["keyword", "preproc"]);
    paint(string, &["string", "string.regex", "string.special", "text.literal"]);
    paint(number, &["number", "boolean", "constant", "string.escape", "string.special.symbol"]);
    paint(title, &["function", "title"]);
    paint(kind, &["type", "constructor", "enum", "variant"]);
    paint(attribute, &["attribute", "property", "label"]);
    paint(tag, &["tag", "tag.doctype"]);
    paint(punctuation, &["punctuation", "punctuation.bracket", "punctuation.delimiter", "punctuation.list_marker", "punctuation.special", "operator"]);
    for name in ["comment", "comment.doc"] { syntax.insert(name.into(), json!({ "color": comment, "font_style": "italic" })); }
    let theme = json!({ "name": "Trex", "appearance": if dark { "dark" } else { "light" }, "style": { "syntax": syntax } });
    serde_json::from_value(theme).map(Arc::new).unwrap_or_else(|_| if dark { HighlightTheme::default_dark() } else { HighlightTheme::default_light() })
}

impl Look {
    /// Los colores de un diseño. `clear` es si la ventana deja ver lo de detrás. Los estados, los cambios de los archivos, los
    /// diagramas y los asistentes no dependen del tono ni del acento.
    pub fn new(design: &Design, dark: bool, clear: bool) -> Self {
        let surfaces = Surfaces::toned(dark, design.hue, design.tint);
        let accent = Accent::on(design.accent, &surfaces, dark);
        let [app, sidebar, surface, text, solid, strong] = [surfaces.app, surfaces.sidebar, surfaces.surface, surfaces.text, accent.solid, accent.strong].map(Hsla::from);
        let one = |night: u32, day: u32| hex(if dark { night } else { day });
        let [added, removed] = [one(0x32ff6a, 0x00752a), one(0xff5c63, 0xd30024)];
        let changed = if dark { 0.1 } else { 0.07 };
        Self {
            app, sidebar, surface, elevated: surfaces.elevated.into(), inset: surfaces.inset.into(), border: surfaces.border.into(), strong: surfaces.strong.into(),
            text, muted: surfaces.muted.into(), dim: surfaces.dim.into(), selected: surfaces.selected.into(), hover: text.opacity(0.05), subtle: text.opacity(if dark { 0.07 } else { 0.08 }),
            accent: solid, accent_strong: strong, accent_ink: accent.ink.into(), accent_soft: solid.opacity(if dark { 0.16 } else { 0.1 }),
            ok: one(0x98cba8, 0x24593a), warn: one(0xe6bd6a, 0x735008), danger: one(0xec8a77, 0x8f3322), info: one(0xa3bddb, 0x284d7a),
            ok_tint: if dark { tint(0x7db58f, 0.1, 0.3) } else { tint(0x2c6c45, 0.09, 0.28) }, warn_tint: if dark { tint(0xd9a23f, 0.1, 0.32) } else { tint(0x8a6208, 0.09, 0.3) },
            danger_tint: if dark { tint(0xe0674f, 0.1, 0.32) } else { tint(0xa8402c, 0.08, 0.28) }, info_tint: if dark { tint(0x84a3c8, 0.1, 0.3) } else { tint(0x345f93, 0.08, 0.26) },
            danger_solid: one(0xb8442f, 0xa8402c), added, removed, added_back: added.opacity(changed), removed_back: removed.opacity(changed),
            code: if dark { sidebar } else { surfaces.inset.mix(surfaces.app, 0.55).into() }, edge: text.opacity(0.1), floating: text.opacity(0.16), fill: text.opacity(0.05),
            tones: if dark { [0x64dac7, 0xffba70, 0x96baff, 0xfa9cae, 0xc5acff] } else { [0x00786c, 0x995209, 0x345cba, 0xac3552, 0x7350aa] }.map(hex), paper: one(0x26231f, 0xf3ecdb), ink: one(0xeadfca, 0x302d26),
            dark,
            chosen: strong.opacity(0.12), chosen_edge: strong.opacity(0.42),
            ground: if clear { app.opacity(f32::from(design.material) / 100.) } else { app }, rail: if clear { transparent_black() } else { sidebar },
            layer: if !clear { transparent_black() } else if dark { text.opacity(0.025) } else { surface.opacity(0.5) },
            frame: design.frame, scheme: design.scheme,
        }
    }

    pub fn of(cx: &App) -> Self { *cx.global::<Self>() }

    /// El tono de un paso de un diagrama; sin color propio le toca uno según su sitio.
    pub fn tone(&self, name: Option<&str>, at: usize) -> Hsla {
        let named = name.and_then(|name| ["mint", "gold", "blue", "rose", "violet"].iter().position(|tone| *tone == name));
        self.tones[named.unwrap_or(at % self.tones.len())]
    }

    /// Pasa a oscuro o a claro y lo guarda en los ajustes, como el botón de la barra lateral.
    pub fn set(dark: bool, cx: &mut App) {
        cx.default_global::<Worn>().saved.appearance = if dark { Appearance::Dark } else { Appearance::Light };
        put_on(cx);
        if !cx.has_global::<link::Link>() { return; }
        let answer = link::ask("desk.settings", json!({ "changes": { "appearance": if dark { "dark" } else { "light" } } }), cx);
        cx.spawn(async move |cx| if let Ok(Err(why)) = answer.await { cx.update(|cx| over::say(why, cx)); }).detach();
    }

    /// Lleva los colores y las letras a los componentes de la biblioteca.
    fn dress(self, design: &Design, clear: bool, zoom: u16, cx: &mut App) {
        cx.set_global(self);
        let (look, dark) = (self, self.dark);
        if !cx.has_global::<Theme>() || Theme::global(cx).mode.is_dark() != dark { Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx); }
        Theme::update(cx, |theme| {
            theme.highlight_theme = inks(dark);
            theme.font_family = SANS.into();
            // Todas las medidas salen de este tamaño: cambiarlo es acercar o alejar la interfaz entera.
            theme.font_size = px(BASE * f32::from(zoom) / 100.);
            theme.mono_font_family = MONO.into();
            theme.mono_font_size = px(13. * f32::from(zoom) / 100.);
            theme.radius = px(10.);
            theme.radius_lg = px(12.);
            theme.focus_ring = false;
            theme.scrollbar_mode = if design.hide_bars { ScrollbarMode::Scrolling } else { ScrollbarMode::Always };
            let colors = &mut theme.colors;
            (colors.background, colors.foreground, colors.border) = (look.app, look.text, look.border);
            (colors.muted, colors.muted_foreground) = (look.code, look.muted);
            (colors.accent, colors.accent_foreground) = (look.inset, look.text);
            (colors.primary, colors.primary_foreground, colors.primary_hover, colors.primary_active) = (look.accent, look.accent_ink, look.accent_strong, look.accent);
            (colors.link, colors.link_hover, colors.link_active) = (look.accent_strong, look.accent, look.accent);
            (colors.popover, colors.popover_foreground) = (look.elevated, look.text);
            (colors.caret, colors.ring, colors.input) = (look.text, look.accent_strong, look.border);
            colors.selection = look.accent.opacity(0.3);
            colors.overlay = if dark { look.sidebar.opacity(0.72) } else { look.text.opacity(0.34) };
            (colors.scrollbar, colors.scrollbar_thumb, colors.scrollbar_thumb_hover) = (transparent_black(), look.strong, look.dim);
            (colors.table_head, colors.table_head_foreground, colors.table_row_border) = (look.surface, look.muted, look.border);
            // Lo que la biblioteca pinta detrás de la ventana: nada si hay que ver a través.
            theme.tokens.background = ThemeToken::new(look.app, if clear { transparent_black() } else { look.app }.into());
        });
    }
}

// --- Con qué está vestida la ventana ---------------------------------------------------------

/// Los tamaños de la interfaz, en tanto por ciento.
pub const ZOOMS: [u16; 9] = [70, 80, 90, 100, 110, 120, 130, 140, 150];
const USUAL_ZOOM: u16 = 100;
/// Con las ruedas finas y los gestos llegan muchos pasos seguidos: solo cuenta uno de cada vez.
const BETWEEN: Duration = Duration::from_millis(80);

/// Lo que está puesto: el diseño, si es el oscuro, el fondo de la ventana y el tamaño.
#[derive(Clone, Copy, PartialEq)]
struct Wearing { design: Design, dark: bool, backdrop: Backdrop, zoom: u16 }

struct Worn { saved: Design, trying: Option<Design>, zoom: u16, on: Option<Wearing>, turned: Option<Instant> }

impl Global for Worn {}

impl Default for Worn { fn default() -> Self { Self { saved: Design::read(&Map::new()), trying: None, zoom: USUAL_ZOOM, on: None, turned: None } } }

/// Viste la ventana con los ajustes guardados. Se puede llamar cada vez que llega algo del servidor: si nada cambió, no hace nada.
pub fn wear(settings: &Map<String, Value>, cx: &mut App) { cx.default_global::<Worn>().saved = Design::read(settings); put_on(cx); }

/// Prueba unos ajustes sin guardarlos, por encima de los guardados. `None` vuelve a los guardados.
pub fn try_on(settings: Option<&Map<String, Value>>, cx: &mut App) { cx.default_global::<Worn>().trying = settings.map(Design::read); put_on(cx); }

/// El tamaño de la interfaz.
pub fn zoom(cx: &App) -> u16 { cx.try_global::<Worn>().map_or(USUAL_ZOOM, |worn| worn.zoom) }

/// Cambia el tamaño de la interfaz y lo recuerda en este equipo.
pub fn set_zoom(zoom: u16, cx: &mut App) {
    if !ZOOMS.contains(&zoom) { return; }
    cx.default_global::<Worn>().zoom = zoom;
    Memo::set("zoom", zoom.into(), cx);
    put_on(cx);
}

/// Ctrl y la rueda cambian el tamaño, esté donde esté el ratón. Es un elemento que no se ve: basta con ponerlo una vez en la ventana.
pub fn wheel() -> impl IntoElement {
    canvas(|_, _, _| {}, |_, _, window, _| window.on_mouse_event(|event: &ScrollEvent, phase, _, cx| {
        let by = event.delta.pixel_delta(px(20.)).y;
        if phase != DispatchPhase::Capture || !event.modifiers.secondary(cx) || by == px(0.) { return; }
        cx.stop_propagation();
        let (now, worn) = (Instant::now(), cx.default_global::<Worn>());
        if worn.turned.is_some_and(|turned| now - turned < BETWEEN) { return; }
        worn.turned = Some(now);
        let to = if by > px(0.) { worn.zoom + 10 } else { worn.zoom - 10 };
        set_zoom(to, cx);
    })).absolute().size_0()
}

fn put_on(cx: &mut App) {
    let system = matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
    let worn = cx.default_global::<Worn>();
    let design = worn.trying.unwrap_or(worn.saved);
    let dark = match design.appearance { Appearance::Dark => true, Appearance::Light => false, Appearance::System => system };
    let wearing = Wearing { design, dark, backdrop: if design.glass { backdrop::possible(design.backdrop) } else { Backdrop::Solid }, zoom: worn.zoom };
    if worn.on == Some(wearing) { return; }
    worn.on = Some(wearing);
    let clear = wearing.backdrop != Backdrop::Solid;
    Look::new(&design, dark, clear).dress(&design, clear, wearing.zoom, cx);
    tell_phones(cx);
    set_reduce_motion_preference(if design.still { ReduceMotionPreference::Reduce } else { ReduceMotionPreference::System }, cx);
    // La ventana que pidió el cambio está ocupada hasta que acabe.
    cx.defer(move |cx| for window in cx.windows() { let _ = window.update(cx, |_, window, _| backdrop::put(window, wearing.backdrop, dark)); });
}

/// Los colores que usan los móviles para verse como esta ventana: los nombres son los de `src/remoteTheme.ts`. No se calculan otra vez allí.
fn for_phones(look: &Look) -> Value {
    let colors = [("app", look.app), ("sidebar", look.sidebar), ("surface", look.surface), ("elevated", look.elevated), ("inset", look.inset), ("selected", look.selected), ("border", look.border),
        ("borderStrong", look.strong), ("text", look.text), ("muted", look.muted), ("dim", look.dim), ("accent", look.accent), ("accentText", look.accent_strong), ("accentInk", look.accent_ink)];
    let colors: Map<String, Value> = colors.into_iter().map(|(name, color)| (name.into(), Rgb::from(color).name().into())).collect();
    json!({ "mode": if look.dark { "dark" } else { "light" }, "colors": colors })
}

/// Se los manda al servidor de este equipo, que es el que atiende a los móviles. Al cambiar y en cada conexión nueva: no los guarda.
pub fn tell_phones(cx: &App) {
    if let (Some(look), Some(link)) = (cx.try_global::<Look>(), cx.try_global::<link::Link>()) { drop(link.ask_to(None, "desk.run", json!({ "command": "remote_publish_theme", "args": { "theme": for_phones(look) } }))); }
}

/// Un icono de Trex, con el color del texto que lo rodea si no se le da otro.
#[derive(IntoElement)]
pub struct Icon { path: SharedString, style: StyleRefinement, turn: Option<Transformation> }

pub fn icon(name: &str, size: f32) -> Icon { Icon { path: format!("trex/{name}.svg").into(), style: StyleRefinement::default().size(u(size)).flex_none(), turn: None } }

impl Icon { pub fn with_transformation(mut self, turn: Transformation) -> Self { self.turn = Some(turn); self } }

impl Styled for Icon { fn style(&mut self) -> &mut StyleRefinement { &mut self.style } }

impl RenderOnce for Icon {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let mut mark = svg().path(self.path).text_color(window.text_style().color);
        mark.style().refine(&self.style);
        match self.turn { Some(turn) => mark.with_transformation(turn), None => mark }
    }
}

macro_rules! files { ($folder:literal, $($name:literal),* $(,)?) => { &[$(($name, include_bytes!(concat!("../assets/", $folder, "/", $name)).as_slice())),*] }; }

const ICONS: &[(&str, &[u8])] = files!("icons",
    "alert.svg", "antigravity.svg", "bars.svg", "beaker.svg", "arrow-down.svg", "arrow-right.svg", "arrow-up.svg", "asterisk.svg", "bell.svg", "bolt.svg", "branch.svg", "camera.svg", "camp.svg", "check.svg", "chevron.svg",
    "close.svg", "code.svg", "compact.svg", "compare.svg", "collapse-right.svg", "copy.svg", "cursor.svg", "desktop.svg", "dot.svg", "download.svg", "ellipsis.svg", "error.svg", "exclamation.svg", "external.svg", "file.svg",
    "filter.svg", "folder-fill.svg", "folder-plus.svg", "folder.svg", "gauge.svg", "gauge-low.svg", "gauge-mid.svg", "gear.svg", "globe.svg", "grid.svg", "history.svg", "image.svg", "info.svg", "inspect.svg", "keyboard.svg", "layout.svg",
    "lines.svg", "list.svg", "map.svg", "maximize.svg", "memory.svg", "mic.svg", "minimize.svg", "minus.svg", "mobile.svg", "moon.svg", "office.svg", "panel.svg", "paperclip.svg",
    "pencil.svg", "phone.svg", "plan-back.svg", "plan-both.svg", "plan-expand.svg", "plan-focus.svg", "plan-go.svg", "plan-map.svg", "plan-paper.svg", "plus.svg", "pointer.svg", "power.svg", "profiles.svg", "question.svg", "refresh.svg", "restore.svg", "rotate.svg", "scratch-0.svg", "scratch-1.svg", "scratch-2.svg",
    "scratch-3.svg", "scratch-4.svg", "scratch-5.svg", "scratch-6.svg", "scratch-7.svg", "scratch-8.svg", "search.svg", "sessions.svg", "settings.svg", "shield-alert.svg", "shield.svg", "sound.svg", "muted.svg",
    "spark.svg", "split.svg", "split-rows.svg", "star.svg", "starburst.svg", "stop.svg", "sun.svg", "system.svg", "tablet.svg", "target.svg", "terminal.svg", "trash.svg", "trex-bone.svg", "trex-eye.svg",
    "trex-shade.svg", "triangle.svg", "wrench.svg",
);

const FONTS: &[(&str, &[u8])] = files!("fonts", "IBMPlexSans-Regular.otf", "IBMPlexSans-Medium.otf", "IBMPlexSans-SemiBold.otf", "IBMPlexSans-Bold.otf", "IBMPlexSans-Italic.otf",
    "IBMPlexMono-Regular.otf", "IBMPlexMono-Medium.otf", "IBMPlexMono-SemiBold.otf", "JetBrainsMono-Regular.ttf", "JetBrainsMono-Bold.ttf");

/// Los iconos de Trex y, para sus componentes, los de la biblioteca.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(name) = path.strip_prefix("trex/") { return Ok(ICONS.iter().find(|(file, _)| *file == name).map(|(_, data)| Cow::Borrowed(*data))); }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> { gpui_kit::assets::Assets.list(path) }
}

pub fn install(cx: &mut App) {
    if let Err(error) = cx.text_system().add_fonts(FONTS.iter().map(|(_, data)| Cow::Borrowed(*data)).collect()) { eprintln!("Las letras de Trex no se cargaron: {error}"); }
    put_on(cx);
    // Los recuerdos de la ventana se leen después de esto y antes de abrirla.
    cx.defer(|cx| if let Some(zoom) = Memo::get("zoom", cx).and_then(|zoom| u16::try_from(zoom.as_u64()?).ok()).filter(|zoom| ZOOMS.contains(zoom)) { cx.default_global::<Worn>().zoom = zoom; put_on(cx); });
    cx.observe_new::<Root>(|_, window, cx| {
        let Some(window) = window else { return };
        if let Some(on) = cx.global::<Worn>().on { backdrop::put(window, on.backdrop, on.dark); }
        window.observe_window_appearance(|_, cx| put_on(cx)).detach();
    }).detach();
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_phones_get_every_color_they_ask_for() {
        // Los que conocen la página del móvil y la app del iPhone.
        let mut asked = trex_engine::chat::remote::THEME_COLORS.map(|(name, _)| name);
        for dark in [true, false] {
            let told = for_phones(&Look::new(&Design::read(&Map::new()), dark, false));
            let colors = told["colors"].as_object().unwrap();
            let mut names: Vec<&str> = colors.keys().map(String::as_str).collect();
            names.sort_unstable();
            asked.sort_unstable();
            assert_eq!((names.as_slice(), &told["mode"]), (asked.as_slice(), &json!(if dark { "dark" } else { "light" })));
            assert!(colors.values().all(|color| color.as_str().is_some_and(|color| color.len() == 7 && color.starts_with('#'))), "{told}");
        }
    }
}
