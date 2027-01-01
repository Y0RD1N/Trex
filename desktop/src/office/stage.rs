//! Cuánto se amplía la oficina y hacia dónde se acerca la cámara. De `src/office/stage.ts`.
use super::building::{HOUSE_W, HQ_W, HQ_X, WIDTH};

/// Un rectángulo del dibujo, en sus píxeles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area { pub x: i32, pub y: i32, pub w: i32, pub h: i32 }

/// Un tamaño de la ventana, en píxeles de diseño.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct View { pub w: f32, pub h: f32 }

/// `world` es el tamaño del lienzo, en píxeles del dibujo, y dónde empieza el campus dentro de él. Con `scroll_*`, la ventana no alcanza.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Fit { pub px: f32, pub world: Area, pub scroll_x: bool, pub scroll_y: bool }

/// Cielo que hace falta sobre los edificios, y suelo bajo la acera: el que ocupa el sótano.
pub const SKY_ROOM: i32 = 48;
pub const GROUND_ROOM: i32 = 82;
/// A la izquierda sobresale el toldo del comedor.
const SIDE: i32 = 26;
const MAX_PX: f64 = 4.;
/// Un campus alto no se encoge por debajo de esto: se desplaza.
const COMFORT_PX: f64 = 1.5;
/// En una ventana estrecha tampoco: más pequeños, los dibujos no se entienden.
const MIN_PX: f64 = 1.4;
/// Cuánto más cerca se ve un edificio solo.
const CLOSER: f64 = 1.3;

/// Lo que se mira cuando no hay nada elegido: todo, la casa o Trex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus { #[default] All, Home, Hq }

pub fn area_box(focus: Focus, street: i32, top: i32) -> Area {
    match focus {
        Focus::All => Area { x: -SIDE, y: 0, w: WIDTH + 2 * SIDE, h: street },
        // La veleta de la cúpula y el cráneo de la azotea también cuentan.
        Focus::Home => Area { x: -SIDE, y: -20, w: SIDE + HOUSE_W + 14, h: street + 88 },
        Focus::Hq => Area { x: HQ_X - 14, y: top - 42, w: HQ_W + 28, h: street - top + 110 },
    }
}

/// De medio en medio píxel físico se ve nítido; por debajo de dos, medio ya es mucho y va de cuarto en cuarto.
fn crisp(px: f64, ratio: f64, up: bool) -> f64 {
    let step = if px * ratio < 2. { 0.25 } else { 0.5 } / ratio;
    if up { (px / step - 1e-6).ceil() * step } else { (px / step + 1e-6).floor() * step }
}

/// Tamaño de cada píxel del dibujo: todo lo grande que quepa sin que los dibujos se hagan diminutos. Un solo edificio se ve más de cerca,
/// aunque haya que desplazarse a lo alto.
pub fn fit_stage(view: View, street: i32, ratio: f32, focus: Focus) -> Fit {
    let (view_w, view_h, ratio) = (f64::from(view.w), f64::from(view.h), f64::from(ratio));
    let (least, tall) = (WIDTH + 2 * SIDE, SKY_ROOM + street + GROUND_ROOM);
    let wide = view_w / f64::from(least);
    let wanted = wide.min((view_h / f64::from(tall)).max(wide.min(COMFORT_PX)));
    let mut px = crisp(wanted, ratio, false).min(crisp(MAX_PX, ratio, false)).max(crisp(MIN_PX, ratio, true));
    if focus != Focus::All { px = px.max(crisp((view_w / f64::from(area_box(focus, street, 0).w)).min(px * CLOSER).min(MAX_PX), ratio, false)); }
    let (w, h) = (((view_w / px).ceil() as i32).max(least), ((view_h / px).ceil() as i32).max(tall));
    Fit { px: px as f32, world: Area { w, h, x: (w - WIDTH).div_euclid(2), y: h - GROUND_ROOM - street }, scroll_x: f64::from(w) * px - view_w >= px, scroll_y: f64::from(h) * px - view_h >= px }
}

/// Dónde queda la esquina del lienzo respecto a la de la vista, y cuánto se amplía de más.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera { pub scale: f32, pub x: f32, pub y: f32 }

/// Lo que tapan la ficha abierta y los controles.
#[derive(Debug, Clone, Copy, Default)]
pub struct Taken { pub top: f32, pub right: f32, pub bottom: f32 }

/// Se acerca a un sitio, centrado en el hueco que dejan la ficha y los controles. También de cerca se amplía a pasos nítidos.
pub fn zoom_on(area: Area, fit: &Fit, view: View, taken: Taken, ratio: f32) -> Camera {
    let (px, world) = (fit.px, fit.world);
    let (free_w, free_h) = (view.w - taken.right, view.h - taken.bottom - taken.top);
    let (w, h) = (area.w as f32, area.h as f32);
    let wanted = (free_w * 0.9 / (w * px)).min(free_h * 0.82 / (h * px)).min(6. / px).clamp(1., 3.) * px;
    let scale = (crisp(f64::from(wanted), f64::from(ratio), false) as f32 / px).max(1.);
    let axis = |center: f32, size: i32, room: f32, before: f32| (before + room / 2. - center * px * scale).min(0.).max(before + room - size as f32 * px * scale);
    Camera { scale, x: axis((world.x + area.x) as f32 + w / 2., world.w, free_w, 0.), y: axis((world.y + area.y) as f32 + h / 2., world.h, free_h, taken.top) }
}
