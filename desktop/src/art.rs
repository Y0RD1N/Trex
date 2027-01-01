//! Los dibujos en color: el paisaje, el esqueleto y el emblema de la bienvenida del chat, y la rueda del color propio. Son SVG con los
//! colores de la interfaz: se colorean aquí y se guardan ya dibujados. De `src/components/chat/ChatGreeting.tsx` y `ChatGreeting.css`.
use std::cell::RefCell;
use std::sync::Arc;

use gpui_kit::*;

use crate::look::Look;
use crate::theme::{hex, Rgb, WHITE};
use crate::ui::u;

/// Las bienvenidas que se pueden elegir. La clásica no tiene dibujo: enseña el icono del asistente.
pub const WELCOMES: [(&str, &str); 4] = [("horizon", "Horizonte"), ("fossil", "Fósil"), ("emblem", "Emblema"), ("classic", "Clásica")];

/// Cuántos se guardan: todos en unos cuantos tamaños y colores.
const KEPT: usize = 24;

type Key = (&'static str, [u32; 4], [i32; 2]);

thread_local! { static DRAWN: RefCell<Vec<(Key, Arc<RenderImage>)>> = const { RefCell::new(Vec::new()) }; }

/// Un dibujo y su proporción.
fn drawing(name: &str) -> Option<(&'static str, &'static str, f32)> {
    Some(match name {
        "horizon" => ("horizon", include_str!("../assets/welcome/horizon.svg"), 77. / 216.),
        "fossil" => ("fossil", include_str!("../assets/welcome/fossil.svg"), 172. / 480.),
        "emblem" => ("emblem", include_str!("../assets/welcome/emblem.svg"), 148. / 440.),
        _ => return None,
    })
}

fn colored(name: &str, source: &str, [accent, strong, text, app]: [Rgb; 4]) -> String {
    let with = |color: Rgb, share: f64, other: u32| hex(other).mix(color, share);
    let sky = WHITE.mix(accent, 0.84);
    let bone = if name == "fossil" { text.mix(strong, 0.72) } else { text.mix(strong, 0.18) };
    [("--sky", sky), ("--sunlight", with(accent, 0.1, 0xfffce9)), ("--moonlit", WHITE.mix(accent, 0.37)), ("--starlight", WHITE.mix(accent, 0.61)), ("--rim", with(sky, 0.85, 0x232429)), ("--slope", with(sky, 0.72, 0x121416)),
        ("--ridge", with(sky, 0.59, 0x121416)), ("--trees", with(sky, 0.4, 0x101216)), ("--forest", with(sky, 0.25, 0x101216)), ("--shadow", with(sky, 0.15, 0x0c1013)), ("--silhouette", with(sky, 0.09, 0x090f12)),
        ("--far-bone", app.mix(strong, 0.63)), ("--accent-strong", strong), ("--accent", accent), ("--bg-app", app), ("--text", text)]
        .into_iter().fold(source.replace("currentColor", &bone.name()), |svg, (name, color)| svg.replace(&format!("var({name})"), &color.name()))
}

/// Un dibujo del tamaño pedido, en píxeles del diseño, guardado para la próxima vez con sus colores.
pub fn painted(name: &'static str, paints: [u32; 4], [wide, high]: [f32; 2], source: impl FnOnce() -> String, window: &mut Window, cx: &mut App) -> Div {
    let place = div().flex_none().w(u(wide)).max_w_full().h(u(high));
    let dots = [wide, high].map(|side| (u(side).to_pixels(window.rem_size()).as_f32() * window.scale_factor()).round().max(1.) as i32);
    let key = (name, paints, dots);
    let known = DRAWN.with_borrow(|drawn| drawn.iter().find(|(kept, _)| *kept == key).map(|(_, image)| image.clone()));
    let image = known.or_else(|| {
        let renderer = cx.svg_renderer();
        let svg = renderer.parse_svg(source().as_bytes()).ok()?;
        let image = renderer.render_parsed(&svg, SvgSize::ExactSize(size(DevicePixels(dots[0]), DevicePixels(dots[1])))).ok()?;
        let old = DRAWN.with_borrow_mut(|drawn| { let old = (drawn.len() >= KEPT).then(|| drawn.remove(0).1); drawn.push((key, image.clone())); old });
        if let Some(old) = old { cx.drop_image(old, Some(window)); }
        Some(image)
    });
    match image { Some(image) => place.child(img(image).size_full().object_fit(ObjectFit::Contain)), None => place }
}

/// El dibujo de una bienvenida, de `width` píxeles del diseño. `None` si no tiene.
pub fn welcome(name: &str, width: f32, look: Look, window: &mut Window, cx: &mut App) -> Option<Div> {
    let (name, source, tall) = drawing(name)?;
    let paints = [look.accent, look.accent_strong, look.text, look.app].map(Rgb::from);
    Some(painted(name, paints.map(Rgb::number), [width, width * tall], || colored(name, source, paints), window, cx))
}

/// La rueda de colores del botón para elegir uno propio.
pub fn wheel(width: f32, window: &mut Window, cx: &mut App) -> Div { painted("wheel", [0; 4], [width, width], wheel_source, window, cx) }

/// Un SVG no sabe girar un degradado: son porciones finas, cada una con su color.
fn wheel_source() -> String {
    const STOPS: [u32; 7] = [0xf06a8d, 0xdcaa4a, 0x8cc59b, 0x4fb8a3, 0x84a3c8, 0x8b7ef8, 0xf06a8d];
    const PIECES: usize = 72;
    let edge = |at: f64| { let turn = at / PIECES as f64 * std::f64::consts::TAU; format!("{:.3} {:.3}", 10. + 10. * turn.sin(), 10. - 10. * turn.cos()) };
    let pieces: String = (0..PIECES).map(|at| {
        let along = (at as f64 + 0.5) / PIECES as f64 * 6.;
        let color = hex(STOPS[along as usize]).mix(hex(STOPS[along as usize + 1]), along.fract());
        // Cada porción pisa un poco la siguiente para que no se vea la junta.
        format!(r#"<path fill="{}" d="M10 10L{}A10 10 0 0 1 {}z"/>"#, color.name(), edge(at as f64), edge((at as f64 + 1.4).min(PIECES as f64)))
    }).collect();
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20">{pieces}</svg>"#)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn every_welcome_can_be_painted() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for (name, _) in WELCOMES {
            let Some((name, source, _)) = drawing(name) else { assert_eq!(name, "classic"); continue };
            let drawn = |accent: u32, strong: u32| colored(name, source, [accent, strong, 0xe8e0cc, 0x16130e].map(hex));
            let svg = drawn(0xf06a8d, 0xf47f9d);
            assert!(!svg.contains("var(") && !svg.contains("currentColor") && svg != drawn(0x4fb8a3, 0x6ccbb8), "{name}");
            assert!(renderer.parse_svg(svg.as_bytes()).is_ok(), "{name}");
        }
        assert!(renderer.parse_svg(wheel_source().as_bytes()).is_ok());
    }
}
