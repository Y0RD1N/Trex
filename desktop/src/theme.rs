//! Los colores antes de pintarlos: el tono de las superficies, el acento que siempre se lee y las combinaciones del terminal. De
//! `src/palettes.ts`, `src/visualDesign.ts`, `src/accentColor.ts` y `applyAccent` en `src/api.ts`, con las mismas cuentas.
use serde_json::{Map, Value};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgb(pub [u8; 3]);

pub const BLACK: Rgb = Rgb([0, 0, 0]);
pub const WHITE: Rgb = Rgb([255, 255, 255]);
/// La tinta que va sobre un acento claro.
const INK: Rgb = Rgb([11, 14, 19]);

pub const fn hex(color: u32) -> Rgb { Rgb([(color >> 16) as u8, (color >> 8) as u8, color as u8]) }

impl Rgb {
    /// Acepta `#abc` y `#aabbcc`, con o sin almohadilla.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        let digits = text.strip_prefix('#').unwrap_or(text);
        if !digits.chars().all(|digit| digit.is_ascii_hexdigit()) { return None; }
        let whole = match digits.len() { 3 => digits.chars().flat_map(|digit| [digit, digit]).collect(), 6 => digits.to_string(), _ => return None };
        u32::from_str_radix(&whole, 16).ok().map(hex)
    }

    pub fn number(self) -> u32 { self.0.iter().fold(0, |all, channel| all << 8 | u32::from(*channel)) }
    pub fn name(self) -> String { format!("#{:06x}", self.number()) }

    /// La luminancia de las normas de accesibilidad.
    pub fn luminance(self) -> f64 { luminance(self.0.map(f64::from)) }

    /// Cuánto se distinguen dos colores, de 1 a 21.
    pub fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// Mezcla con otro: 0 es este y 1 el otro.
    pub fn mix(self, other: Self, amount: f64) -> Self {
        let amount = amount.clamp(0., 1.);
        Self(std::array::from_fn(|at| { let (a, b) = (f64::from(self.0[at]), f64::from(other.0[at])); (a + (b - a) * amount).round() as u8 }))
    }

    /// Lo acerca al blanco o al negro lo justo para que se distinga del fondo.
    fn nudge(self, back: Self, least: f64, toward: Self, start: f64) -> Self {
        let mut amount = start;
        let mut result = self.mix(toward, start);
        while result.contrast(back) < least && amount < 1. { amount = (amount + 0.04).min(1.); result = self.mix(toward, amount); }
        result
    }

    /// El texto que mejor se lee encima.
    pub fn ink(self) -> Self { if INK.contrast(self) >= WHITE.contrast(self) { INK } else { WHITE } }
}

fn luminance(channels: [f64; 3]) -> f64 {
    let [r, g, b] = channels.map(|value| { let c = value / 255.; if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

// --- El tono de las superficies --------------------------------------------------------------

/// Los fondos, los bordes y los textos de la interfaz.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Surfaces { pub app: Rgb, pub sidebar: Rgb, pub surface: Rgb, pub elevated: Rgb, pub inset: Rgb, pub border: Rgb, pub strong: Rgb, pub text: Rgb, pub muted: Rgb, pub dim: Rgb, pub selected: Rgb }

/// «Sedimento» para el modo oscuro y «hueso» para el claro.
const DARK: Surfaces = Surfaces { app: hex(0x16130e), sidebar: hex(0x110f0b), surface: hex(0x1c1913), elevated: hex(0x221e17), inset: hex(0x29241b), border: hex(0x342f24), strong: hex(0x4b4434), text: hex(0xe8e0cc), muted: hex(0xb0a791), dim: hex(0x968e7a), selected: hex(0x2a251c) };
const LIGHT: Surfaces = Surfaces { app: hex(0xf2ede0), sidebar: hex(0xeae4d2), surface: hex(0xf7f3e8), elevated: hex(0xfaf7ee), inset: hex(0xe5decb), border: hex(0xd4ccb5), strong: hex(0xb4aa8f), text: hex(0x1e1a13), muted: hex(0x5a5345), dim: hex(0x615948), selected: hex(0xddd5bf) };

const BASE_HUE: u16 = 40;
const BASE_TINT: u16 = 100;

impl Surfaces {
    /// Las de un tono. Cada color conserva su luminancia y solo cambia de matiz y de intensidad, así que se lee igual en cualquiera.
    pub fn toned(dark: bool, hue: u16, tint: u16) -> Self {
        let base = if dark { DARK } else { LIGHT };
        if (hue, tint) == (BASE_HUE, BASE_TINT) { return base; }
        let (hue, strength) = (f64::from(hue % 360), f64::from(tint.min(100)) / 100.);
        let of = |color: Rgb| with_luminance(hue, saturation(color) * strength, color.luminance());
        Self { app: of(base.app), sidebar: of(base.sidebar), surface: of(base.surface), elevated: of(base.elevated), inset: of(base.inset), border: of(base.border), strong: of(base.strong), text: of(base.text), muted: of(base.muted), dim: of(base.dim), selected: of(base.selected) }
    }

    /// El peor fondo para leer el acento: el más claro en oscuro y el más oscuro en claro.
    fn floor(&self, dark: bool) -> Rgb {
        let mut all = [self.sidebar, self.surface, self.elevated, self.inset, self.selected];
        all.sort_by(|a, b| a.luminance().total_cmp(&b.luminance()));
        all[if dark { 4 } else { 0 }]
    }
}

fn saturation(color: Rgb) -> f64 {
    let (high, low) = (f64::from(*color.0.iter().max().unwrap_or(&0)) / 255., f64::from(*color.0.iter().min().unwrap_or(&0)) / 255.);
    if high == low { 0. } else { (high - low) / (1. - (high + low - 1.).abs()) }
}

fn from_hsl(hue: f64, saturation: f64, lightness: f64) -> [f64; 3] {
    let chroma = (1. - (2. * lightness - 1.).abs()) * saturation;
    let (x, rest) = (chroma * (1. - ((hue / 60.) % 2. - 1.).abs()), lightness - chroma / 2.);
    sector(hue, chroma, x).map(|channel| (channel + rest) * 255.)
}

fn sector(hue: f64, chroma: f64, x: f64) -> [f64; 3] {
    match (hue / 60.) as u8 { 0 => [chroma, x, 0.], 1 => [x, chroma, 0.], 2 => [0., chroma, x], 3 => [0., x, chroma], 4 => [x, 0., chroma], _ => [chroma, 0., x] }
}

/// El color de ese matiz y esa intensidad que tiene justo la luminancia pedida.
fn with_luminance(hue: f64, saturation: f64, target: f64) -> Rgb {
    let (mut low, mut high) = (0., 1.);
    for _ in 0..26 {
        let middle = (low + high) / 2.;
        if luminance(from_hsl(hue, saturation, middle)) < target { low = middle; } else { high = middle; }
    }
    Rgb(from_hsl(hue, saturation, (low + high) / 2.).map(|channel| channel.clamp(0., 255.).round() as u8))
}

// --- El acento -------------------------------------------------------------------------------

/// El acento elegido, ajustado para que se vea sobre las superficies: el de los rellenos, el de los textos y la tinta de encima.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Accent { pub solid: Rgb, pub over: Rgb, pub strong: Rgb, pub ink: Rgb }

impl Accent {
    pub fn on(chosen: Rgb, surfaces: &Surfaces, dark: bool) -> Self {
        let toward = if dark { WHITE } else { BLACK };
        let solid = chosen.nudge(surfaces.app, 2., toward, 0.);
        Self { solid, over: solid.mix(toward, 0.08), strong: solid.nudge(surfaces.floor(dark), 4.5, toward, if dark { 0.12 } else { 0.26 }), ink: solid.ink() }
    }
}

/// Un color como lo lleva el plano del selector: matiz en grados y lo demás de 0 a 1.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Hsv { pub hue: f64, pub saturation: f64, pub value: f64 }

impl Hsv {
    /// Un gris no tiene matiz y el negro tampoco intensidad: se conservan los de antes para poder volver por el mismo camino.
    pub fn of(color: Rgb, before: Option<Self>) -> Self {
        let [r, g, b] = color.0.map(f64::from);
        let max = r.max(g).max(b);
        let delta = max - r.min(g).min(b);
        let turn = if max == r { g - b } else if max == g { b - r + 2. * delta } else { r - g + 4. * delta };
        Self { hue: if delta > 0. { (turn * 60. / delta + 360.) % 360. } else { before.map_or(0., |before| before.hue) }, saturation: if max > 0. { delta / max } else { before.map_or(0., |before| before.saturation) }, value: max / 255. }
    }

    pub fn rgb(self) -> Rgb {
        let hue = self.hue % 360.;
        let chroma = self.value * self.saturation;
        let x = chroma * (1. - ((hue / 60.) % 2. - 1.).abs());
        Rgb(sector(hue, chroma, x).map(|channel| ((channel + self.value - chroma) * 255.).round() as u8))
    }

    /// Los canales HSL, en grados y porcentajes.
    pub fn hsl(self) -> [f64; 3] {
        let light = self.value * (1. - self.saturation / 2.);
        let range = light.min(1. - light);
        [self.hue, if range > 0. { (self.value - light) / range * 100. } else { 0. }, light * 100.]
    }

    pub fn from_hsl([hue, saturation, light]: [f64; 3]) -> Self {
        let value = (light + saturation / 100. * light.min(100. - light)) / 100.;
        Self { hue, saturation: if value > 0. { 2. * (1. - light / 100. / value) } else { 0. }, value }
    }
}

// --- Las combinaciones del terminal ----------------------------------------------------------

/// Los dieciséis colores de los comandos. El fondo y el texto son los de la interfaz.
#[derive(PartialEq, Eq, Debug)]
pub struct Scheme { pub id: &'static str, pub name: &'static str, pub detail: &'static str, dark: [u32; 16], light: [u32; 16] }

impl Scheme { pub fn inks(&self, dark: bool) -> &[u32; 16] { if dark { &self.dark } else { &self.light } } }

pub static SCHEMES: [Scheme; 4] = [
    Scheme { id: "trex", name: "Grafito", detail: "Neutro y cálido",
        dark: [0x2b3340, 0xf2687f, 0x7fd962, 0xe6b455, 0x6cb6ff, 0xc58af9, 0x56d4dd, 0xc8ccd4, 0x6f7a8c, 0xff8095, 0x9ae86e, 0xf5cd7c, 0x8ec7ff, 0xd8a6ff, 0x7ee2ea, 0xf2f4f8],
        light: [0x24292f, 0xcf222e, 0x197a35, 0x8e5f00, 0x0965d1, 0x7d4dd6, 0x19757b, 0x6b7280, 0x57606a, 0xa40e26, 0x116329, 0x7d4e00, 0x0550ae, 0x6639ba, 0x0f6672, 0x12161c] },
    Scheme { id: "ocean", name: "Océano", detail: "Azules profundos",
        dark: [0x26364a, 0xf28b9b, 0x8bd5a2, 0xe8c77c, 0x82b5ff, 0xc1a4ef, 0x7ad5e4, 0xc7d5e8, 0x8da4c3, 0xffacb9, 0xb0ecc3, 0xffe09e, 0xa8cdff, 0xdac5ff, 0xa1e9f2, 0xf2f7ff],
        light: [0x23354e, 0xb53654, 0x237649, 0x8c630b, 0x2459af, 0x7850a7, 0x1a7382, 0x66778c, 0x526780, 0x98263f, 0x175c36, 0x745000, 0x174894, 0x613d91, 0x0c5a67, 0x142840] },
    Scheme { id: "forest", name: "Bosque", detail: "Verdes tranquilos",
        dark: [0x273c32, 0xef9494, 0x94d7a0, 0xdfc27a, 0x8cbcf0, 0xc7a1da, 0x75d5c0, 0xc8dace, 0x8ea99a, 0xffb0ad, 0xb6eabd, 0xf5dc9c, 0xb0d6ff, 0xe1bcf1, 0x9cead9, 0xf1faf4],
        light: [0x243b2f, 0xb63847, 0x23743b, 0x8b640e, 0x2c609d, 0x8050a0, 0x167565, 0x63796a, 0x526d5d, 0x972b37, 0x175c2b, 0x704e04, 0x214c83, 0x674088, 0x095a4d, 0x163022] },
    Scheme { id: "rose", name: "Ciruela", detail: "Violetas suaves",
        dark: [0x3a2e44, 0xf394ac, 0xa5d29a, 0xe7c384, 0x9bb8f4, 0xd0a8ef, 0x8bcdd5, 0xd8c8e1, 0xa894b9, 0xffb1c5, 0xc4e7b9, 0xffdfa7, 0xbdd1ff, 0xe6c6ff, 0xaee6eb, 0xfbf3ff],
        light: [0x3b2b46, 0xb13359, 0x377634, 0x8c6012, 0x3b5ba8, 0x8b459e, 0x24747c, 0x7b6c83, 0x6a5678, 0x932645, 0x29612a, 0x754e09, 0x2c478e, 0x743685, 0x175b63, 0x2a1935] },
];

// --- Lo que se elige en los ajustes ----------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Appearance { Dark, Light, System }

/// El fondo de la ventana, de opaco a más transparente.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backdrop { Solid, Mica, MicaAlt, Acrylic }

/// El marco de los paneles: cuánto se redondea, cuánto aire deja alrededor y si lleva borde.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frame { pub radius: u16, pub margin: u16, pub edge: bool }

/// Todo lo que decide cómo se ve la ventana. Un valor que falta o no se entiende es el de fábrica.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Design { pub appearance: Appearance, pub accent: Rgb, pub hue: u16, pub tint: u16, pub scheme: &'static Scheme, pub glass: bool, pub backdrop: Backdrop, pub material: u16, pub frame: Frame, pub hide_bars: bool, pub still: bool }

pub const ACCENT: Rgb = hex(0xf06a8d);

impl Design {
    pub fn read(settings: &Map<String, Value>) -> Self {
        let text = |name: &str| settings.get(name).and_then(Value::as_str).unwrap_or_default();
        let flag = |name: &str, usual: bool| settings.get(name).and_then(Value::as_bool).unwrap_or(usual);
        let number = |name: &str, usual: u16, least: u16, most: u16| settings.get(name).and_then(Value::as_f64).map_or(usual, |value| value.round().clamp(least.into(), most.into()) as u16);
        Self {
            appearance: match text("appearance") { "light" => Appearance::Light, "system" => Appearance::System, _ => Appearance::Dark },
            accent: Some(text("theme")).filter(|color| color.trim().starts_with('#')).and_then(Rgb::read).unwrap_or(ACCENT),
            hue: number("surfaceHue", BASE_HUE, 0, 360), tint: number("surfaceTint", BASE_TINT, 0, 100),
            scheme: SCHEMES.iter().find(|scheme| scheme.id == text("colorScheme")).unwrap_or(&SCHEMES[0]),
            glass: flag("glass", false), backdrop: match text("windowBackdrop") { "mica" => Backdrop::Mica, "mica-alt" => Backdrop::MicaAlt, "acrylic" => Backdrop::Acrylic, _ => Backdrop::Solid },
            material: number("materialTint", 60, 45, 90),
            frame: Frame { radius: number("terminalRadius", 22, 0, 36), margin: number("terminalMargin", 12, 0, 24), edge: flag("terminalBorder", true) },
            hide_bars: flag("autoHideScrollbars", true), still: text("motion") == "reduced",
        }
    }
}

/// Un tono con el acento que mejor le va, de un clic.
pub struct Tone { pub id: &'static str, pub name: &'static str, pub detail: &'static str, pub hue: u16, pub tint: u16, pub accent: Rgb }

pub static TONES: [Tone; 6] = [
    Tone { id: "sedimento", name: "Sedimento", detail: "Marrón de tierra y rosa cinta", hue: 40, tint: 100, accent: hex(0xf06a8d) },
    Tone { id: "grafito", name: "Grafito", detail: "Gris oscuro y ocre", hue: 0, tint: 0, accent: hex(0xdcaa4a) },
    Tone { id: "pizarra", name: "Pizarra", detail: "Azul grisáceo y pátina", hue: 215, tint: 70, accent: hex(0x4fb8a3) },
    Tone { id: "bosque", name: "Bosque", detail: "Verde profundo y óxido", hue: 150, tint: 60, accent: hex(0xe0793f) },
    Tone { id: "tinta", name: "Tinta", detail: "Azul tinta y rosa cinta", hue: 235, tint: 85, accent: hex(0xf06a8d) },
    Tone { id: "vino", name: "Vino", detail: "Granate suave y ocre", hue: 350, tint: 55, accent: hex(0xdcaa4a) },
];

pub static ACCENTS: [(&str, Rgb); 6] = [("Cinta", hex(0xf06a8d)), ("Ocre", hex(0xdcaa4a)), ("Pátina", hex(0x4fb8a3)), ("Óxido", hex(0xe0793f)), ("Pizarra", hex(0x84a3c8)), ("Violeta", hex(0x8b7ef8))];

pub static BACKDROPS: [(&str, &str, &str); 4] = [
    ("solid", "Sólido", "Fondo opaco con el tono de la app"), ("mica", "Mica", "Un toque del color de tu fondo de escritorio"),
    ("mica-alt", "Mica intensa", "Más color de tu fondo de escritorio"), ("acrylic", "Acrílico", "Deja ver difuminado lo que hay detrás"),
];

pub static FRAMES: [(&str, &str, &str, Frame); 3] = [
    ("compact", "Compacto", "Más espacio para trabajar", Frame { radius: 12, margin: 6, edge: true }),
    ("comfortable", "Cómodo", "Esquinas suaves y aire alrededor", Frame { radius: 22, margin: 12, edge: true }),
    ("minimal", "Minimalista", "Un contorno discreto", Frame { radius: 16, margin: 4, edge: false }),
];

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn every() -> impl Iterator<Item = (bool, Surfaces)> { [true, false].into_iter().flat_map(|dark| (0..=360).step_by(24).flat_map(move |hue| [0, 40, 100].map(|tint| (dark, Surfaces::toned(dark, hue, tint))))) }

    #[test]
    fn every_tone_reads_as_well_as_the_first() {
        for (dark, surfaces) in every() {
            let base = Surfaces::toned(dark, BASE_HUE, BASE_TINT);
            for (ink, usual) in [(surfaces.text, base.text), (surfaces.muted, base.muted), (surfaces.dim, base.dim)] {
                let (now, before) = (ink.contrast(surfaces.app), usual.contrast(base.app));
                assert!((now / before - 1.).abs() < 0.05, "{now} en vez de {before} con {surfaces:?}");
            }
        }
        assert_eq!(Surfaces::toned(true, 0, 0).app.0, [Surfaces::toned(true, 0, 0).app.0[0]; 3], "sin intensidad es un gris");
    }

    #[test]
    fn any_accent_ends_up_readable() {
        for (dark, surfaces) in every() {
            for chosen in [BLACK, WHITE, surfaces.app, ACCENT, hex(0x0000ff), hex(0xffff00)] {
                let accent = Accent::on(chosen, &surfaces, dark);
                assert!(accent.solid.contrast(surfaces.app) >= 2., "{} no se ve", accent.solid.name());
                assert!(accent.strong.contrast(surfaces.floor(dark)) >= 4.5, "{} no se lee", accent.strong.name());
                assert!(accent.ink.contrast(accent.solid) >= 4.5);
            }
        }
    }

    #[test]
    fn the_usual_look_is_the_one_of_the_style_sheets() {
        let (dark, light) = (Surfaces::toned(true, 40, 100), Surfaces::toned(false, 40, 100));
        assert_eq!((dark, light), (DARK, LIGHT));
        assert_eq!(Accent::on(ACCENT, &dark, true).solid, ACCENT);
        assert_eq!(Accent::on(ACCENT, &dark, true).ink, INK);
        assert_eq!(Accent::on(ACCENT, &dark, true).strong, ACCENT.mix(WHITE, 0.12));
    }

    #[test]
    fn colors_go_and_come_back() {
        assert_eq!(["#abc", " F06A8D ", "#12", "#gggggg", ""].map(Rgb::read), [Some(hex(0xaabbcc)), Some(ACCENT), None, None, None]);
        for color in [BLACK, WHITE, ACCENT, hex(0x123456), hex(0x00ff80), hex(0x8b7ef8)] {
            let hsv = Hsv::of(color, None);
            assert_eq!((hsv.rgb(), Hsv::from_hsl(hsv.hsl()).rgb()), (color, color));
        }
        let before = Hsv { hue: 200., saturation: 0.4, value: 0.9 };
        assert_eq!(Hsv::of(BLACK, Some(before)), Hsv { value: 0., ..before });
        assert_eq!(Hsv::of(WHITE, Some(before)), Hsv { hue: 200., saturation: 0., value: 1. });
    }

    #[test]
    fn what_is_not_understood_is_the_usual() {
        let read = |settings: Value| Design::read(settings.as_object().unwrap());
        let usual = read(json!({}));
        assert_eq!(read(Value::Object(crate::settings::draft::usual())), usual);
        assert_eq!(read(json!({ "appearance": "azul", "theme": "rosa", "surfaceHue": "x", "colorScheme": 3, "windowBackdrop": "vibrancy", "materialTint": null, "terminalBorder": "no", "motion": 1 })), usual);
        let far = read(json!({ "surfaceHue": 900, "surfaceTint": -3, "materialTint": 10, "terminalRadius": 99.4, "terminalMargin": 25 }));
        assert_eq!((far.hue, far.tint, far.material, far.frame), (360, 0, 45, Frame { radius: 36, margin: 24, edge: true }));
    }
}
