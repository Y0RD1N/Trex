//! Los dibujos de los pasos de un diagrama (`PlanArt.tsx`). Son SVG con el color de su paso en varios tonos: se colorean aquí y se
//! guardan ya dibujados al tamaño en que se ven.
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::*;

use crate::ui::u;

macro_rules! drawings { ($($name:literal),* $(,)?) => { &[$(($name, include_str!(concat!("../../assets/plan/", $name, ".svg")))),*] }; }

const DRAWINGS: &[(&str, &str)] = drawings!("sources", "write", "review", "web", "mail", "code", "code-entry", "build", "test", "launch", "data", "idea", "decision", "claude", "antigravity",
    "terminal", "chip", "browser", "panel", "result");

/// Cuántos dibujos se guardan: los de un par de docenas de diagramas con sus tamaños y sus colores.
const KEPT: usize = 400;

/// Con qué se pinta un dibujo: el trazo, el color del paso y los dos fondos sobre los que está.
#[derive(Clone, Copy)]
pub struct Paints { pub line: Hsla, pub tone: Hsla, pub panel: Hsla, pub sheet: Hsla }

/// Lo que distingue un dibujo ya pintado: cuál es, sus colores y su tamaño.
type Key = (&'static str, [u32; 4], i32);

thread_local! { static DRAWN: RefCell<HashMap<Key, Arc<RenderImage>>> = RefCell::new(HashMap::new()); }

fn solid(color: Hsla) -> u32 {
    let color = Rgba::from(color);
    [color.r, color.g, color.b].into_iter().fold(0, |all, part| all << 8 | (part * 255.).round() as u32)
}

fn colored(source: &str, paints: Paints) -> String {
    let Paints { line, tone, panel, sheet } = paints;
    [("var(--pd-wash)", panel.blend(tone.opacity(0.15))), ("var(--pd-mid)", panel.blend(tone.opacity(0.45))), ("var(--pd-deep)", sheet.blend(tone.opacity(0.08))), ("var(--pd-panel)", panel), ("currentColor", line)]
        .into_iter().fold(source.to_string(), |svg, (name, color)| svg.replace(name, &format!("#{:06x}", solid(color))))
}

/// El dibujo de un paso, de `width` píxeles del diseño y proporción 5:4. `entry`: en una rama subrayada.
pub fn art(name: &str, entry: bool, paints: Paints, width: f32, window: &mut Window, cx: &mut App) -> AnyElement {
    let name = if entry && name == "code" { "code-entry" } else { name };
    let place = div().flex_none().w(u(width)).h(u(width * 0.8));
    let Some((name, source)) = DRAWINGS.iter().find(|(known, _)| *known == name) else { return place.into_any_element() };
    // El doble de puntos de los que se ven: al reducirlo, el trazo queda suave aunque caiga entre dos píxeles.
    let dots = (u(width).to_pixels(window.rem_size()).as_f32() * window.scale_factor() * 2.).round().max(1.) as i32;
    let key = (*name, [paints.line, paints.tone, paints.panel, paints.sheet].map(solid), dots);
    let known = DRAWN.with_borrow(|drawn| drawn.get(&key).cloned());
    let image = known.or_else(|| {
        let renderer = cx.svg_renderer();
        let svg = renderer.parse_svg(colored(source, paints).as_bytes()).ok()?;
        let image = renderer.render_parsed(&svg, SvgSize::ExactSize(size(DevicePixels(dots), DevicePixels((dots as f32 * 0.8).round() as i32)))).ok()?;
        let old: Vec<_> = DRAWN.with_borrow_mut(|drawn| { let old = if drawn.len() >= KEPT { drawn.drain().map(|(_, image)| image).collect() } else { Vec::new() }; drawn.insert(key, image.clone()); old });
        for old in old { cx.drop_image(old, Some(window)); }
        Some(image)
    });
    match image { Some(image) => place.child(img(image).size_full()).into_any_element(), None => place.into_any_element() }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use trex_engine::chat::plan_diagram::ICONS;

    use super::*;

    #[test]
    fn every_icon_has_a_drawing_that_can_be_painted() {
        let paints = Paints { line: rgb(0x64dac7).into(), tone: rgb(0x64dac7).into(), panel: rgb(0x221e17).into(), sheet: rgb(0x1a1711).into() };
        let renderer = SvgRenderer::new(Arc::new(()));
        for icon in ICONS { assert!(DRAWINGS.iter().any(|(name, _)| *name == icon), "{icon}"); }
        for (name, source) in DRAWINGS {
            let svg = colored(source, paints);
            assert!(!svg.contains("var(") && !svg.contains("currentColor") && svg.contains("#64dac7"), "{name}");
            assert!(renderer.parse_svg(svg.as_bytes()).is_ok(), "{name}");
        }
    }
}
