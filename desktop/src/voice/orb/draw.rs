//! El dibujo de la esfera, punto a punto y con el procesador. De `src/orb/renderer.ts`, que lo hacía con la tarjeta gráfica.
//!
//! Son las mismas partículas y las mismas cuentas: una lente ahumada que la separa de una ventana clara, el núcleo con su halo, la
//! corteza, las marcas de circuito, siete anillos de trazos, un remolino en el centro y unos arcos de instrumento. La luz se suma.
use std::f32::consts::{PI, TAU};

use super::motion::{Pulse, Shown, PULSES};

type V3 = [f32; 3];

/// Ámbar, el color propio de la esfera.
const HOT: V3 = [1., 0.945, 0.839];
const MAIN: V3 = [1., 0.698, 0.247];
const DEEP: V3 = [1., 0.416, 0.075];
/// Lo que ocupa la esfera en su cuadro: deja sitio a los arcos de fuera.
const SCALE: f32 = 1. / 1.9;
const CAMERA: f32 = 4.2;
/// El eje por el que corren los golpes de voz.
const AXIS: V3 = [0.30, 0.88, -0.36];

fn clamp(x: f32) -> f32 { x.clamp(0., 1.) }
fn mix(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }
fn smooth(from: f32, to: f32, x: f32) -> f32 { let t = clamp((x - from) / (to - from)); t * t * (3. - 2. * t) }
fn ease(x: f32) -> f32 { 1. - (1. - clamp(x)).powi(3) }
fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn times(a: V3, by: f32) -> V3 { a.map(|x| x * by) }
fn blend(a: V3, b: V3, t: f32) -> V3 { [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)] }
fn unit(a: V3) -> V3 { times(a, 1. / dot(a, a).sqrt()) }

/// Un giro, por filas.
#[derive(Clone, Copy)]
struct Turn([V3; 3]);

impl Turn {
    fn x(a: f32) -> Self { let (s, c) = a.sin_cos(); Self([[1., 0., 0.], [0., c, -s], [0., s, c]]) }
    fn y(a: f32) -> Self { let (s, c) = a.sin_cos(); Self([[c, 0., s], [0., 1., 0.], [-s, 0., c]]) }
    fn z(a: f32) -> Self { let (s, c) = a.sin_cos(); Self([[c, -s, 0.], [s, c, 0.], [0., 0., 1.]]) }
    fn of(&self, v: V3) -> V3 { self.0.map(|row| dot(row, v)) }
    /// Primero `next` y después este.
    fn after(&self, next: &Self) -> Self {
        let column = |at: usize| [next.0[0][at], next.0[1][at], next.0[2][at]];
        Self(self.0.map(|row| [dot(row, column(0)), dot(row, column(1)), dot(row, column(2))]))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Part { Shell, Ring, Mark, Arc, Spark, Swirl }

#[derive(Clone, Copy)]
struct Dot { part: Part, data: [f32; 4], seed: [f32; 4] }

/// Un azar que siempre sale igual: la esfera es la misma cada vez.
struct Chance(u32);

impl Chance {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let seed = self.0;
        let mut t = (seed ^ (seed >> 15)).wrapping_mul(1 | seed);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f64 / 4_294_967_296.) as f32
    }
    fn on_sphere(&mut self, reach: f32) -> V3 {
        let (z, around) = (self.next() * 2. * reach - reach, self.next() * TAU);
        let r = (1. - z * z).sqrt();
        [around.cos() * r, z, around.sin() * r]
    }
}

fn dots() -> Vec<Dot> {
    let mut chance = Chance(20_261_120);
    let mut all = Vec::with_capacity(9_000);
    let mut push = |part, data, chance: &mut Chance| all.push(Dot { part, data, seed: [(); 4].map(|()| chance.next()) });
    let golden = PI * (3. - 5f32.sqrt());
    for at in 0..1300 {
        let y = 1. - ((at as f32 + 0.5) * 2.) / 1300.;
        let (r, around) = ((1. - y * y).sqrt(), at as f32 * golden);
        push(Part::Shell, [around.cos() * r, y, around.sin() * r, 0.], &mut chance);
    }
    for id in 0..7 {
        let count = if id == 3 || id == 6 { 480 } else { 720 };
        for at in 0..count { push(Part::Ring, [at as f32 / count as f32 * TAU, id as f32, 0., 0.], &mut chance); }
    }
    for _ in 0..200 {
        let [x, y, z] = chance.on_sphere(0.9);
        for at in 0..5 { push(Part::Mark, [x, y, z, at as f32], &mut chance); }
    }
    for id in 0..3 { for at in 0..360 { push(Part::Arc, [at as f32 / 360. * TAU, id as f32, 0., 0.], &mut chance); } }
    for at in 0..120 { push(Part::Arc, [at as f32 / 120. * TAU, 0., 1., 0.], &mut chance); }
    for at in 0..180 { push(Part::Arc, [at as f32 / 180. * TAU, 3., 0., 0.], &mut chance); }
    for _ in 0..160 { let [x, y, z] = chance.on_sphere(1.); push(Part::Spark, [x, y, z, 0.], &mut chance); }
    for arm in 0..2 { for at in 0..280 { push(Part::Swirl, [at as f32 / 280., arm as f32, 0., 0.], &mut chance); } }
    all
}

/// Lo que le hacen los golpes de voz a un punto: hacia dentro (el micrófono) y hacia fuera (la voz de trex). El mismo golpe recorre el
/// núcleo, la corteza y los anillos con un retardo según lo lejos que estén.
fn flow(pulses: &[Pulse; PULSES], listen: f32, speak: f32, towards: V3, radius: f32) -> (f32, f32) {
    let (mut inward, mut outward) = (0., 0.);
    let latitude = dot(towards, AXIS).abs();
    for pulse in pulses.iter().filter(|pulse| pulse.level > 0.) {
        let out = pulse.way > 0.;
        let delay = (if out { radius - 0.42 } else { 1.55 - radius }).max(0.) * 0.29;
        let t = (pulse.age - delay) / 0.69;
        if t <= 0. || t >= 1. { continue; }
        let front = if out { mix(0.02, 1.05, t) } else { mix(1.05, 0.02, t) };
        let away = (latitude - front) * 3.55;
        let strength = (-away * away).exp() * smooth(0., 0.11, t) * (1. - smooth(0.68, 1., t)) * (0.16 + pulse.level * 1.25);
        if out { outward += strength * speak } else { inward += strength * listen }
    }
    (f32::min(inward, 1.), f32::min(outward, 1.))
}

/// Un anillo: radio, inclinación, velocidad, cuántos trazos, qué parte de cada uno se ve y cuánto brilla.
type Ring = (f32, fn() -> Turn, f32, f32, f32, f32);
const RINGS: [Ring; 7] = [
    (1.10, || Turn::z(0.25).after(&Turn::x(1.18)), 0.32, 3., 0.72, 0.85),
    (1.19, || Turn::z(0.95).after(&Turn::x(-0.62)), -0.21, 26., 0.58, 0.6),
    (1.28, || Turn::x(0.32).after(&Turn::z(1.45)), 0.13, 90., 0.22, 0.8),
    (0.60, || Turn::z(-0.5).after(&Turn::x(0.45)), 0.55, 2., 0.82, 1.0),
    (0.92, || Turn::z(-1.2).after(&Turn::x(0.9)), -0.4, 1., 0.55, 0.95),
    (1.04, || Turn::x(-1.35).after(&Turn::z(0.6)), 0.26, 5., 0.3, 0.8),
    (0.80, || Turn::z(2.0).after(&Turn::x(-0.3)), 0.7, 1., 0.38, 1.0),
];

/// Un punto ya en su sitio. `hard` es cuánto se concentra su luz.
struct Spot { at: V3, size: f32, color: V3, alpha: f32, hard: f32 }

/// Lo que es igual para todos los puntos de un dibujo.
struct Scene<'a> { now: &'a Shown, level: f32, world: Turn, rings: [Turn; 7], swirl: Turn }

impl<'a> Scene<'a> {
    fn new(now: &'a Shown) -> Self {
        let t = now.time;
        let mut id = 0.;
        let rings = RINGS.map(|ring| { id += 1.; Turn::y(t * 0.05 * id).after(&ring.1()) });
        Self { now, level: if now.ripples { now.level } else { 0. }, world: Turn::x(-0.42).after(&Turn::y(t * 0.09)), rings, swirl: Turn::z(0.35).after(&Turn::x(1.02)) }
    }

    fn flow(&self, towards: V3, radius: f32) -> (f32, f32) { flow(&self.now.pulses, self.now.listen, self.now.speak, towards, radius) }

    fn place(&self, dot: &Dot) -> Option<Spot> {
        match dot.part { Part::Shell => self.shell(dot), Part::Ring => self.ring(dot), Part::Mark => self.mark(dot), Part::Arc => self.arc(dot), Part::Spark => self.spark(dot), Part::Swirl => self.whirl(dot) }
    }

    fn shell(&self, of: &Dot) -> Option<Spot> {
        let (Shown { time: t, gather, collapse, mic, voice, phase, .. }, seed) = (self.now, of.seed);
        let [x, y, z, _] = of.data;
        let side = if seed[0] > 0.5 { 1. } else { -1. };
        let towards = Turn::y(phase[1] * (0.6 + 1.1 * (1. - y.abs())) * side * 0.5).of([x, y, z]);
        let wave = (towards[0] * 3.1 + t * 1.7).sin() * (towards[1] * 2.6 - t * 1.3).sin() * (towards[2] * 2.9 + t * 1.1).sin() + 0.5 * (towards[0] * 6.3 - t * 2.3 + towards[2] * 4.1).sin();
        let (inward, outward) = self.flow(towards, 1.);
        let light = inward.max(outward);
        let radius = 1. + 0.014 * (t * 1.4 + seed[1] * TAU).sin() - mic * (0.08 + 0.05 * wave) + voice * (0.12 + 0.07 * wave) - 0.16 * inward + 0.22 * outward;
        let formed = ease((gather - seed[3] * 0.45) / 0.55);
        let apart = times(unit(add(towards, [(seed[0] - 0.5) * 1.4, (seed[1] - 0.5) * 1.4, (seed[2] - 0.5) * 1.4])), 2.1 + seed[2] * 1.6);
        let gone = clamp((collapse - seed[3] * 0.35) / 0.65);
        let at = self.world.of(times(blend(apart, times(towards, radius), formed), 1. - gone * gone));
        let depth = clamp((at[2] + 1.2) / 2.4);
        let hot = seed[0] > 0.9;
        let twinkle = 0.65 + 0.35 * (t * (1.5 + seed[2] * 2.5) + seed[1] * 40.).sin();
        let color = if hot { blend(MAIN, HOT, 0.55) } else { blend(DEEP, MAIN, depth) };
        let alpha = (0.18 + 0.82 * depth * depth) * twinkle * (0.35 + 0.65 * formed) * (1. - gone) * (0.9 + 0.6 * self.level);
        Some(Spot { at, size: if hot { 3.4 } else { 2.1 } * (0.6 + 0.6 * depth) * (1. + 0.38 * light), color: blend(color, blend(MAIN, HOT, 0.2 + outward * 0.55), light), alpha: alpha * (1. + 0.9 * light), hard: if hot { 0.2 } else { 0.55 } })
    }

    fn ring(&self, of: &Dot) -> Option<Spot> {
        let Shown { gather, collapse, think, speak, mic, voice, phase, .. } = self.now;
        let (around, id) = (of.data[0], of.data[1] as usize);
        let (radius, _, speed, count, duty, bright) = RINGS[id];
        let along = (around / TAU * count + id as f32 * 0.37).fract();
        let dash = smooth(0., 0.015, along) * (1. - smooth(duty - 0.015, duty, along));
        if dash <= 0. { return None; }
        let formed = ease((gather - 0.15 - id as f32 * 0.08) / 0.6);
        let (sin, cos) = (around + phase[0] * speed).sin_cos();
        let towards = self.rings[id].of([cos, 0., sin]);
        let (inward, outward) = self.flow(towards, radius);
        let light = inward.max(outward);
        let radius = radius * (0.2 + 0.8 * formed) * (1. - mic * 0.075 + voice * 0.10 - inward * 0.08 + outward * 0.14) * (1. - collapse * 0.85);
        let at = times(self.world.of(towards), radius);
        let depth = clamp((at[2] + 1.3) / 2.6);
        let alpha = dash * bright * (0.25 + 0.75 * depth) * formed * (1. - collapse) * (0.8 + 0.5 * think + 0.6 * speak * self.level);
        Some(Spot { at, size: 2.4 * (0.7 + 0.5 * depth) * (1. + 0.22 * light), color: blend(MAIN, HOT, 0.25 + 0.35 * think + 0.28 * light), alpha: alpha * (0.75 + 0.5 * light), hard: 0.5 })
    }

    fn arc(&self, of: &Dot) -> Option<Spot> {
        let Shown { time: t, gather, collapse, listen, think, mic, phase, .. } = self.now;
        let (around, id, tick) = (of.data[0], of.data[1] as usize, of.data[2]);
        let (radius, span, speed, start, bright) = match id {
            0 => (1.50, 0.95 + 0.9 * think + 0.56 * mic, 0.22, 0.4, 0.7),
            1 => (1.58, 2.3, -0.11, 2.2, 0.45),
            2 => (1.66, 0.42 + 0.35 * think, 0.55, 4.1, 0.9 + 0.5 * think),
            _ => (1.73, TAU, 0., 0., 0.24),
        };
        let formed = ease((gather - 0.35) / 0.65);
        let span = span * formed;
        let along = (around - start - phase[0] * speed).rem_euclid(TAU);
        let seen = if id == 3 { 1. } else { smooth(0., 0.06, along) * (1. - smooth(span - 0.12, span, along)) };
        let radius = (radius + tick * 0.045) * (0.85 + 0.15 * formed) * (1. - 0.4 * collapse) * (1. - 0.045 * mic + 0.012 * listen * (t * 2.4 + around).sin());
        let (sin, cos) = around.sin_cos();
        let alpha = seen * bright * formed * (1. - collapse) * (0.85 + 0.3 * think + 0.45 * mic);
        Some(Spot { at: [cos * radius, sin * radius, 0.], size: if id == 3 { 1.6 } else { 1.9 }, color: blend(MAIN, HOT, 0.2 + 0.3 * tick), alpha: alpha * 0.7, hard: 0.7 })
    }

    fn spark(&self, of: &Dot) -> Option<Spot> {
        let (Shown { time: t, collapse, spark, .. }, seed) = (self.now, of.seed);
        if *spark <= 0. { return None; }
        let life = (t * (0.28 + seed[0] * 0.5) + seed[1]).fract();
        let radius = 1.03 + life * (0.55 + seed[2] * 0.9);
        let towards = Turn::y(life * 0.7 * (seed[3] - 0.5)).of([of.data[0], of.data[1], of.data[2]]);
        let at = times(self.world.of(times(towards, radius)), 1. - collapse);
        Some(Spot { at, size: 1.8 + seed[3] * 1.2, color: blend(MAIN, HOT, 0.5), alpha: (1. - life).powi(2) * smooth(0., 0.06, life) * spark, hard: 0.3 })
    }

    fn whirl(&self, of: &Dot) -> Option<Spot> {
        let (Shown { gather, collapse, think, mic, voice, phase, .. }, seed) = (self.now, of.seed);
        let (u, arm) = (of.data[0], of.data[1]);
        let (sin, cos) = (u * 3.4 * PI + arm * PI + phase[2]).sin_cos();
        let towards = [cos, 0., sin];
        let (inward, outward) = self.flow(self.swirl.of(towards), 0.45 + 0.14 * u);
        let radius = (0.07 + u * 0.52) * (1. - mic * 0.15 + voice * 0.25 - 0.13 * inward + 0.2 * outward);
        let formed = ease((gather - 0.05) / 0.5);
        let loose = 0.035 * (0.4 + u);
        let at = add(times(towards, radius), [(seed[1] - 0.5) * loose, (seed[0] - 0.5) * 0.04 + (seed[2] - 0.5) * loose, (seed[3] - 0.5) * loose]);
        let at = times(self.world.of(self.swirl.of(at)), formed * (1. - collapse));
        let depth = clamp((at[2] + 1.) / 2.);
        let alpha = (1. - u).powf(1.3) * (0.4 + 0.6 * depth) * formed * (1. - collapse) * (0.7 + 0.6 * self.level + 0.4 * think);
        Some(Spot { at, size: 2.4 * (1.2 - u * 0.6), color: blend(HOT, MAIN, smooth(0., 0.8, u)), alpha: alpha * (0.7 + 0.45 * inward.max(outward)), hard: 0.35 })
    }

    fn mark(&self, of: &Dot) -> Option<Spot> {
        let Shown { time: t, gather, collapse, think, mic, voice, .. } = self.now;
        let [x, y, z, step] = of.data;
        let towards = [x, y, z];
        // Cada marca saca lo suyo de dónde está.
        let own = { let wild = dot(towards, [12.9898, 78.233, 37.719]).sin() * 43_758.547; wild - wild.floor() };
        let east = unit([z + 1e-4, 1e-4, -x + 1e-4]);
        let towards = unit(add(towards, times(east, (step - 2.) * (0.014 + own * 0.01))));
        let (inward, outward) = self.flow(towards, 1.);
        let light = inward.max(outward);
        let radius = 1.02 + own * 0.05 - mic * 0.08 + voice * 0.12 - 0.16 * inward + 0.22 * outward;
        let formed = ease((gather - own * 0.4) / 0.6);
        let gone = clamp((collapse - own * 0.3) / 0.7);
        let at = self.world.of(times(times(towards, mix(2.4 + own * 1.4, radius, formed)), 1. - gone * gone));
        let depth = clamp((at[2] + 1.2) / 2.4);
        let blink = if (t * (0.25 + own * 0.6) + own * 7.).fract() >= 0.28 { 1. } else { 0. };
        let alpha = f32::max(blink, light) * (0.1 + 0.9 * depth * depth) * formed * (1. - gone) * (0.8 + 0.5 * think + 0.5 * self.level + 0.7 * light);
        Some(Spot { at, size: 1.9, color: blend(MAIN, HOT, 0.35 + 0.3 * own), alpha: alpha * 0.8, hard: 0.6 })
    }
}

/// Cuántos pasos tienen las tablas: la luz de un punto según lo lejos que esté de su centro y la del núcleo según el radio.
const FINE: usize = 256;
const ROUND: usize = 1024;
/// El radio de la esquina del cuadro.
const FAR: f32 = 1.9 * std::f32::consts::SQRT_2;

/// Pinta la esfera en cuadros de `side` píxeles. Guarda lo que no cambia de un dibujo a otro.
pub struct Painter {
    dots: Vec<Dot>,
    soft: [f32; FINE + 1],
    hard: [f32; FINE + 1],
    side: usize,
    /// El paso de la tabla del núcleo que le toca a cada píxel.
    rings: Vec<u16>,
    /// Color, ya multiplicado, y opacidad.
    light: Vec<[f32; 4]>,
}

impl Default for Painter {
    fn default() -> Self {
        let table = |by: f32| std::array::from_fn(|at| (-(at as f32) / FINE as f32 * by).exp());
        Self { dots: dots(), soft: table(3.2), hard: table(14.), side: 0, rings: Vec::new(), light: Vec::new() }
    }
}

impl Painter {
    fn fit(&mut self, side: usize) {
        if self.side == side { return; }
        self.side = side;
        let from_center = |at: usize| ((at as f32 + 0.5) / side as f32 * 2. - 1.) / SCALE;
        self.rings = (0..side * side).map(|at| { let (x, y) = (from_center(at % side), from_center(at / side)); ((x * x + y * y).sqrt() / FAR * (ROUND - 1) as f32).round() as u16 }).collect();
    }

    /// La lente y el núcleo, que solo dependen de lo lejos que esté cada píxel del centro.
    fn core(&mut self, now: &Shown) {
        let alpha = now.alpha * (1. - now.collapse * now.collapse);
        let table: Vec<[f32; 4]> = (0..ROUND).map(|at| {
            let d = at as f32 / (ROUND - 1) as f32 * FAR;
            let lens = (1. - smooth(0.45, 1.75, d)) * 0.5 * alpha;
            let smoke = times(blend([0.02; 3], times(DEEP, 0.07), 0.5), lens);
            let d = d / (1. - now.mic * 0.09 + now.voice * 0.15);
            let core = (-d * d * 55.).exp() * 1.4 * now.energy;
            let body = (-d * d * 7.).exp() * 0.42 * now.energy;
            let halo = (-d * 2.1).exp() * 0.2 * now.energy;
            let rim = (-((d - 1.02) * 9.).powi(2)).exp() * (0.05 + 0.1 * now.level + 0.05 * now.think);
            let glow = add(add(times(HOT, core), times(blend(MAIN, HOT, 0.2), body)), add(times(DEEP, halo), times(MAIN, rim)));
            let solid = clamp(core * 0.5 + body * 0.35 + halo * 0.5 + rim * 0.4) * alpha;
            let [r, g, b] = add(smoke, times(glow, alpha));
            [r, g, b, solid + lens * (1. - solid)]
        }).collect();
        self.light.clear();
        self.light.extend(self.rings.iter().map(|ring| table[*ring as usize]));
    }

    fn splat(&mut self, spot: &Spot, shown: f32) {
        // La parte de su luz que se ve aunque no le toque brillar: por debajo no se distingue.
        if spot.alpha <= 0.002 { return; }
        let side = self.side as f32;
        let near = CAMERA / (CAMERA - spot.at[2]);
        let size = (spot.size * near * side / 380.).max(1.25);
        let (x, y) = ((spot.at[0] * near * SCALE + 1.) / 2. * side, (1. - spot.at[1] * near * SCALE) / 2. * side);
        let alpha = spot.alpha * shown;
        let reach = |center: f32| (((center - size / 2. - 0.5).ceil().max(0.)) as usize, ((center + size / 2. - 0.5).ceil().clamp(0., side)) as usize);
        let ((left, right), (top, bottom)) = (reach(x), reach(y));
        for row in top..bottom {
            let down = (row as f32 + 0.5 - y) * 2. / size;
            for column in left..right {
                let across = (column as f32 + 0.5 - x) * 2. / size;
                let away = across * across + down * down;
                if away > 1. { continue; }
                let step = (away * FINE as f32) as usize;
                let (soft, hard) = (self.soft[step], self.hard[step]);
                let body = mix(soft, hard, spot.hard) * alpha;
                let white = hard * alpha * 0.3;
                let pixel = &mut self.light[row * self.side + column];
                for (channel, color) in pixel.iter_mut().zip(spot.color) { *channel += color * body * 1.5 + white; }
                let solid = body * 0.55;
                pixel[3] = solid + pixel[3] * (1. - solid);
            }
        }
    }

    /// Un dibujo de `side` × `side` píxeles: azul, verde, rojo y opacidad, sin multiplicar.
    pub fn draw(&mut self, now: &Shown, side: usize) -> Vec<u8> {
        self.fit(side);
        self.core(now);
        let scene = Scene::new(now);
        let dots = std::mem::take(&mut self.dots);
        for spot in dots.iter().filter_map(|dot| scene.place(dot)) { self.splat(&spot, now.alpha); }
        self.dots = dots;
        let mut bytes = Vec::with_capacity(side * side * 4);
        for [r, g, b, a] in &self.light {
            // La luz puede pasar de la opacidad y GPUI no suma luz suelta: se sube la opacidad lo justo para que quepa.
            let solid = r.max(*g).max(*b).max(*a).min(1.);
            let scale = if solid > 0. { 255. / solid } else { 0. };
            let byte = |channel: f32| (channel.min(1.) * scale + 0.5) as u8;
            bytes.extend([byte(*b), byte(*g), byte(*r), (solid * 255. + 0.5) as u8]);
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;
    use trex_voice::orb::Frame;

    use super::*;
    use crate::voice::orb::motion::Motion;

    fn after(mood: &'static str, seconds: f32) -> Shown {
        let mut orb = Motion::default();
        orb.show(false);
        orb.hear(Frame { mood, mic: 0.2, voice: 0.3 });
        for _ in 0..(seconds * 60.) as usize { orb.step(1. / 60.); }
        orb.shown()
    }

    fn solid(picture: &[u8], side: usize, x: usize, y: usize) -> u8 { picture[(y * side + x) * 4 + 3] }

    #[test]
    fn the_same_chance_as_the_web_gives_the_same_sphere() {
        let mut chance = Chance(20_261_120);
        let known = [0.890_576_5, 0.573_049_5, 0.630_106_9];
        for (made, known) in [(); 3].map(|()| chance.next()).into_iter().zip(known) { assert!((made - known).abs() < 1e-6, "{made} no es {known}"); }
        assert_eq!(dots().len(), 8_960);
    }

    #[test]
    fn formed_it_shines_in_the_middle_and_leaves_the_corners_clear() {
        let mut painter = Painter::default();
        let picture = painter.draw(&after("listening", 1.5), 200);
        assert_eq!(picture.len(), 200 * 200 * 4);
        assert!(solid(&picture, 200, 100, 100) > 250 && solid(&picture, 200, 2, 2) == 0);
        let [b, g, r] = [0, 1, 2].map(|channel| picture[(100 * 200 + 100) * 4 + channel]);
        assert!(r >= g && g >= b && r > 240, "el núcleo es ámbar claro: {r} {g} {b}");
    }

    #[test]
    fn collapsed_or_faded_there_is_nothing_left() {
        let mut painter = Painter::default();
        let gone = Shown { collapse: 1., ..after("listening", 1.5) };
        assert!(painter.draw(&gone, 120).iter().skip(3).step_by(4).all(|solid| *solid <= 1));
        let faded = Shown { alpha: 0., ..after("speaking", 1.5) };
        assert!(painter.draw(&faded, 120).iter().skip(3).step_by(4).all(|solid| *solid == 0));
    }

    /// Para mirarla al lado de la de la web: `TREX_ESFERA=<carpeta>` guarda unos cuantos momentos.
    #[test]
    fn a_few_moments_can_be_kept_to_look_at_them() {
        let Some(folder) = std::env::var_os("TREX_ESFERA").map(std::path::PathBuf::from) else { return };
        let mut painter = Painter::default();
        for (name, mood, seconds) in [("despierta", "listening", 0.4), ("escucha", "listening", 2.), ("piensa", "thinking", 2.5), ("habla", "speaking", 2.)] {
            let start = std::time::Instant::now();
            let bytes = painter.draw(&after(mood, seconds), 520);
            println!("{name}: {:?}", start.elapsed());
            let pixels: Vec<u8> = bytes.as_chunks::<4>().0.iter().flat_map(|dot| [dot[2], dot[1], dot[0], dot[3]]).collect();
            image::RgbaImage::from_raw(520, 520, pixels).unwrap().save(folder.join(format!("{name}.png"))).unwrap();
        }
    }
}
