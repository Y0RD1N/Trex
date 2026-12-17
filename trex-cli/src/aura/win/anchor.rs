//! Etiquetas de Anclajes. Las dos superficies usan la misma tipografía y los
//! mismos pictogramas. La etiqueta de ventana va en una capa pequeña propia.
use super::*;
use crate::aura::paint::{box_coverage, paint_segment, settle_label};

pub(super) const IDLE: Rgb = Rgb(193, 196, 199);
const INK: Rgb = Rgb(248, 247, 246);
const MUTED: Rgb = Rgb(218, 217, 218);
const PAPER: Rgb = Rgb(23, 23, 25);

/// Un solo arañazo por actividad. No se despierta al visor en reposo.
pub(super) fn scratch(motion: bool, age: Duration) -> u8 {
    if motion {
        1 + (age.as_millis() / 90).min(2) as u8
    } else {
        3
    }
}

pub(super) struct Badge {
    pub width: i32,
    height: i32,
    scale: f32,
    window: bool,
    agent: Vec<u16>,
    mode: Vec<u16>,
    action: Vec<u16>,
    bold: HFONT,
    regular: HFONT,
    line: i32,
    separator: i32,
}

impl Badge {
    pub fn new(fonts: &mut Fonts, dc: HDC, scale: f32, window: bool, action: &str, available: i32) -> Self {
        let px = |n: f32| (n * scale).round() as i32;
        let bold = fonts.get(px(14.0), 600);
        let regular = fonts.get(px(14.0), 400);
        let agent = wide(crate::aura::agent().unwrap_or("Trex CLI"));
        let mode = wide(if window { "Accesibilidad" } else { "Escritorio" });
        let mut chars = action.chars();
        let mut action = if let Some(c) = chars.next() {
            wide(&format!("  ·  {}{}", c.to_uppercase(), chars.as_str()))
        } else {
            Vec::new()
        };
        let (name_width, line) = measure(dc, bold, &agent);
        let separator = px(49.0) + name_width;
        let base = separator + px(50.0) + measure(dc, bold, &mode).0;
        let mut width = base + measure(dc, regular, &action).0;
        if width > available {
            action.clear();
            width = base;
        }
        Self {
            width,
            height: px(40.0),
            scale,
            window,
            agent,
            mode,
            action,
            bold,
            regular,
            line,
            separator,
        }
    }

    pub fn paint(&self, layer: &mut Layer, (x, y): (i32, i32), tone: Rgb, mark: u8) {
        let s = self.scale;
        let left = x as f32;
        let top = y as f32;
        let area = [left, top, left + self.width as f32, top + self.height as f32];
        let r = 15.0 * s;
        let border = s.max(1.0);
        let inner = [left + border, top + border, area[2] - border, area[3] - border];
        {
            let mut canvas = layer.canvas();
            canvas.fill_box(area, 0.0, Rgb(65, 65, 67), 1.0);
            canvas.shade(inner, PAPER, 1.0, |u, v| box_coverage(u, v, inner, r - border));
        }
        let baseline = y + (self.height - self.line) / 2;
        write(
            layer.dc,
            x + (38.0 * s).round() as i32,
            baseline,
            &[(self.bold, INK, &self.agent)],
        );
        let split = left + self.separator as f32;
        write(
            layer.dc,
            (split + 35.0 * s).round() as i32,
            baseline,
            &[(self.bold, tone, &self.mode), (self.regular, MUTED, &self.action)],
        );
        let mut c = layer.canvas();
        let cy = top + 20.0 * s;
        paint_segment(&mut c, (split, cy - 7.0 * s), (split, cy + 7.0 * s), 0.5 * s, INK, 0.22);
        // Las tres diagonales de 11 celdas de la marca de actividad de Trex.
        if mark == 0 {
            for dx in [19.0, 24.0] {
                let x = left + dx * s;
                paint_segment(&mut c, (x, cy - 4.0 * s), (x, cy + 4.0 * s), s, tone, 1.0);
            }
        } else {
            for &(start, end, dy) in [(0, 7, 0), (0, 10, 3), (3, 10, 6)].iter().take(mark as usize) {
                for i in start..=end {
                    let x = left + (16 + i) as f32 * s;
                    let y = top + (21 + dy - i) as f32 * s;
                    c.fill_box(
                        [x.round(), y.round(), (x + s).round(), (y + s).round()],
                        0.0,
                        tone,
                        if i == start || i == end { 0.6 } else { 1.0 },
                    );
                }
            }
        }
        let mut path = |points: &[(i32, i32)]| {
            let at = |(u, v): (i32, i32)| (split + (10.0 + u as f32) * s, cy + (v as f32 - 8.0) * s);
            for pair in points.windows(2) {
                paint_segment(&mut c, at(pair[0]), at(pair[1]), 0.72 * s, tone, 1.0);
            }
        };
        if self.window {
            path(&[(2, 2), (7, 2), (7, 6), (2, 6), (2, 2)]);
            path(&[(4, 6), (4, 12), (10, 12)]);
            path(&[(10, 10), (15, 10), (15, 14), (10, 14), (10, 10)]);
        } else {
            path(&[(2, 2), (14, 9), (9, 10), (7, 15), (2, 2)]);
            path(&[(9, 10), (14, 15)]);
        }
        settle_label(&mut c, area, r, 0.98);
    }
}

#[derive(Debug, PartialEq)]
struct Placement {
    x: i32,
    y: i32,
    stem: i32,
    below: bool,
}

// Las coordenadas son físicas y pueden ser negativas en un monitor secundario.
// Dejar libre la banda del visor incluso si viene de otro proceso.
fn placement(frame: RECT, work: RECT, size: (i32, i32), scale: f32, zoomed: bool) -> Placement {
    let (width, height) = size;
    let gap = (TAPE_OFFSET * scale).round() as i32;
    let top = frame.top - gap;
    let bottom = frame.bottom + gap;
    let free_top = work.top + (60.0 * scale).round() as i32;
    let (y, below) = if !zoomed && top - height >= free_top && top <= work.bottom {
        (top - height, false)
    } else if !zoomed && bottom + height <= work.bottom && bottom >= free_top {
        (bottom, true)
    } else {
        // Sin sitio fuera, colgarla del borde inferior por dentro.
        (frame.bottom.min(work.bottom) - gap - height, false)
    };
    let x = (frame.left - gap).clamp(work.left, (work.right - width).max(work.left));
    let y = y.clamp(work.top, (work.bottom - height).max(work.top));
    let stem = (frame.left + (24.0 * scale).round() as i32 - x).clamp(gap, width - gap);
    Placement { x, y, stem, below }
}

pub(super) fn place(tape: &mut Cinta, drawn: &Drawn, fonts: &mut Fonts, monitor: HMONITOR) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        info.rcWork
    } else {
        drawn.frame
    };
    let s = drawn.scale;
    let layer = &mut tape.tag;
    let badge = Badge::new(fonts, layer.dc, s, true, &drawn.label, work.right - work.left);
    let stem = (9.0 * s).round() as i32;
    let height = badge.height + stem;
    let pos = placement(drawn.frame, work, (badge.width, height), s, drawn.zoomed);
    if !layer.ensure(badge.width, height) {
        layer.release_bitmap();
        layer.hide();
        return;
    }
    layer.position = (pos.x, pos.y);
    let tone = if drawn.waiting { IDLE } else { drawn.accent.accent };
    let mut c = layer.canvas();
    c.clear();
    let start = if pos.below { 0 } else { badge.height };
    let x = pos.stem as f32;
    paint_segment(&mut c, (x, start as f32), (x, (start + stem) as f32), 0.85 * s, tone, 1.0);
    badge.paint(layer, (0, if pos.below { stem } else { 0 }), tone, tape.mark);
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_flip_away_from_the_desktop_header_and_stay_in_the_work_area() {
        let work = RECT {
            left: -1920,
            top: -40,
            right: 0,
            bottom: 1040,
        };
        let mut frame = RECT {
            left: -430,
            top: 210,
            right: -20,
            bottom: 710,
        };
        let size = (340, 49);
        let above = placement(frame, work, size, 1.0, false);
        assert_eq!((above.x, above.y, above.below), (-434, 157, false));
        frame.top = 0;
        assert!(placement(frame, work, size, 1.0, false).below);
        frame.left = -180;
        assert_eq!(placement(frame, work, size, 1.0, false).x, -340);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let height = (49.0_f32 * scale).round() as i32;
            let p = placement(work, work, (640, height), scale, true);
            assert!(p.x >= work.left && p.x + 640 <= work.right && p.y > work.top && p.y + height <= work.bottom);
        }
    }

    #[test]
    fn gdi_draws_distinct_badges_without_a_visible_window() {
        let dc = unsafe { CreateCompatibleDC(None) };
        assert!(!dc.is_invalid());
        let mut layer = Layer {
            hwnd: HWND::default(),
            dc,
            bitmap: HBITMAP::default(),
            previous: HGDIOBJ::default(),
            bits: std::ptr::null_mut(),
            width: 0,
            height: 0,
            shown: false,
            position: (0, 0),
        };
        let mut fonts = Fonts { cache: HashMap::new() };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for (window, action, mark) in [(false, "clic", 3), (true, "lee la ventana", 3), (true, "en espera", 0)] {
                let badge = Badge::new(&mut fonts, dc, scale, window, action, 1920);
                let tone = if mark == 0 { IDLE } else { crate::aura::control_color(window) };
                assert!(layer.ensure(badge.width, badge.height));
                layer.canvas().clear();
                badge.paint(&mut layer, (0, 0), tone, mark);
                let pixels = layer.canvas();
                assert_eq!(pixels.pixels[0], 0);
                assert!(pixels.pixels.iter().any(|pixel| (pixel >> 24) > 240));
                assert!(pixels
                    .pixels
                    .iter()
                    .all(|p| [0, 8, 16].into_iter().all(|shift| ((p >> shift) & 255) <= (p >> 24))));
                if let Ok(path) = std::env::var("TREX_ANCHOR_PREVIEW") {
                    let mut img = image::RgbaImage::new(pixels.width as u32, pixels.height as u32);
                    for (pixel, p) in img.pixels_mut().zip(pixels.pixels.iter()) {
                        *pixel = image::Rgba([(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]);
                    }
                    img.save(format!("{path}/{action}-{scale}.png")).unwrap();
                }
            }
        }
        assert_eq!(scratch(false, Duration::ZERO), 3);
        assert_eq!(scratch(true, Duration::from_millis(201)), 3);
    }
}
