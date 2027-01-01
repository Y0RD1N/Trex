//! Dictado por voz en el campo de texto de un chat.
//!
//! Reutiliza el motor del modo llamada (micrófono, detector de voz y Whisper),
//! pero aquí todo lo que se oye se escribe: no hace falta decir "oye trex".
//! Construye una muestra provisional acotada y limpia lo que devuelve Whisper.

use std::collections::VecDeque;

pub struct PreviewAudio {
    rate: usize,
    lead: VecDeque<f32>,
    speech: Vec<f32>,
    last: usize,
}

impl PreviewAudio {
    pub fn new(rate: usize) -> Self {
        Self { rate, lead: VecDeque::new(), speech: Vec::new(), last: 0 }
    }

    pub fn push(&mut self, samples: &[f32], speaking: bool) {
        if !speaking && self.speech.is_empty() {
            self.lead.extend(samples);
            let excess = self.lead.len().saturating_sub(self.rate * 2 / 5);
            self.lead.drain(..excess);
            return;
        }
        if self.speech.is_empty() { self.speech.extend(self.lead.drain(..)); }
        let remaining = (self.rate * 16).saturating_sub(self.speech.len());
        self.speech.extend_from_slice(&samples[..remaining.min(samples.len())]);
    }

    /// Reprocesar los fragmentos largos cuesta más. Se espacia la siguiente vista
    /// previa sin aplazar nunca el resultado definitivo que entrega el detector.
    pub fn take_preview(&mut self) -> Option<Vec<f32>> {
        let interval = if self.speech.len() > self.rate * 5 { self.rate * 3 / 2 } else { self.rate * 4 / 5 };
        if self.speech.len().saturating_sub(self.last) < interval { return None; }
        self.last = self.speech.len();
        Some(self.speech.clone())
    }

    pub fn reset(&mut self) {
        self.lead.clear();
        self.speech.clear();
        self.last = 0;
    }
}

/// Whisper describe el ruido con una acotación («[Música]», «(Ruido de la pared)»)
/// en vez de callar. Eso no lo dijo nadie: una frase que sea solo acotaciones se
/// descarta, y las acotaciones sueltas se quitan del resto.
pub fn clean(text: &str) -> Option<String> {
    let mut kept = String::new();
    let mut closing: Option<char> = None;
    for c in text.chars() {
        match closing {
            Some(end) if c == end => closing = None,
            Some(_) => {}
            None if c == '[' => closing = Some(']'),
            None if c == '(' => closing = Some(')'),
            None => kept.push(c),
        }
    }
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    // Sin ninguna letra ni número no hay nada que escribir (queda un signo suelto).
    kept.chars().any(char::is_alphanumeric).then_some(kept)
}

#[cfg(test)]
mod tests {
    use super::{clean, PreviewAudio};

    #[test]
    fn previews_need_speech_and_keep_only_a_short_lead() {
        let mut audio = PreviewAudio::new(1000);
        audio.push(&[0.; 3000], false);
        assert!(audio.take_preview().is_none());
        audio.push(&[1.; 399], true);
        assert!(audio.take_preview().is_none());
        audio.push(&[1.; 1], true);
        let first = audio.take_preview().unwrap();
        assert_eq!((first.len(), first.iter().filter(|sample| **sample == 0.).count()), (800, 400));
        assert!(audio.take_preview().is_none());
        audio.push(&[1.; 50_000], true);
        assert_eq!(audio.take_preview().unwrap().len(), 16_000);
        audio.reset();
        assert!(audio.take_preview().is_none());
    }

    #[test]
    fn noise_descriptions_are_not_dictated() {
        assert_eq!(clean("[Música]"), None);
        assert_eq!(clean("(Ruido de la pared)"), None);
        assert_eq!(clean("  [Música]  (Aplausos) "), None);
        assert_eq!(clean("(Ruido"), None);
        assert_eq!(clean(""), None);
        assert_eq!(clean("..."), None);
    }

    #[test]
    fn speech_is_kept_and_tidied() {
        assert_eq!(clean("  Corre los tests   y dime qué falla. ").as_deref(), Some("Corre los tests y dime qué falla."));
        assert_eq!(clean("[Música] Abre el archivo de voz.").as_deref(), Some("Abre el archivo de voz."));
        assert_eq!(clean("Sí").as_deref(), Some("Sí"));
    }
}
