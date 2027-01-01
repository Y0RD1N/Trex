//! Pinta la oficina a escala 1 (un píxel del dibujo, un píxel) y la amplía sin suavizar a los píxeles de la pantalla. Lo que no se mueve
//! es una sola imagen que solo se rehace al cambiar algo; lo demás, una lista de dibujos sueltos. De `src/office/paint.ts`.
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};
use serde::Deserialize;

use super::building::{partner_id, top_of, Building, Chat, Floor, Mood, Pose, Room, RoomKind, Spot, Spots, ATTIC_W, HOUSE_W, HQ_W, HQ_X, INSIDE_X, SHAFT_X, SLAB, WALL, WIDTH};
use super::daylight::{Light, Sky};
use super::lettering::{fit_text, text_width, Glyphs};
use super::motion::{pacing, Riding, Traffic, ADULT_CENTER, BABY_CENTER};
use super::rooms::{Agent, RACKS};
use super::stage::Area;

type Ink = [u8; 4];

/// Dónde está cada dibujo en la hoja: esquina, tamaño y lo que se corre respecto al sitio donde se pide.
#[derive(Clone, Copy, Debug)]
pub struct Cut { sx: i32, sy: i32, pub w: i32, pub h: i32, pub dx: i32, pub dy: i32 }

pub struct Atlas { pub frames: i32, pub pieces: HashMap<String, Cut>, pub sprites: HashMap<String, Cut>, pub glyphs: Glyphs, font: (i32, i32), rows: i32, pub sleepy: Vec<(i32, i32)>, unlit: Ink, skies: HashMap<String, Vec<Ink>>, deep: HashMap<String, Ink> }

/// La misma ficha para las cuatro hojas.
pub static ATLAS: LazyLock<Atlas> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Font { at: (i32, i32), rows: i32, glyphs: HashMap<char, (i32, i32)> }
    #[derive(Deserialize)]
    struct Raw { frames: i32, pieces: HashMap<String, [i32; 6]>, sprites: HashMap<String, [i32; 6]>, font: Font, sleepy: Vec<(i32, i32)>, unlit: String, skies: HashMap<String, Vec<String>>, deep: HashMap<String, String> }
    let raw: Raw = serde_json::from_str(include_str!("../../assets/office/atlas.json")).expect("la ficha de los dibujos viene con la app");
    let cuts = |all: HashMap<String, [i32; 6]>| all.into_iter().map(|(name, [sx, sy, w, h, dx, dy])| (name, Cut { sx, sy, w, h, dx, dy })).collect();
    Atlas { frames: raw.frames, pieces: cuts(raw.pieces), sprites: cuts(raw.sprites), glyphs: raw.font.glyphs, font: raw.font.at, rows: raw.font.rows, sleepy: raw.sleepy, unlit: hex(&raw.unlit),
        skies: raw.skies.into_iter().map(|(light, colors)| (light, colors.iter().map(|color| hex(color)).collect())).collect(), deep: raw.deep.into_iter().map(|(light, color)| (light, hex(&color))).collect() }
});

/// «#rrggbb» en el orden de la pantalla: azul, verde, rojo.
fn hex(color: &str) -> Ink { ink(u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0)) }
const fn ink(rgb: u32) -> Ink { [rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 255] }
fn rgb([b, g, r, _]: Ink) -> u32 { u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b) }

pub fn sky_color(light: Light) -> u32 { rgb(ATLAS.skies[light.id()][0]) }
pub fn deep_color(light: Light) -> u32 { rgb(ATLAS.deep[light.id()]) }

fn piece(name: &str) -> Option<&'static Cut> { ATLAS.pieces.get(name) }
fn sprite(name: &str) -> Option<&'static Cut> { ATLAS.sprites.get(name) }

/// Dónde poner la etiqueta de un dinosaurio: el centro de su cuerpo y lo alto de su cabeza.
pub fn head_of(spot: &Spot) -> (f32, f32) {
    let Some(cut) = sprite(&format!("{}-{}", spot.agent.id(), spot.pose.id())) else { return (spot.x, spot.y) };
    let center = cut.dx as f32 + cut.w as f32 / 2.;
    (spot.x + if spot.flip { CELL as f32 - center } else { center }, spot.y + cut.dy as f32)
}
/// Alto de un dinosaurio andando, desde los pies.
pub fn walker_height(agent: Agent) -> f32 { sprite(&format!("{}-walk", agent.id())).map_or(24., |cut| (46 - cut.dy) as f32) }

// ---------------------------------------------------------------- píxeles

#[derive(Clone)]
pub struct Pixels { w: i32, h: i32, dots: Vec<Ink> }

impl Pixels {
    fn new(w: i32, h: i32) -> Self { Self { w, h, dots: vec![[0; 4]; (w.max(0) * h.max(0)) as usize] } }

    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: Ink) {
        let (left, right) = (x.clamp(0, self.w) as usize, (x + w).clamp(0, self.w) as usize);
        for row in y.max(0)..(y + h).min(self.h) { let start = row as usize * self.w as usize; self.dots[start + left..start + right].fill(color); }
    }

    fn put(&mut self, x: i32, y: i32, [b, g, r, a]: Ink) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || a == 0 { return; }
        let dot = &mut self.dots[(y * self.w + x) as usize];
        if a == 255 { *dot = [b, g, r, 255]; return; }
        let mix = |new: u8, old: u8| ((u32::from(new) * u32::from(a) + u32::from(old) * (255 - u32::from(a)) + 127) / 255) as u8;
        *dot = [mix(b, dot[0]), mix(g, dot[1]), mix(r, dot[2]), 255];
    }

    fn row(&self, x: i32, y: i32, w: i32) -> &[Ink] { let start = (y * self.w + x) as usize; &self.dots[start..start + w as usize] }

    fn image(self) -> Arc<RenderImage> {
        let image = RgbaImage::from_raw(self.w as u32, self.h as u32, self.dots.into_flattened()).expect("el tamaño es el de sus píxeles");
        Arc::new(RenderImage::new(vec![Frame::new(image)]))
    }
}

/// Cuántos píxeles de la pantalla ocupa uno del dibujo, en cuartos: así las cuentas son exactas y nada baila.
pub type Quarters = i32;
/// Dónde empieza en la pantalla un píxel del dibujo.
pub fn on_screen(at: i32, scale: Quarters) -> i32 { (at * scale).div_euclid(4) }

/// Un trozo del fondo ampliado: `at` es su esquina y `w` × `h` su tamaño, en píxeles de la pantalla.
pub fn enlarge(from: &Pixels, scale: Quarters, at: (i32, i32), w: i32, h: i32) -> Arc<RenderImage> {
    let source = |screen: i32, size: i32| ((4 * (screen + 1) + scale - 1).div_euclid(scale) - 1).clamp(0, size - 1);
    let columns: Vec<usize> = (0..w).map(|x| source(at.0 + x, from.w) as usize).collect();
    let mut dots: Vec<Ink> = Vec::with_capacity((w * h) as usize);
    let mut last = None;
    for y in 0..h {
        let row = source(at.1 + y, from.h);
        // Las filas repetidas se copian enteras.
        if last == Some(row) { let start = dots.len() - w as usize; dots.extend_from_within(start..); continue; }
        let line = from.row(0, row, from.w);
        dots.extend(columns.iter().map(|column| line[*column]));
        last = Some(row);
    }
    Pixels { w, h, dots }.image()
}

// ---------------------------------------------------------------- lo que se pinta

/// Lo que se ve además de los chats.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Extras {
    pub bones: usize,
    pub lava: usize,
    /// Hay cambios por subir; `None` hasta que se sabe.
    pub van: Option<bool>,
    pub terminals: usize,
    pub active: Option<String>,
}

pub struct Scene<'a> { pub building: &'a Building, pub chats: &'a [Chat], pub spots: &'a Spots, pub extras: &'a Extras, pub world: Area, pub sky: Sky }

const CELL: i32 = 60;
/// Columna sobre la que asoma el volcán: el hueco entre los dos edificios.
const CRATER: i32 = (HOUSE_W + HQ_X) / 2;
/// El techo del túnel de la furgoneta queda algo por debajo del techo del garaje.
const TUNNEL_TOP: i32 = 8;
const EDGE: Ink = ink(0x1e1a18);

/// Duración de cada animación, en segundos.
fn pace(pose: Pose) -> f64 {
    match pose { Pose::Work => 0.72, Pose::Ask => 1.1, Pose::Done => 0.9, Pose::Coffee | Pose::Sleep => 2.7, Pose::Talk => 1.6, Pose::Walk => 0.6 }
}

/// Los dibujos con una luz, ya leídos.
pub struct Sheet { pub light: Light, dots: Pixels }

impl Sheet {
    /// Tarda: se llama fuera del hilo que pinta.
    pub fn read(light: Light) -> Self {
        let file: &[u8] = match light {
            Light::Morning => include_bytes!("../../assets/office/morning.webp"),
            Light::Day => include_bytes!("../../assets/office/day.webp"),
            Light::Evening => include_bytes!("../../assets/office/evening.webp"),
            Light::Night => include_bytes!("../../assets/office/night.webp"),
        };
        let image = image::load_from_memory_with_format(file, image::ImageFormat::WebP).expect("los dibujos vienen con la app").into_rgba8();
        let (w, h) = (image.width() as i32, image.height() as i32);
        Self { light, dots: Pixels { w, h, dots: image.pixels().map(|dot| { let [r, g, b, a] = dot.0; [b, g, r, a] }).collect() } }
    }

    /// Copia un trozo de la hoja, en espejo si hace falta.
    fn copy(&self, to: &mut Pixels, (sx, sy): (i32, i32), (w, h): (i32, i32), (x, y): (i32, i32), flip: bool) {
        for row in 0..h {
            let line = self.dots.row(sx, sy + row, w);
            for (column, dot) in line.iter().enumerate() { let column = column as i32; to.put(x + if flip { w - 1 - column } else { column }, y + row, *dot); }
        }
    }

    fn piece(&self, to: &mut Pixels, name: &str, x: i32, y: i32) { self.cropped(to, name, x, y, i32::MAX); }

    /// `width` recorta la pieza por la derecha: las salas se dibujan con sitio de sobra.
    fn cropped(&self, to: &mut Pixels, name: &str, x: i32, y: i32, width: i32) {
        if let Some(cut) = piece(name) { self.copy(to, (cut.sx, cut.sy), (cut.w.min(width), cut.h), (x + cut.dx, y + cut.dy), false); }
    }

    /// Repite una pieza ancha a los lados, en espejo para que no se note la unión. `anchor` es dónde cae su columna `from`.
    fn strip(&self, to: &mut Pixels, name: &str, y: i32, anchor: i32, from: i32) {
        let Some(cut) = piece(name) else { return };
        for (x, mirrored) in tiles(cut.w, anchor - from, to.w) { self.copy(to, (cut.sx, cut.sy), (cut.w, cut.h), (x, y), mirrored); }
    }

    /// Con `tint`, de ese color: así se ven las cifras del ascensor.
    fn text(&self, to: &mut Pixels, text: &str, mut x: i32, y: i32, tint: Option<Ink>) {
        for letter in text.chars() {
            let Some((gx, w)) = ATLAS.glyphs.get(&letter).copied() else { continue };
            for row in 0..ATLAS.rows {
                for (column, dot) in self.dots.row(ATLAS.font.0 + gx, ATLAS.font.1 + row, w).iter().enumerate() {
                    to.put(x + column as i32, y + row, match tint { Some([b, g, r, _]) => [b, g, r, dot[3]], None => *dot });
                }
            }
            x += w + 1;
        }
    }

    /// Todo lo que no se mueve.
    pub fn still(&self, scene: &Scene) -> Pixels {
        let (building, world) = (scene.building, scene.world);
        let mut to = Pixels::new(world.w, world.h);
        let street = world.y + building.street;
        self.sky(&mut to, scene.sky, street);
        let crater = world.x + CRATER;
        self.strip(&mut to, "hills", street - 152, crater, 274);
        self.piece(&mut to, "volcano", crater - 60, street - 158);
        if scene.extras.lava > 0 { self.piece(&mut to, &format!("lava{}", scene.extras.lava), crater - 60, street - 158); }
        let city = piece("city").map_or(0, |cut| cut.h);
        self.strip(&mut to, "city", street - city, crater, 274);
        if self.light == Light::Night { lights_out(&mut to, scene.sky.asleep, street - city, crater - 274); }
        self.strip(&mut to, "ground", street, crater, 274);
        let ground = street + piece("ground").map_or(0, |cut| cut.h);
        to.fill(0, ground, world.w, world.h - ground, ATLAS.deep[self.light.id()]);
        self.streetside(&mut to, world, street);
        self.building(&mut to, scene);
        to
    }

    fn sky(&self, to: &mut Pixels, sky: Sky, street: i32) {
        const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        let colors = &ATLAS.skies[self.light.id()];
        let span = (f64::from(street) * 0.72).max(150.);
        for y in 0..to.h {
            let at = (f64::from(y) / span).min(0.999).powf(1.05) * (colors.len() - 1) as f64;
            let mixed = ((at % 1. - 0.5) * 2.2 + 0.5).clamp(0., 0.999);
            let row = BAYER[y as usize % 4].map(|step| colors[(at as usize + usize::from(mixed > f64::from(step) / 16.)).min(colors.len() - 1)]);
            let start = (y * to.w) as usize;
            for (x, dot) in to.dots[start..start + to.w as usize].iter_mut().enumerate() { *dot = row[x % 4]; }
        }
        if sky.stars > 0. {
            // Las estrellas salen siempre en el mismo sitio.
            let mut seed = 8u32;
            let mut next = || { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); f64::from(seed) / 4_294_967_296. };
            const COLORS: [Ink; 3] = [ink(0xeee6cd), ink(0x96aaaa), ink(0x647d82)];
            for _ in 0..(to.w * street + 899) / 900 {
                let (color, x, y) = (COLORS[(next() * 3.) as usize], next(), next());
                // Salen de arriba abajo, según oscurece; cada una, siempre en su sitio.
                if y < sky.stars { to.put((x * f64::from(to.w)) as i32, (y * f64::from(street) * 0.7) as i32, color); }
            }
        }
        self.piece(to, "disc", sky.disc.0, sky.disc.1);
    }

    fn streetside(&self, to: &mut Pixels, world: Area, street: i32) {
        let right = world.x + WIDTH;
        let mut row = |items: &[(&str, i32)], start: i32| for (name, x) in items { self.piece(to, name, start + x, street + if *name == "halo" { -70 } else { 0 }); };
        row(&[("palm-c", CRATER), ("fern-a", CRATER - 13), ("fern-b", CRATER + 14)], world.x);
        for left in (1..=world.x).rev().step_by(150) { row(&[("palm-b", -88), ("palm-a", -44), ("palm-c", -126), ("bench", -80), ("fern-a", -32), ("fern-b", -58), ("fern-a", -108), ("lamp", -64), ("halo", -64 + 7 - 44)], left); }
        for next in (right..world.w).step_by(150) { row(&[("palm-a", 15), ("palm-b", 86), ("palm-c", 128), ("bench", 48), ("fern-b", 7), ("fern-a", 24), ("fern-a", 104), ("lamp", 36), ("halo", 36 + 7 - 44)], next); }
    }

    fn building(&self, to: &mut Pixels, scene: &Scene) {
        let (Building { floors, rooms, street, attic }, world) = (scene.building, scene.world);
        // Lo del edificio se mide desde su esquina.
        let (left, above) = (world.x, world.y);
        let street = *street;
        let mut put = |name: &str, x: i32, y: i32, width: i32| self.cropped(to, name, left + x, above + y, width);
        for name in ["bridge", "basement", "cave", "house"] { put(name, 0, street, i32::MAX); }
        let tunnel = piece("tunnel").map_or(40, |cut| cut.w) as usize;
        for x in (WIDTH..world.w - world.x).step_by(tunnel) { put("tunnel", x, top_of(-1, street) + TUNNEL_TOP, i32::MAX); }
        self.tower(to, scene.building, (left, above));
        let mut put = |name: &str, x: i32, y: i32, width: i32| self.cropped(to, name, left + x, above + y, width);
        let lit = lit_rooms(scene);
        for room in rooms {
            let Some(art) = &room.art else { continue };
            let dark = format!("{art}-dark");
            put(if lit.contains(room.key.as_str()) || piece(&dark).is_none() { art } else { &dark }, room.area.x, room.area.y, room.area.w);
        }
        for floor in floors {
            for x in &floor.walls { put(&format!("wall-{}", floor.style.name()), *x, floor.area.y, i32::MAX); }
            put(if floor.level == 0 { "shaft-low" } else { "shaft" }, SHAFT_X, floor.area.y, i32::MAX);
        }
        let Some(top) = floors.first() else { return };
        to.fill(left + INSIDE_X - 1, above + top.area.y, 1, street - top.area.y, EDGE);
        for level in floors.iter().map(|floor| floor.level).chain([-1]) {
            let digits = level.to_string();
            self.text(to, &digits, left + SHAFT_X + 13 - text_width(&digits, &ATLAS.glyphs) / 2, above + top_of(level, street) + 1, Some(ink(0xffb84d)));
        }
        let mut put = |name: &str, x: i32, y: i32| self.piece(to, name, left + x, above + y);
        put("exit", HQ_X, top_of(1, street) + 18);
        put("porch", HQ_X, street);
        let (roof, edge) = (top.area.y - SLAB, INSIDE_X + ATTIC_W + WALL);
        put("roof", HQ_X, roof);
        if *attic { put("terrace", edge, floors[1].area.y - SLAB); } else { put("garden", edge, roof); }
        for floor in floors { self.sign(to, floor, (left, above)); }
        let Some(lobby) = rooms.iter().find(|room| room.kind == RoomKind::Lobby) else { return };
        for bone in 1..=scene.extras.bones { self.piece(to, &format!("bone{bone}"), left + lobby.area.x, above + lobby.area.y); }
    }

    /// Muros y forjados de Trex. Detrás de las ventanas tiene que verse la calle, así que solo se pinta lo macizo.
    fn tower(&self, to: &mut Pixels, Building { floors, street, attic, .. }: &Building, (left, above): (i32, i32)) {
        let (Some(facade), Some(slab)) = (piece("facade"), piece("slab")) else { return };
        let (end, short) = (HQ_X + HQ_W, INSIDE_X + ATTIC_W + WALL);
        let top = floors[0].area.y - SLAB;
        let full = if *attic { floors[1].area.y - SLAB } else { top };
        let mut wall = |x: i32, from: i32, side: i32| {
            let tall = street - from;
            to.fill(left + if side == 1 { x + WALL } else { x - 1 }, above + from, 1, tall, EDGE);
            // Dos filas del dibujo, estiradas.
            for row in 0..tall { self.copy(to, (facade.sx + side * WALL, facade.sy + row * 2 / tall), (WALL, 1), (left + x, above + from + row), false); }
        };
        wall(HQ_X, top, 0);
        wall(end - WALL, full, 1);
        if *attic { wall(short - WALL, top, 1); }
        for (index, floor) in floors.iter().enumerate() {
            let right = if *attic && index == 0 { short } else { end };
            for x in (HQ_X..right).step_by(slab.w as usize) { self.cropped(to, "slab", left + x, above + floor.area.y - SLAB, right - x); }
        }
    }

    /// Placa con el nombre del proyecto, montada en el canto del forjado.
    fn sign(&self, to: &mut Pixels, floor: &Floor, (left, above): (i32, i32)) {
        let Some(name) = &floor.sign else { return };
        let text = fit_text(name, &ATLAS.glyphs, 110);
        let (w, x, y) = (text_width(&text, &ATLAS.glyphs) + 8, left + floor.area.x + 4, above + floor.area.y - SLAB - 1);
        to.fill(x - 1, y - 1, w + 2, 11, ink(0x15171a));
        to.fill(x, y, w, 9, ink(floor.style.sign()));
        self.text(to, &text, x + 4, y + 1, None);
    }

    /// Pone un dibujo suelto en el fondo, sin ampliar. `corner` es dónde cae en él la esquina del campus.
    pub fn stamp(&self, to: &mut Pixels, one: &Drawn, corner: (i32, i32)) {
        let (w, h) = one.size();
        for y in 0..h { for x in 0..w { to.put(corner.0 + one.x + x, corner.1 + one.y + y, self.dot(one, x, y)); } }
    }

    /// El color de un píxel de un dibujo suelto, ya girado.
    fn dot(&self, one: &Drawn, x: i32, y: i32) -> Ink {
        let (column, row) = if one.upright { (y, one.h - 1 - x) } else if one.flip { (one.w - 1 - x, y) } else { (x, y) };
        self.dots.row(one.sx + column, one.sy + row, 1)[0]
    }

    /// Un dibujo suelto, ampliado para el sitio exacto donde cae: `phase` es lo que se sale de un píxel entero de la pantalla. Lleva
    /// un borde transparente para que al acercarse la cámara no asome el de al lado.
    pub fn enlarged(&self, one: &Drawn, scale: Quarters, phase: (i32, i32)) -> Arc<RenderImage> {
        let (w, h) = one.size();
        let ((left, width), (top, height)) = (span(w, scale, phase.0), span(h, scale, phase.1));
        let mut out = Pixels::new(width + 2, height + 2);
        for y in 0..h {
            for x in 0..w {
                let dot = self.dot(one, x, y);
                let (x0, x1, y0, y1) = (left(x), left(x + 1), top(y), top(y + 1));
                if dot[3] > 0 { out.fill(x0 + 1, y0 + 1, x1 - x0, y1 - y0, dot); }
            }
        }
        out.image()
    }
}

/// Dónde cae cada píxel de un dibujo suelto y cuánto mide entero.
fn span(size: i32, scale: Quarters, phase: i32) -> (impl Fn(i32) -> i32, i32) {
    let at = move |index: i32| (phase + index * scale) / 4;
    (at, at(size))
}

/// Dónde empieza cada repetición de una pieza de ancho `w` que empieza en `start`, y si va en espejo.
fn tiles(w: i32, start: i32, width: i32) -> impl Iterator<Item = (i32, bool)> {
    let first = (-start).div_euclid(w);
    (first..).map(move |tile| (start + tile * w, tile % 2 != 0)).take_while(move |(x, _)| *x < width)
}

/// De madrugada, la ciudad de enfrente se va a dormir. Sigue el mismo espejo que `strip`.
fn lights_out(to: &mut Pixels, asleep: f64, y: i32, start: i32) {
    let Some(city) = piece("city") else { return };
    let off = (ATLAS.sleepy.len() as f64 * asleep).round() as usize;
    for (x, mirrored) in tiles(city.w, start, to.w) {
        for (column, row) in &ATLAS.sleepy[..off] { to.fill(x + if mirrored { city.w - 2 - column } else { *column }, y + row, 2, 2, ATLAS.unlit); }
    }
}

/// Las salas con luz.
pub fn lit_rooms<'a>(scene: &Scene<'a>) -> HashSet<&'a str> {
    let mut lit: HashSet<&str> = scene.spots.iter().map(|(_, spot)| spot.room.as_str()).collect();
    if scene.extras.terminals > 0 { lit.insert("servers"); }
    let busy: HashSet<&str> = scene.chats.iter().filter(|chat| matches!(chat.mood, Mood::Work | Mood::Ask)).map(|chat| chat.project.as_str()).collect();
    // Los cuartitos se encienden con su planta; un despacho a oscuras es el de quien está en casa. El libre siempre tiene luz: en una
    // planta sin nadie, es donde se abre el primer chat.
    lit.extend(scene.building.rooms.iter().filter(|room| room.chat.is_none() && room.kind != RoomKind::Servers)
        .filter(|room| room.kind == RoomKind::Free || room.project.as_deref().is_none_or(|project| busy.contains(project) || scene.extras.active.as_deref() == Some(project))).map(|room| room.key.as_str()));
    lit
}

// ---------------------------------------------------------------- lo que se mueve

/// Un dibujo suelto en su sitio, medido desde la esquina del campus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drawn { sx: i32, sy: i32, w: i32, h: i32, pub x: i32, pub y: i32, flip: bool, upright: bool }

/// Lo que distingue a un dibujo ya ampliado de otro.
pub type Mark = (i32, i32, bool, bool, (i32, i32));

impl Drawn {
    pub fn size(&self) -> (i32, i32) { if self.upright { (self.h, self.w) } else { (self.w, self.h) } }
    pub fn mark(&self, phase: (i32, i32)) -> Mark { (self.sx, self.sy, self.flip, self.upright, phase) }
}

struct Stroke { list: Vec<Drawn>, time: Option<f64> }

impl Stroke {
    /// El fotograma que toca. Sin reloj, uno fijo.
    fn at(&self, pace: f64, shift: f64) -> i32 { self.time.map_or(1, |time| ((time + shift) / pace * f64::from(ATLAS.frames)).floor().rem_euclid(f64::from(ATLAS.frames)) as i32) }

    fn add(&mut self, name: &str, frame: i32, x: f32, y: f32, flip: bool) {
        let Some(cut) = sprite(name) else { return };
        let left = round(x) + if flip { CELL - cut.dx - cut.w } else { cut.dx };
        self.list.push(Drawn { sx: cut.sx + frame * cut.w, sy: cut.sy, w: cut.w, h: cut.h, x: left, y: round(y) + cut.dy, flip, upright: false });
    }

    fn put(&mut self, name: &str, frame: i32, x: i32, y: i32) { self.add(name, frame, x as f32, y as f32, false); }

    /// Lo que se mueve dentro de una sala. `spot` es el sitio de su chat, si ya ha llegado.
    fn props(&mut self, room: &Room, spot: Option<&Spot>, terminals: usize, shift: f64) {
        let here = spot.filter(|spot| spot.room == room.key);
        let (x, y, floor) = (room.area.x, room.area.y, room.area.y + room.area.h - 2);
        if room.kind == RoomKind::Servers && terminals > 0 {
            for rack in 0..terminals.min(3) as i32 { self.put("leds", self.at(1.5, f64::from(rack) * 0.4), x + 5 + rack * 18, y + 12); }
            self.put("screen-term", self.at(2.2, 0.), x + 72, y + 16);
        }
        if room.kind == RoomKind::Meeting && here.is_some() { self.put("plan", self.at(4.2, 0.), x + 40, y + 5); }
        let (RoomKind::Office, Some(agent)) = (room.kind, room.agent) else { return };
        if room.art.as_deref().is_some_and(|art| RACKS.contains(&art)) { self.put("leds", self.at(1.5, shift), x + 2, y + 13); }
        // Pantalla de cada mesa: esquina respecto a la pared izquierda y al suelo.
        let (sx, sy) = match agent {
            Agent::Agy => { self.put(if here.is_some() { "desk-on" } else { "desk-off" }, self.at(3.6, shift), x + 16, floor - 45); return; }
            Agent::Claude => (52, 35), Agent::Codex => (46, 33), Agent::Trex => (51, 37),
        };
        let Some(here) = here else { return };
        let pace = match here.pose { Pose::Ask => 1.4, Pose::Work if agent == Agent::Codex => 1.5, _ => 2.6 };
        let name = if here.pose == Pose::Work { format!("screen-{}", agent.id()) } else { format!("screen-{}", here.pose.id()) };
        self.put(&name, self.at(pace, shift), x + sx, floor - sy);
    }
}

/// Como redondea el navegador: la mitad, hacia arriba.
fn round(value: f32) -> i32 { (value + 0.5).floor() as i32 }

/// Todo lo que se mueve, en el orden en que se pinta. `time` en segundos; `None` da una imagen fija (movimiento reducido).
pub fn moving(scene: &Scene, traffic: Option<&Traffic>, time: Option<f64>) -> Vec<Drawn> {
    let Building { floors, rooms, street, .. } = scene.building;
    let street = *street;
    let mut out = Stroke { list: Vec::new(), time };
    out.put("beacon", out.at(2.4, 0.), HQ_X + 69, floors[0].area.y - SLAB - 28);
    out.put("steam", out.at(1.8, 0.), WALL + 8, top_of(0, street) + 29);
    out.put("fire", out.at(0.6, 0.), WALL + 66, top_of(1, street) + 38);
    out.put("embers", out.at(0.7, 0.), WALL + 107, top_of(-1, street) + 43);
    let walks = |id: &str| traffic.is_some_and(|traffic| traffic.walks(id));
    for (index, room) in rooms.iter().enumerate() {
        let spot = room.chat.as_deref().filter(|chat| !walks(chat)).and_then(|chat| scene.spots.get(chat));
        out.props(room, spot, scene.extras.terminals, index as f64 * 0.37);
    }
    let away = match traffic { Some(traffic) => traffic.van.away, None => (scene.extras.van == Some(true)).then_some(0.) };
    if let (Some(garage), Some(away), Some(van)) = (rooms.iter().find(|room| room.kind == RoomKind::Garage), away, piece("van")) {
        if garage.area.x as f32 + away < scene.world.w as f32 { out.list.push(Drawn { sx: van.sx, sy: van.sy, w: van.w, h: van.h, x: garage.area.x + round(away) + van.dx, y: garage.area.y + van.dy, flip: false, upright: false }); }
    }
    out.add("cabin", 0, (SHAFT_X + 1) as f32, traffic.map_or((street - 3) as f32, |traffic| traffic.lift.y) - 45., false);
    for (_, spot) in scene.spots.iter().filter(|(id, _)| !walks(id)) {
        let (x, flip) = pacing(spot, time);
        out.add(&format!("{}-{}", spot.agent.id(), spot.pose.id()), out.at(pace(spot.pose), f64::from(spot.x) * 0.013), x, spot.y, flip);
    }
    for room in rooms.iter().filter(|room| room.kind == RoomKind::Meeting) {
        let Some(chat) = room.chat.as_deref().filter(|chat| !walks(chat) && !walks(&partner_id(chat))) else { continue };
        if scene.chats.iter().find(|known| known.id == chat).is_none_or(|known| known.mood != Mood::Work) { continue; }
        let left = time.is_none_or(|time| time % 4.8 < 2.4);
        out.put(if left { "talk-left" } else { "talk-right" }, out.at(2.4, 0.), room.area.x + if left { 9 } else { 72 }, room.area.y + room.area.h - 54);
    }
    for walker in traffic.map_or(&[][..], |traffic| &traffic.walkers) {
        let name = if walker.baby { format!("baby-{}{}", walker.agent.id(), if walker.loaded { "" } else { "-back" }) } else { format!("{}-walk", walker.agent.id()) };
        let center = if walker.baby { BABY_CENTER } else { ADULT_CENTER };
        let frame = if walker.riding == Riding::No { out.at(if walker.baby { 0.6 } else { 0.72 }, f64::from(walker.x) * 0.01) } else { 0 };
        out.add(&name, frame, walker.x - if walker.flip { CELL as f32 - center } else { center }, walker.feet - 46., walker.flip);
    }
    for capsule in traffic.map_or(&[][..], |traffic| &traffic.capsules) {
        let (Some(cut), (x, y, upright)) = (sprite("capsule"), capsule.at()) else { continue };
        let (left, top) = (cut.dx - 5, cut.dy - 3);
        let (x, y) = if upright { (round(x) - top - cut.h, round(y) + left) } else { (round(x) + left, round(y) + top) };
        out.list.push(Drawn { sx: cut.sx + out.at(0.9, 0.) * cut.w, sy: cut.sy, w: cut.w, h: cut.h, x, y, flip: false, upright });
    }
    out.list
}
