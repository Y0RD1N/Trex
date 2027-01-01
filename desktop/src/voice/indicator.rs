//! El micrófono de la cabecera: solo el icono, que cambia con lo que hace trex. De `src/components/VoiceIndicator.tsx`.
//!
//! En espera respira despacio; cuando te oye, la cápsula se llena con tu voz; mientras entiende o piensa, un trazo recorre el soporte; y
//! cuando habla salen ondas. Con la voz apagada no ocupa sitio.
use std::f32::consts::PI;
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::words::{height, indicator, listening, Kind, Level, Line};
use super::{whole, Voice};
use crate::look::{icon, Look};
use crate::ui::{off, press, tip, u};

/// A saltos, como en la app web: en espera pasa horas y no se repinta la ventana para que nadie lo mire.
const BREATH: (Duration, usize) = (Duration::from_millis(450), 8);
/// Un trazo entero son 1,1 s y una onda, 1,3.
const TRAVEL: (Duration, usize) = (Duration::from_millis(50), 22);
const WAVES: (Duration, usize) = (Duration::from_millis(50), 26);

pub struct Indicator {
    voice: Option<Entity<Voice>>,
    /// Solo lo que cambia el dibujo: si hay voz y cuánta, a pasos de un 5 %.
    level: Level,
}

impl Indicator {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let voice = whole(cx);
        if let Some(voice) = &voice {
            cx.observe(voice, |_, _, cx| cx.notify()).detach();
            let level = voice.read(cx).level.clone();
            cx.observe(&level, |indicator, level, cx| {
                let now = level.read(cx).unwrap_or_default();
                let now = Level { peak: if now.voice && !now.deaf { (now.peak * 20.).round() / 20. } else { 0. }, ..now };
                if indicator.level != now { indicator.level = now; cx.notify(); }
            }).detach();
        }
        Self { voice, level: Level::default() }
    }
}

/// Cuántos pasos lleva lo que se mueve. Nada mientras no se pinta.
fn step(id: &'static str, (pace, steps): (Duration, usize), window: &mut Window, cx: &mut App) -> f32 {
    let step = window.use_keyed_state(id, cx, |_, cx: &mut Context<usize>| {
        cx.spawn(async move |step, cx| loop {
            cx.background_executor().timer(pace).await;
            if step.update(cx, |step, cx| { *step = (*step + 1) % steps; cx.notify(); }).is_err() { return; }
        }).detach();
        0
    });
    *step.read(cx) as f32 / steps as f32
}

/// Lo que se ve del dibujo en un instante.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    fill: f32,
    cradle: f32,
    /// Qué trozo del soporte se dibuja, de izquierda a derecha.
    stroke: Option<(f32, f32)>,
    base: f32,
    /// Opacidad y desplazamiento de las dos ondas.
    waves: [(f32, f32); 2],
}

fn drawn(kind: Kind, level: Level, at: f32, still: bool) -> Drawn {
    let heard = matches!(kind, Kind::Live | Kind::Dictating) || kind == Kind::Hearing && level.voice;
    let mut drawn = Drawn { fill: if heard && !level.deaf { height(level.peak) } else { 0. }, cradle: 1., stroke: None, base: if kind == Kind::Live { 0.5 } else { 1. }, waves: [(0., 0.); 2] };
    if still { if kind == Kind::Speaking { drawn.waves = [(1., 0.); 2]; } return drawn; }
    match kind {
        Kind::Idle => drawn.cradle = 1. - 0.6 * (at * 2. - 1.).abs(),
        Kind::Working => drawn.stroke = Some((at, at + 0.3)),
        Kind::Speaking => drawn.waves = [at, (at - 0.24 / 1.3).rem_euclid(1.)].map(|at| if at < 0.35 { let part = at / 0.35; (part, -1.5 + 0.5 * part) } else { let part = (at - 0.35) / 0.65; (1. - part, -1. + 2. * part) }),
        _ => {}
    }
    drawn
}

/// El dibujo, en las 24 unidades del original.
fn microphone(now: Drawn, ink: Hsla, size: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds, (), window, _| {
        let unit = bounds.size.width / 24.;
        let at = |x: f32, y: f32| bounds.origin + point(unit * x, unit * y);
        let area = |x: f32, y: f32, w: f32, h: f32| Bounds::new(at(x, y), size_of_area(unit, w, h));
        let line = |window: &mut Window, ink: Hsla, draw: &dyn Fn(&mut PathBuilder)| {
            let options = StrokeOptions { line_width: (unit * 1.6).into(), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
            let mut path = PathBuilder::stroke(unit * 1.6).with_style(PathStyle::Stroke(options));
            draw(&mut path);
            if let Ok(path) = path.build() { window.paint_path(path, ink); }
        };
        if now.fill > 0. {
            let full = area(9., 3., 6., 11.);
            // Se llena desde abajo.
            let part = Bounds::from_corners(at(9., 14. - 11. * now.fill), full.bottom_right());
            window.with_content_mask(Some(ContentMask { bounds: part }), |window| window.paint_quad(fill(full, ink.opacity(0.85)).corner_radii(unit * 3.)));
        }
        window.paint_quad(quad(area(8.2, 2.2, 7.6, 12.6), unit * 3.8, transparent_black(), unit * 1.6, ink, BorderStyle::Solid));
        // El soporte es media circunferencia.
        let on_cradle = |part: f32| at(12. - 6.5 * (PI * part).cos(), 11.5 + 6.5 * (PI * part).sin());
        let radii = point(unit * 6.5, unit * 6.5);
        for (from, to) in match now.stroke { None => vec![(0., 1.)], Some((from, to)) if to > 1. => vec![(from, 1.), (0., to - 1.)], Some(part) => vec![part] } {
            line(window, ink.opacity(now.cradle), &|path| { path.move_to(on_cradle(from)); path.arc_to(radii, px(0.), false, false, on_cradle(to)); });
        }
        line(window, ink.opacity(now.base), &|path| { path.move_to(at(12., 18.)); path.line_to(at(12., 21.)); path.move_to(at(8.5, 21.)); path.line_to(at(15.5, 21.)); });
        for ((seen, aside), (x, y, tall, round)) in now.waves.into_iter().zip([(18.4, 6.2, 4.6, 4.), (20.8, 4.4, 8.2, 7.)]) {
            if seen > 0. { line(window, ink.opacity(seen), &|path| { path.move_to(at(x + aside, y)); path.arc_to(point(unit * round, unit * round), px(0.), false, true, at(x + aside, y + tall)); }); }
        }
    }).size(u(size)).flex_none()
}

fn size_of_area(unit: Pixels, w: f32, h: f32) -> Size<Pixels> { size(unit * w, unit * h) }

impl Render for Indicator {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Fuera de la fila: así no deja el hueco que separa los botones.
        let nothing = || div().absolute();
        let Some(voice) = self.voice.clone() else { return nothing() };
        let (status, talking, sharing) = { let voice = voice.read(cx); (voice.status().filter(|status| listening(status)).map(|status| status.phase), voice.talking().clone(), voice.sharing()) };
        let Some(phase) = status else { return nothing() };
        let look = Look::of(cx);
        let (kind, label) = indicator(phase, talking.thinking, talking.line);
        let still = cx.reduce_motion();
        let at = match kind { _ if still => 0., Kind::Idle => step("voz-espera", BREATH, window, cx), Kind::Working => step("voz-piensa", TRAVEL, window, cx), Kind::Speaking => step("voz-habla", WAVES, window, cx), _ => 0. };
        let notice: Option<(SharedString, bool)> = if talking.line == Some(Line::Reconnecting) { Some(("Reconectando…".into(), false)) }
            else if talking.idle > 0 { Some((format!("Cierre en {} s · Habla para seguir", talking.idle).into(), true)) } else { talking.end.map(|why| (why, false)) };
        let widest = (window.viewport_size().width * 0.32).min(u(216.).to_pixels(window.rem_size()));
        let share = (talking.line == Some(Line::Talking) && sharing.available).then(|| {
            let label = if sharing.on { "Dejar de compartir la pantalla con Gemini" } else if sharing.failed { "No se pudo compartir. Comprueba el acceso al escritorio y actualiza Trex CLI." } else { "Compartir pantalla principal con Gemini" };
            let button = tip(press("voz-pantalla", label, look), label).aria_toggled(if sharing.on { accesskit::Toggled::True } else { accesskit::Toggled::False }).gap(u(6.)).px(u(8.)).py(u(4.)).rounded(u(8.)).text_size(u(12.))
                .text_color(if sharing.on { look.accent_strong } else { look.text }).border_color(if sharing.on { look.accent_strong } else { look.text }).when(sharing.on, |button| button.bg(look.accent_strong.opacity(0.1)))
                .hover(move |button| button.text_color(look.accent_strong).border_color(look.accent_strong).bg(look.accent_strong.opacity(0.1)))
                .child(div().relative().child(icon("desktop", 16.)).when(sharing.on, |mark| mark.child(div().absolute().top(u(4.5)).left(u(5.5)).size(u(5.)).rounded(px(1.)).bg(look.accent_strong))))
                .child(if sharing.on { "Dejar de compartir" } else if sharing.failed { "Reintentar" } else { "Compartir" });
            let voice = voice.clone();
            off(button, sharing.asking).when(!sharing.asking, |button| button.on_click(move |_, _, cx| voice.update(cx, |voice, cx| voice.share(Some(!sharing.on), cx))))
        });
        let pressable = matches!(kind, Kind::Live | Kind::Speaking);
        let ink = if kind == Kind::Idle { look.muted } else { look.accent_strong };
        let mark = tip(press("voz-micro", format!("Voz de trex: {label}"), look), label).justify_center().size(u(32.)).rounded(u(10.)).child(microphone(drawn(kind, self.level, at, still), ink, 18.))
            .map(|button| if pressable {
                button.hover(move |button| button.bg(look.hover)).on_click(move |_, _, cx| { let voice = voice.read(cx); if kind == Kind::Live { voice.hang_up() } else { voice.hush() } })
            } else { button.cursor_default().tab_stop(false).aria_description("No disponible") });
        div().flex_none().flex().items_center().gap(u(4.))
            .children(notice.map(|(text, counting)| div().id("voz-aviso").role(if counting { Role::Timer } else { Role::Status }).aria_label(text.clone()).min_w_0().max_w(widest).truncate().text_size(u(12.))
                .text_color(if counting { look.accent_strong } else { look.muted }).child(text)))
            .children(share).child(mark)
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_capsule_fills_only_with_the_voice_of_the_person() {
        let voice = Level { peak: 0.25, voice: true, deaf: false };
        let fill = |kind, level| drawn(kind, level, 0., false).fill;
        assert_eq!([Kind::Hearing, Kind::Live, Kind::Dictating, Kind::Idle, Kind::Speaking].map(|kind| fill(kind, voice)), [0.5, 0.5, 0.5, 0., 0.]);
        assert_eq!((fill(Kind::Live, Level { deaf: true, ..voice }), fill(Kind::Hearing, Level { voice: false, ..voice })), (0., 0.));
    }

    #[test]
    fn each_state_moves_its_own_part() {
        let at = |kind, at| drawn(kind, Level::default(), at, false);
        assert!((at(Kind::Idle, 0.).cradle - 0.4).abs() < 1e-6 && at(Kind::Idle, 0.5).cradle == 1.);
        assert_eq!(at(Kind::Working, 0.5).stroke, Some((0.5, 0.8)));
        assert!(at(Kind::Speaking, 0.35).waves[0].0 > 0.99 && at(Kind::Speaking, 0.).waves[0] == (0., -1.5));
        assert_eq!(at(Kind::Live, 0.).base, 0.5);
        let still = drawn(Kind::Working, Level::default(), 0.5, true);
        assert_eq!((still.stroke, still.cradle, drawn(Kind::Speaking, Level::default(), 0., true).waves), (None, 1., [(1., 0.); 2]));
    }
}
