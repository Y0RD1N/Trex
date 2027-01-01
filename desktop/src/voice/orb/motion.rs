//! Cómo se mueve la esfera según lo que cuenta la voz. De `src/orb/animation.ts`.
//!
//! Llegan unos treinta datos por segundo: qué hace trex (escucha, piensa, habla o se despide) y los picos del micrófono y de su voz.
//! Aquí se suavizan y se convierten en los valores que dibuja `draw.rs`. Con menos movimiento no gira ni ondula nada: aparece y se va
//! con un fundido y la voz solo cambia el brillo del núcleo.
use std::f32::consts::TAU;

use trex_voice::orb::Frame;

/// Lo que dura cada transición, en segundos.
pub const WAKE: f32 = 0.95;
pub const CLOSE: f32 = 0.6;
const FADE: f32 = 0.25;
pub const PULSES: usize = 5;
const PULSE: f32 = 0.64;
const SPACING: f32 = 0.14;
const SUSTAIN: f32 = 0.31;
const AUDIBLE: f32 = 0.105;

/// Un golpe de voz que recorre la esfera: cuánto lleva (de 0 a 1), su fuerza (0 si no hay) y hacia dónde va. 1 es hacia fuera.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pulse { pub age: f32, pub level: f32, pub way: f32 }

/// Lo que se dibuja en un instante.
#[derive(Clone, Debug)]
pub struct Shown {
    pub time: f32,
    /// 0, partículas dispersas; 1, esfera formada.
    pub gather: f32,
    /// 0, formada; 1, recogida en el núcleo.
    pub collapse: f32,
    pub listen: f32,
    pub think: f32,
    pub speak: f32,
    pub level: f32,
    pub mic: f32,
    pub voice: f32,
    pub alpha: f32,
    pub spark: f32,
    /// La corteza ondula. Con menos movimiento, no.
    pub ripples: bool,
    pub energy: f32,
    pub phase: [f32; 3],
    pub pulses: [Pulse; PULSES],
}

/// Un pico de 0 a 1 como se ve. La voz normal ronda picos de 0,05 a 0,4: la raíz los reparte mejor.
pub fn level(peak: f32) -> f32 { (peak.max(0.).sqrt() * 0.85).min(1.) }

fn follow(now: &mut f32, to: f32, dt: f32, rise: f32, fall: f32) { *now += (to - *now) * (1. - (-dt / if to > *now { rise } else { fall }).exp()); }

#[derive(Default)]
pub struct Motion {
    /// Hay algo que dibujar: desde que aparece hasta que termina de despedirse.
    pub visible: bool,
    pub still: bool,
    mood: &'static str,
    time: f32,
    gather: f32,
    collapse: f32,
    listen: f32,
    think: f32,
    speak: f32,
    flash: f32,
    alpha: f32,
    mic: f32,
    voice: f32,
    /// A dónde van el micrófono y la voz.
    heading: (f32, f32),
    phase: [f32; 3],
    pulses: [Pulse; PULSES],
    next: usize,
    /// Cuánto hace del último golpe, con qué fuerza se oía entonces y hacia dónde iba.
    since: f32,
    before: f32,
    way: f32,
}

impl Motion {
    /// Aparece: con el despertar entero, o con un fundido si hay que moverse menos.
    pub fn show(&mut self, still: bool) {
        *self = Self { visible: true, still, mood: "listening", gather: if still { 1. } else { 0. }, alpha: if still { 0. } else { 1. }, flash: if still { 0. } else { 1. }, since: f32::INFINITY, ..Self::default() };
    }

    pub fn hear(&mut self, frame: Frame) {
        if !self.visible { return; }
        (self.mood, self.heading) = (frame.mood, (level(frame.mic), level(frame.voice)));
    }

    fn pulse(&mut self, dt: f32) {
        for pulse in self.pulses.iter_mut().filter(|pulse| pulse.level > 0.) {
            pulse.age = (pulse.age + dt / PULSE).min(1.);
            if pulse.age >= 1. { pulse.level = 0.; }
        }
        let way = match self.mood { "listening" => -1., "speaking" => 1., _ => 0. };
        if way != self.way { (self.way, self.since, self.before) = (way, f32::INFINITY, 0.); }
        self.since += dt;
        if way == 0. { return; }
        let (level, to) = if way < 0. { (self.mic, self.heading.0) } else { (self.voice, self.heading.1) };
        if to < AUDIBLE || level < AUDIBLE { self.before = self.before.min(level); return; }
        // Responde a cada ataque y deja respirar los silencios entre sílabas.
        let rising = level > self.before + 0.065 && self.since >= SPACING;
        if !rising && self.since < SUSTAIN { return; }
        self.pulses[self.next] = Pulse { age: 0., level, way };
        (self.next, self.since, self.before) = ((self.next + 1) % PULSES, 0., level);
    }

    /// Avanza `dt` segundos. `false` cuando ya no queda nada que dibujar.
    pub fn step(&mut self, dt: f32) -> bool {
        if !self.visible { return false; }
        if !self.still { self.time += dt; }
        let is = |mood: &str| if self.mood == mood { 1. } else { 0. };
        let (listening, thinking, speaking, closing) = (is("listening"), is("thinking"), is("speaking"), self.mood == "closing");
        follow(&mut self.listen, listening, dt, 0.14, 0.13);
        follow(&mut self.think, thinking, dt, 0.28, 0.28);
        follow(&mut self.speak, speaking, dt, 0.11, 0.13);
        // Al escuchar sigue el micrófono; al hablar, la voz de trex; al pensar, nada.
        follow(&mut self.mic, listening * self.heading.0, dt, 0.035, 0.115);
        follow(&mut self.voice, speaking * self.heading.1, dt, 0.035, 0.14);
        if !self.still {
            self.pulse(dt);
            self.phase[0] += dt * (1. + self.mic + 2.6 * self.think + 1.5 * self.voice);
            self.phase[1] += dt * self.think;
            self.phase[2] += dt * (1.1 + 2.6 * self.think + self.mic + 2.3 * self.voice);
        }
        self.flash *= (-dt / 0.35).exp();
        if self.still {
            self.alpha = (self.alpha + dt / if closing { -FADE } else { FADE }).clamp(0., 1.);
            if closing && self.alpha <= 0. { self.visible = false; }
        } else {
            self.gather = (self.gather + dt / WAKE).min(1.);
            if closing {
                self.collapse = (self.collapse + dt / CLOSE).min(1.);
                if self.collapse >= 1. { self.visible = false; }
            }
        }
        self.visible
    }

    pub fn shown(&self) -> Shown {
        let level = self.mic.max(self.voice);
        let moving = |value: f32| if self.still { 0. } else { value };
        let energy = if self.still { 0.82 + level * 0.7 } else { 0.78 + level * 0.9 + self.think * 0.22 * (0.5 + 0.5 * (self.time * TAU * 1.15).sin()) + self.flash * 1.4 };
        Shown {
            time: self.time, gather: self.gather, collapse: self.collapse, listen: moving(self.listen), think: moving(self.think), speak: moving(self.speak), level, mic: moving(self.mic), voice: moving(self.voice),
            alpha: self.alpha, spark: moving(self.flash * 1.5 + self.think * 0.12), ripples: !self.still, energy, phase: self.phase, pulses: self.pulses,
        }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    /// Avanza a 60 dibujos por segundo; contesta si sigue a la vista.
    fn run(orb: &mut Motion, seconds: f32) -> bool { (0..(seconds * 60.).ceil() as usize).fold(true, |_, _| orb.step(1. / 60.)) }
    fn hear(orb: &mut Motion, mood: &'static str, mic: f32, voice: f32) { orb.hear(Frame { mood, mic, voice }); }
    fn pulses(orb: &Motion) -> Vec<Pulse> { orb.shown().pulses.into_iter().filter(|pulse| pulse.level > 0.).collect() }
    fn shown(still: bool) -> Motion { let mut orb = Motion::default(); orb.show(still); orb }

    #[test]
    fn hidden_it_draws_nothing_until_it_is_shown() {
        let mut orb = Motion::default();
        assert!(!orb.step(1. / 60.));
        hear(&mut orb, "listening", 0.5, 0.);
        assert!(!orb.step(1. / 60.), "los datos no la enseñan");
    }

    #[test]
    fn waking_gathers_the_particles_with_a_flash() {
        let mut orb = shown(false);
        assert_eq!((orb.shown().gather, orb.flash), (0., 1.));
        assert!(run(&mut orb, WAKE + 0.1));
        assert!(orb.shown().gather == 1. && orb.flash < 0.1 && orb.shown().time > WAKE);
    }

    #[test]
    fn listening_follows_the_microphone_and_speaking_the_voice_of_trex() {
        let mut orb = shown(false);
        hear(&mut orb, "listening", 0.25, 0.9);
        run(&mut orb, 0.5);
        assert!((orb.shown().level - level(0.25)).abs() < 0.02 && orb.shown().speak < 0.01);
        hear(&mut orb, "speaking", 0.9, 0.36);
        run(&mut orb, 1.);
        assert!((orb.shown().level - level(0.36)).abs() < 0.02 && orb.shown().speak > 0.95);
        assert!(pulses(&orb).iter().any(|pulse| pulse.way == 1.));
        hear(&mut orb, "thinking", 0.9, 0.9);
        run(&mut orb, 1.5);
        assert!(orb.shown().level < 0.02 && orb.shown().think > 0.95, "al pensar no responde al sonido");
    }

    #[test]
    fn closing_collapses_into_the_core_and_then_stops() {
        let mut orb = shown(false);
        run(&mut orb, 1.);
        hear(&mut orb, "closing", 0., 0.);
        assert!(run(&mut orb, CLOSE / 2.) && orb.shown().collapse > 0.4);
        assert!(!run(&mut orb, CLOSE) && !orb.visible);
    }

    #[test]
    fn the_microphone_and_the_voice_send_waves_in_opposite_directions() {
        let mut orb = shown(false);
        hear(&mut orb, "listening", 0., 0.8);
        run(&mut orb, 1.);
        assert!(pulses(&orb).is_empty(), "lo que suena no hace ondas de escucha");
        hear(&mut orb, "listening", 0.24, 0.);
        run(&mut orb, 0.07);
        assert_eq!(pulses(&orb).iter().map(|pulse| pulse.way).collect::<Vec<_>>(), [-1.]);
        let age = pulses(&orb)[0].age;
        hear(&mut orb, "listening", 0., 0.);
        run(&mut orb, 0.2);
        assert!(pulses(&orb)[0].age > age, "la onda sigue tras la sílaba");
        run(&mut orb, 0.65);
        assert!(pulses(&orb).is_empty());
        hear(&mut orb, "speaking", 0.8, 0.);
        run(&mut orb, 0.3);
        assert!(pulses(&orb).is_empty(), "el micrófono no manda en la respuesta");
        hear(&mut orb, "speaking", 0., 0.36);
        run(&mut orb, 0.3);
        assert!(!pulses(&orb).is_empty() && pulses(&orb).iter().all(|pulse| pulse.way == 1.) && orb.shown().voice > orb.shown().mic);
    }

    #[test]
    fn silence_and_thinking_make_no_waves_and_showing_it_again_clears_them() {
        let mut orb = shown(false);
        hear(&mut orb, "listening", 0.004, 0.);
        run(&mut orb, 1.5);
        hear(&mut orb, "thinking", 0.5, 0.5);
        run(&mut orb, 0.5);
        assert!(pulses(&orb).is_empty());
        hear(&mut orb, "speaking", 0., 0.5);
        run(&mut orb, 0.2);
        assert!(!pulses(&orb).is_empty());
        orb.show(false);
        assert!(pulses(&orb).is_empty() && orb.shown().phase == [0.; 3]);
    }

    #[test]
    fn with_less_motion_it_fades_in_and_out_and_never_moves() {
        let mut orb = shown(true);
        assert_eq!((orb.shown().gather, orb.shown().alpha), (1., 0.));
        hear(&mut orb, "speaking", 0., 0.5);
        run(&mut orb, 2.);
        let now = orb.shown();
        assert!(now.alpha == 1. && now.time == 0. && now.phase == [0.; 3] && !now.ripples);
        assert_eq!([now.spark, now.speak, now.mic, now.voice], [0.; 4]);
        assert!(pulses(&orb).is_empty() && now.energy > 0.82, "la voz solo cambia el brillo del núcleo");
        hear(&mut orb, "closing", 0., 0.);
        assert!(!run(&mut orb, 0.4) && orb.shown().collapse == 0.);
    }

    #[test]
    fn levels_grow_with_the_root_and_stay_within_one() {
        assert_eq!([level(0.), level(-1.), level(5.)], [0., 0., 1.]);
        assert!(level(0.04) > 0.15 && level(0.04) < level(0.25));
    }
}
