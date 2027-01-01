/**
 * Esfera de voz: cómo se mueve según lo que cuenta el motor (ver `crates/trex-voice/src/orb.rs`).
 *
 * Rust manda unos 30 fotogramas de datos por segundo: qué hace trex (escucha, piensa,
 * habla o se despide) y los picos del micrófono y de su voz. Aquí se suavizan a la
 * frecuencia de la pantalla y se convierten en los valores que dibuja `renderer.ts`.
 * Sin DOM ni WebGL, para poder probarlo.
 *
 * Con movimiento reducido no gira ni ondula nada: la esfera aparece y se va con un
 * fundido y la voz solo cambia el brillo del núcleo.
 */

export type OrbMood = "listening" | "thinking" | "speaking" | "closing";
export type OrbFrame = { mood: OrbMood; mic: number; voice: number };

export type OrbUniforms = {
  time: number;
  /** 0 → partículas dispersas, 1 → esfera formada. */
  gather: number;
  /** 0 → formada, 1 → colapsada en el núcleo. */
  collapse: number;
  listen: number;
  think: number;
  speak: number;
  level: number;
  mic: number;
  voice: number;
  flash: number;
  alpha: number;
  spark: number;
  /** 0 con movimiento reducido: la corteza no ondula. */
  ripple: number;
  energy: number;
  phase: [number, number, number];
  /** Cada pulso de audio guarda avance, intensidad y dirección en la esfera. */
  pulses: Float32Array;
};

const TAU = Math.PI * 2;
/** Lo que dura cada transición, en segundos. */
export const WAKE_SECONDS = 0.95;
export const CLOSE_SECONDS = 0.6;
const FADE_SECONDS = 0.25;
export const ORB_PULSE_COUNT = 5;
const PULSE_SECONDS = 0.64;
const PULSE_SPACING = 0.14;
const PULSE_SUSTAIN = 0.31;
const PULSE_LEVEL = 0.105;

/** Pico de 0 a 1 → nivel visual. La voz normal ronda picos de 0,05–0,4; la raíz los reparte mejor. */
export const levelOf = (peak: number): number => Math.min(1, Math.sqrt(Math.max(0, peak)) * 0.85);

const follow = (current: number, target: number, dt: number, rise: number, fall: number): number =>
  current + (target - current) * (1 - Math.exp(-dt / (target > current ? rise : fall)));

export class OrbAnimation {
  /** Hay algo que dibujar: desde que aparece hasta que termina de despedirse. */
  visible = false;
  reduced = false;
  private mood: OrbMood = "listening";
  private time = 0;
  private gather = 1;
  private collapse = 0;
  private listen = 0;
  private think = 0;
  private speak = 0;
  private flash = 0;
  private alpha = 1;
  private mic = 0;
  private voice = 0;
  private micTarget = 0;
  private voiceTarget = 0;
  private readonly phase: [number, number, number] = [0, 0, 0];
  private readonly pulses = new Float32Array(ORB_PULSE_COUNT * 3);
  private nextPulse = 0;
  private sincePulse = Infinity;
  private lastPulseLevel = 0;
  private pulseDirection = 0;

  /** Aparece: con el despertar entero, o con un fundido si hay que reducir el movimiento. */
  show(reduced: boolean): void {
    this.visible = true;
    this.reduced = reduced;
    this.mood = "listening";
    this.time = 0;
    this.phase.fill(0);
    this.collapse = 0;
    this.gather = reduced ? 1 : 0;
    this.alpha = reduced ? 0 : 1;
    this.flash = reduced ? 0 : 1;
    this.listen = this.think = this.speak = this.mic = this.voice = this.micTarget = this.voiceTarget = 0;
    this.pulses.fill(0);
    this.nextPulse = this.lastPulseLevel = this.pulseDirection = 0;
    this.sincePulse = Infinity;
  }

  frame(frame: OrbFrame): void {
    if (!this.visible) return;
    this.mood = frame.mood;
    this.micTarget = levelOf(frame.mic);
    this.voiceTarget = levelOf(frame.voice);
  }

  private advancePulses(dt: number): void {
    for (let index = 0; index < this.pulses.length; index += 3) {
      if (!this.pulses[index + 1]) continue;
      const age = this.pulses[index] + dt / PULSE_SECONDS;
      this.pulses[index] = Math.min(1, age);
      if (age >= 1) this.pulses[index + 1] = 0;
    }

    const direction = this.mood === "listening" ? -1 : this.mood === "speaking" ? 1 : 0;
    if (direction !== this.pulseDirection) {
      this.pulseDirection = direction;
      this.sincePulse = Infinity;
      this.lastPulseLevel = 0;
    }
    this.sincePulse += dt;
    if (!direction) return;
    const level = direction < 0 ? this.mic : this.voice;
    const target = direction < 0 ? this.micTarget : this.voiceTarget;
    if (target < PULSE_LEVEL || level < PULSE_LEVEL) {
      this.lastPulseLevel = Math.min(this.lastPulseLevel, level);
      return;
    }
    const rising = level > this.lastPulseLevel + 0.065 && this.sincePulse >= PULSE_SPACING;
    if (!rising && this.sincePulse < PULSE_SUSTAIN) return;

    // Reacciona a los ataques y deja respirar los silencios entre sílabas.
    this.pulses.set([0, level, direction], this.nextPulse * 3);
    this.nextPulse = (this.nextPulse + 1) % ORB_PULSE_COUNT;
    this.sincePulse = 0;
    this.lastPulseLevel = level;
  }

  /** Avanza `dt` segundos. Devuelve `false` cuando ya no queda nada que dibujar. */
  step(dt: number): boolean {
    if (!this.visible) return false;
    const reduced = this.reduced;
    if (!reduced) this.time += dt;
    const mood = this.mood;
    this.listen = follow(this.listen, mood === "listening" ? 1 : 0, dt, 0.14, 0.13);
    this.think = follow(this.think, mood === "thinking" ? 1 : 0, dt, 0.28, 0.28);
    this.speak = follow(this.speak, mood === "speaking" ? 1 : 0, dt, 0.11, 0.13);
    // Escuchando sigue tu micrófono; hablando, la voz de trex; pensando, nada.
    this.mic = follow(this.mic, mood === "listening" ? this.micTarget : 0, dt, 0.035, 0.115);
    this.voice = follow(this.voice, mood === "speaking" ? this.voiceTarget : 0, dt, 0.035, 0.14);
    if (!reduced) {
      this.advancePulses(dt);
      this.phase[0] += dt * (1 + this.mic + 2.6 * this.think + 1.5 * this.voice);
      this.phase[1] += dt * this.think;
      this.phase[2] += dt * (1.1 + 2.6 * this.think + this.mic + 2.3 * this.voice);
    }
    this.flash *= Math.exp(-dt / 0.35);
    if (reduced) {
      this.gather = 1;
      this.alpha = mood === "closing" ? Math.max(0, this.alpha - dt / FADE_SECONDS) : Math.min(1, this.alpha + dt / FADE_SECONDS);
      if (mood === "closing" && this.alpha <= 0) this.visible = false;
    } else {
      this.gather = Math.min(1, this.gather + dt / WAKE_SECONDS);
      if (mood === "closing") {
        this.collapse = Math.min(1, this.collapse + dt / CLOSE_SECONDS);
        if (this.collapse >= 1) this.visible = false;
      }
    }
    return this.visible;
  }

  uniforms(): OrbUniforms {
    const level = Math.max(this.mic, this.voice);
    const reduced = this.reduced;
    const energy = reduced
      ? 0.82 + level * 0.7
      : 0.78 + level * 0.9 + this.think * 0.22 * (0.5 + 0.5 * Math.sin(this.time * TAU * 1.15)) + this.flash * 1.4;
    return {
      time: this.time,
      gather: this.gather,
      collapse: this.collapse,
      listen: reduced ? 0 : this.listen,
      think: reduced ? 0 : this.think,
      speak: reduced ? 0 : this.speak,
      level,
      mic: reduced ? 0 : this.mic,
      voice: reduced ? 0 : this.voice,
      flash: this.flash,
      alpha: this.alpha,
      spark: reduced ? 0 : this.flash * 1.5 + this.think * 0.12,
      ripple: reduced ? 0 : 1,
      energy,
      phase: [...this.phase] as [number, number, number],
      pulses: this.pulses,
    };
  }
}
