//! Cómo se cuenta el estado de la voz. De `src/voice.ts`.
use serde::Deserialize;
use trex_voice::{CloudVoice, Microphone, VoiceStatus};

use crate::ui::Choice;

/// Una frase dirigida a trex: llegó con «oye trex» o dentro de la conversación.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Utterance { pub text: String, pub command: String, pub wake: bool, pub at: u64 }

impl Utterance {
    /// La orden, o un aviso si solo se dijo el nombre.
    pub fn label(&self) -> &str { let said = self.command.trim(); if said.is_empty() { "(solo te llamó)" } else { said } }
}

/// Lo que capta el micrófono ahora mismo, unas cuatro veces por segundo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
pub struct Level { pub peak: f32, pub voice: bool, pub deaf: bool }

pub const POSITIONS: [(&str, &str, &str); 3] = [
    ("corner", "Esquina inferior derecha", ""), ("center", "Centro, abajo", ""), ("trex", "Sobre trex", "En el centro de su ventana; si está minimizada, en la esquina"),
];
pub const SIZES: [(&str, &str, &str); 3] = [("small", "Pequeña", "200 px"), ("medium", "Mediana", "260 px"), ("large", "Grande", "320 px")];

pub fn choices(list: &[(&'static str, &'static str, &'static str)]) -> Vec<Choice> {
    list.iter().map(|(value, label, detail)| { let choice = Choice::new(*value, *label); if detail.is_empty() { choice } else { choice.detail(*detail) } }).collect()
}

/// Primero «el del sistema», luego los conectados. El elegido que ya no está sigue a la vista: mientras tanto se usa el del sistema.
pub fn microphones(list: &[Microphone], chosen: &str) -> Vec<Choice> {
    let system = Choice::new("", "Predeterminado del sistema");
    let mut all = vec![match list.iter().find(|one| one.is_default) { Some(one) => system.detail(one.name.clone()), None => system }];
    all.extend(list.iter().map(|one| Choice::new(one.id.clone(), one.name.clone())));
    if !chosen.is_empty() && !list.iter().any(|one| one.id == chosen) { all.push(Choice::new(chosen.to_string(), "Micrófono no conectado").detail("Se usa el predeterminado hasta que vuelva")); }
    all
}

/// Las voces de ElevenLabs. La elegida sigue a la vista aunque no se haya cargado la lista.
pub fn cloud_voices(list: &[CloudVoice], chosen: &str) -> Vec<Choice> {
    let mut all: Vec<Choice> = list.iter().map(|voice| { let choice = Choice::new(voice.id.clone(), voice.name.clone()); if voice.detail.is_empty() { choice } else { choice.detail(voice.detail.clone()) } }).collect();
    if !chosen.is_empty() && !list.iter().any(|voice| voice.id == chosen) { all.insert(0, Choice::new(chosen.to_string(), "Voz elegida").detail("Carga las voces para ver su nombre")); }
    all
}

/// Altura del medidor, de 0 a 1. La escala no es lineal: la voz normal ronda entre el 10 y el 30 % del máximo.
pub fn height(peak: f32) -> f32 { (peak.clamp(0., 1.).sqrt() * 100.).round() / 100. }

pub fn phase(phase: &str) -> &'static str {
    match phase {
        "loading" => "Preparando…", "idle" => "En espera", "hearing" => "Te oigo…", "transcribing" => "Entendiendo…", "speaking" => "Hablando",
        "live" => "En llamada", "dictating" => "Dictando", _ => "Apagado",
    }
}

/// Qué dibuja el micrófono de la cabecera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Idle, Hearing, Working, Speaking, Live, Dictating }

/// Cómo va una llamada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line { Connecting, Reconnecting, Talking }

/// Lo que hace trex, lo más concreto primero, y lo que se dice al pasar el ratón.
pub fn indicator(phase: &str, thinking: bool, live: Option<Line>) -> (Kind, &'static str) {
    match (live, phase) {
        (Some(Line::Reconnecting), _) => (Kind::Live, "Reconectando la llamada… · clic para colgar"),
        (Some(Line::Connecting), _) => (Kind::Live, "Conectando la llamada…"),
        (Some(Line::Talking), _) | (None, "live") => (Kind::Live, "En llamada · clic para colgar"),
        (None, "dictating") => (Kind::Dictating, "Dictando"),
        (None, "hearing") => (Kind::Hearing, "Te oigo…"),
        (None, "transcribing") => (Kind::Working, "Entendiendo…"),
        // Mientras se prepara la respuesta el micrófono ya está en espera: se dice que piensa.
        _ if thinking => (Kind::Working, "Pensando…"),
        (None, "speaking") => (Kind::Speaking, "Hablando · clic para callar"),
        _ => (Kind::Idle, "En espera: di «oye trex»"),
    }
}

/// Qué le falta a la llamada para funcionar.
pub fn call_lacks(status: &VoiceStatus) -> Option<&'static str> {
    (status.mode == "live" && !status.has_gemini_key).then_some("Falta tu clave de Gemini: hasta que la guardes, trex responde en modo local.")
}

/// Qué le falta a la voz de ElevenLabs, o por qué no sonó la última vez.
pub fn speech_lacks(status: &VoiceStatus) -> Option<String> {
    if status.speech != "elevenlabs" { return None; }
    if !status.has_cloud_key { return Some("Falta tu clave de ElevenLabs: hasta que la guardes, trex usa la voz local.".into()); }
    if status.cloud_voice.is_empty() { return Some("Elige una voz de ElevenLabs; mientras tanto trex usa la voz local.".into()); }
    status.speech_error.as_ref().map(|why| format!("{why} Se usó la voz local."))
}

/// El estado en una palabra, para la cabecera de Ajustes. Primero lo que impide escuchar.
pub fn state(status: &VoiceStatus) -> &'static str {
    if !status.supported { return "No disponible"; }
    if !status.enabled { return "Apagado"; }
    if status.downloading { return "Descargando"; }
    if !status.models_installed { return "Faltan modelos"; }
    match status.phase { "off" if status.error.is_some() => "Con error", "off" => "Arrancando…", "loading" => "Preparando…", _ => "Escuchando" }
}

/// El micrófono está abierto y trex atiende.
pub fn listening(status: &VoiceStatus) -> bool { status.enabled && !matches!(status.phase, "off" | "loading") }

/// Cuánto lleva la descarga, de 0 a 1.
pub fn downloaded(status: &VoiceStatus) -> f32 { if status.total_bytes == 0 { 0. } else { (status.downloaded_bytes as f32 / status.total_bytes as f32).clamp(0., 1.) } }

pub fn megabytes(bytes: u64) -> String { format!("{} MB", (bytes as f64 / 1_048_576.).round() as u64) }

/// Qué falta por descargar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing { Nothing, All, Speech }

pub fn missing(status: &VoiceStatus) -> Missing {
    match (status.models_installed, status.speech_installed) { (false, _) => Missing::All, (true, false) => Missing::Speech, _ => Missing::Nothing }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn status(change: impl FnOnce(&mut VoiceStatus)) -> VoiceStatus {
        let mut status = VoiceStatus { supported: true, enabled: true, raw_capture: true, phase: "idle", models_installed: true, total_bytes: 161_253_144, ..Default::default() };
        change(&mut status);
        status
    }
    fn pairs(list: Vec<Choice>) -> Vec<(String, String, Option<String>)> { list.into_iter().map(|one| (one.value.to_string(), one.label.to_string(), one.detail.map(|detail| detail.to_string()))).collect() }
    fn pair(value: &str, label: &str, detail: Option<&str>) -> (String, String, Option<String>) { (value.into(), label.into(), detail.map(String::from)) }

    #[test]
    fn the_state_says_first_what_keeps_it_from_listening() {
        let said = |change: fn(&mut VoiceStatus)| state(&status(change));
        assert_eq!(said(|now| now.supported = false), "No disponible");
        assert_eq!(said(|now| now.enabled = false), "Apagado");
        assert_eq!(said(|now| (now.downloading, now.models_installed) = (true, false)), "Descargando");
        assert_eq!(said(|now| (now.models_installed, now.phase) = (false, "off")), "Faltan modelos");
        assert_eq!(said(|now| (now.phase, now.error) = ("off", Some("El micrófono dejó de responder.".into()))), "Con error");
        assert_eq!(said(|now| now.phase = "off"), "Arrancando…");
        assert_eq!((said(|now| now.phase = "loading"), said(|now| now.phase = "hearing")), ("Preparando…", "Escuchando"));
        let on = |change: fn(&mut VoiceStatus)| listening(&status(change));
        assert!(on(|_| ()) && on(|now| now.phase = "transcribing"));
        assert!(!on(|now| now.phase = "loading") && !on(|now| now.phase = "off") && !on(|now| now.enabled = false));
    }

    #[test]
    fn downloads_are_counted_and_only_what_is_missing_is_offered() {
        let far = |done, total| downloaded(&status(|now| (now.downloaded_bytes, now.total_bytes) = (done, total)));
        assert_eq!([far(0, 0), far(80_626_572, 161_253_144), far(999_999_999, 161_253_144)], [0., 0.5, 1.]);
        assert_eq!(megabytes(161_253_144), "154 MB");
        let lacks = |models, speech| missing(&status(|now| (now.models_installed, now.speech_installed) = (models, speech)));
        assert_eq!([lacks(false, false), lacks(false, true), lacks(true, false), lacks(true, true)], [Missing::All, Missing::All, Missing::Speech, Missing::Nothing]);
    }

    #[test]
    fn a_choice_that_is_gone_stays_in_sight() {
        let list = [Microphone { id: "a".into(), name: "Varios micrófonos".into(), is_default: true }, Microphone { id: "b".into(), name: "Auriculares".into(), is_default: false }];
        assert_eq!(pairs(microphones(&list, "")), [pair("", "Predeterminado del sistema", Some("Varios micrófonos")), pair("a", "Varios micrófonos", None), pair("b", "Auriculares", None)]);
        assert_eq!(microphones(&list, "b").len(), 3);
        assert_eq!(pairs(microphones(&list, "x"))[3], pair("x", "Micrófono no conectado", Some("Se usa el predeterminado hasta que vuelva")));
        assert_eq!(pairs(microphones(&[], "")), [pair("", "Predeterminado del sistema", None)]);
        let voices = [CloudVoice { id: "a".into(), name: "Valentina".into(), detail: "es · mexican".into() }, CloudVoice { id: "b".into(), name: "Mateo".into(), detail: String::new() }];
        assert_eq!(pairs(cloud_voices(&voices, "a")), [pair("a", "Valentina", Some("es · mexican")), pair("b", "Mateo", None)]);
        assert_eq!(pairs(cloud_voices(&[], "z")), [pair("z", "Voz elegida", Some("Carga las voces para ver su nombre"))]);
        assert!(cloud_voices(&[], "").is_empty());
    }

    #[test]
    fn the_meter_is_readable_at_normal_volume() { assert_eq!([0., 0.04, 0.25, 5., -1.].map(height), [0., 0.2, 0.5, 1., 0.]); }

    #[test]
    fn what_is_paid_says_what_it_lacks_and_falls_back_to_this_computer() {
        let call = |mode: &str, key| call_lacks(&status(|now| (now.mode, now.has_gemini_key) = (mode.into(), key))).is_some();
        assert!(!call("local", false) && !call("live", true) && call("live", false));
        let speech = |change: fn(&mut VoiceStatus)| speech_lacks(&status(|now| { (now.speech, now.has_cloud_key, now.cloud_voice) = ("elevenlabs".into(), true, "21m00".into()); change(now); }));
        assert_eq!((speech(|now| (now.speech, now.has_cloud_key) = ("local".into(), false)), speech(|_| ())), (None, None));
        assert!(speech(|now| now.has_cloud_key = false).unwrap().contains("clave de ElevenLabs") && speech(|now| now.cloud_voice.clear()).unwrap().contains("Elige una voz"));
        assert_eq!(speech(|now| now.speech_error = Some("Sin saldo.".into())).unwrap(), "Sin saldo. Se usó la voz local.");
    }

    #[test]
    fn the_microphone_shows_one_thing_at_a_time() {
        let quiet = |phase| indicator(phase, false, None).0;
        assert_eq!(["idle", "hearing", "transcribing", "speaking", "dictating", "live"].map(quiet), [Kind::Idle, Kind::Hearing, Kind::Working, Kind::Speaking, Kind::Dictating, Kind::Live]);
        assert_eq!(indicator("idle", true, None), (Kind::Working, "Pensando…"));
        assert_eq!(indicator("hearing", true, None).0, Kind::Hearing);
        for (line, label) in [(Line::Connecting, "Conectando la llamada…"), (Line::Reconnecting, "Reconectando la llamada… · clic para colgar"), (Line::Talking, "En llamada · clic para colgar")] {
            assert_eq!(indicator("live", false, Some(line)), (Kind::Live, label));
        }
    }

    #[test]
    fn only_the_name_is_told_apart_from_an_order() {
        let said = |command: &str| Utterance { command: command.into(), ..Default::default() };
        assert_eq!((said("  ").label(), said(" abre el chat ").label()), ("(solo te llamó)", "abre el chat"));
    }
}
