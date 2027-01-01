//! El sonido: el micrófono, los altavoces, el detector de voz y lo que reconoce palabras.
//!
//! [`Device`] es el equipo de verdad. Las pruebas ponen otro: oye de un archivo y no suena por los altavoces.
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Instant;

use serde::Serialize;

/// Un micrófono conectado, para elegirlo en Ajustes.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Microphone {
    /// Identificador del dispositivo en Windows; es lo que se guarda.
    pub id: String,
    pub name: String,
    /// Es el que Windows tiene como entrada predeterminada.
    pub is_default: bool,
}

/// Un trozo de lo que se oye, en mono.
pub struct AudioChunk {
    pub captured_at: Instant,
    pub samples: Vec<f32>,
}

/// Una salida mono de 16 bits. Al soltarla deja de sonar.
pub trait Speaker: Send + Sync {
    /// Encola audio para que suene a continuación de lo que haya.
    fn push(&self, samples: &[i16]);
    /// Calla ya: descarta lo que aún no ha sonado.
    fn clear(&self);
    /// `true` mientras quede algo por sonar.
    fn pending(&self) -> bool;
}

/// Parte lo que se oye en frases. Recibe audio a 16 kHz.
pub trait Detector {
    fn accept(&self, samples: &[f32]);
    /// Alguien está hablando ahora mismo.
    fn detected(&self) -> bool;
    /// La primera frase terminada que aún no se ha recogido.
    fn next(&self) -> Option<Vec<f32>>;
    fn is_empty(&self) -> bool;
    /// Olvida las frases terminadas sin recogerlas.
    fn clear(&self);
    /// Da por terminada la frase en curso.
    fn flush(&self);
    fn reset(&self);
}

/// Pasa una frase a texto. Recibe audio a 16 kHz.
pub trait Recognizer: Send {
    fn transcribe(&self, speech: &[f32]) -> String;
}

/// El nivel de lo que suena por los altavoces de parte de Trex, de 0 a 1.
pub trait Meter {
    fn peak(&mut self) -> f32;
}

pub trait Sound: Send + Sync + 'static {
    /// En este sistema hay voz.
    fn available(&self) -> bool { cfg!(windows) }
    fn microphones(&self) -> Result<Vec<Microphone>, String>;
    /// Abre el micrófono: la frecuencia y los trozos que llegan. Se cierra al soltar el receptor. `raw` es sin el procesado
    /// del controlador y `device`, el elegido; sin él, el predeterminado.
    fn listen(&self, raw: bool, device: Option<String>) -> Result<(u32, Receiver<AudioChunk>), String>;
    fn speaker(&self, rate: u32) -> Result<Box<dyn Speaker>, String>;
    /// Deja listas las bibliotecas de reconocimiento. `folder` es donde se descargan.
    fn prepare(&self, folder: Option<&Path>) -> bool;
    fn detector(&self, models: &Path) -> Result<Box<dyn Detector>, String>;
    /// Carga un Whisper cuantizado («base» o «small») de `models`.
    fn recognizer(&self, models: &Path, size: &str) -> Option<Box<dyn Recognizer>>;
    /// Dice un texto con una voz de este equipo y vuelve cuando termina, o antes si `cancelled` da `true`. `neural` es la
    /// carpeta de la voz de Trex, si está instalada.
    fn say(&self, text: &str, neural: Option<&Path>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<(), String>;
    fn meter(&self) -> Box<dyn Meter>;
}

/// El sonido de este equipo.
pub struct Device;

#[cfg(windows)]
mod device {
    use std::path::Path;
    use std::sync::mpsc::Receiver;
    use std::time::Instant;

    use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineWhisperModelConfig, SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};

    use super::{AudioChunk, Detector, Device, Meter, Microphone, Recognizer, Sound, Speaker};
    use crate::engine::{RATE, VAD_WINDOW};
    use crate::{capture, models, orb, playback, speech};

    fn path(folder: &Path, name: &str) -> Option<String> { Some(folder.join(name).to_string_lossy().into_owned()) }

    impl Sound for Device {
        fn microphones(&self) -> Result<Vec<Microphone>, String> { capture::list() }
        fn listen(&self, raw: bool, device: Option<String>) -> Result<(u32, Receiver<AudioChunk>), String> { capture::start(raw, device) }
        fn speaker(&self, rate: u32) -> Result<Box<dyn Speaker>, String> { Ok(Box::new(playback::Playback::start(rate)?)) }
        fn prepare(&self, folder: Option<&Path>) -> bool { models::load_runtime(folder) }

        fn detector(&self, models: &Path) -> Result<Box<dyn Detector>, String> {
            let silero_vad = SileroVadModelConfig {
                model: path(models, "silero_vad.onnx"),
                threshold: 0.5,
                min_silence_duration: 0.5,
                min_speech_duration: 0.25,
                window_size: VAD_WINDOW as i32,
                max_speech_duration: 15.0,
            };
            let config = VadModelConfig { silero_vad, sample_rate: RATE, num_threads: 1, ..Default::default() };
            Ok(Box::new(VoiceActivityDetector::create(&config, 30.0).ok_or("No se pudo cargar el detector de voz.")?))
        }

        fn recognizer(&self, models: &Path, size: &str) -> Option<Box<dyn Recognizer>> {
            let started = Instant::now();
            let mut config = OfflineRecognizerConfig::default();
            config.model_config.whisper = OfflineWhisperModelConfig {
                encoder: path(models, &format!("{size}-encoder.int8.onnx")),
                decoder: path(models, &format!("{size}-decoder.int8.onnx")),
                language: Some("es".into()),
                task: Some("transcribe".into()),
                ..Default::default()
            };
            config.model_config.tokens = path(models, &format!("{size}-tokens.txt"));
            config.model_config.num_threads = 4;
            let recognizer = OfflineRecognizer::create(&config)?;
            if cfg!(debug_assertions) { eprintln!("[voz] Whisper {size} cargado en {} ms", started.elapsed().as_millis()); }
            Some(Box::new(recognizer))
        }

        fn say(&self, text: &str, neural: Option<&Path>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<(), String> { speech::speak(text, neural, cancelled) }
        fn meter(&self) -> Box<dyn Meter> { Box::new(orb::meter::OutputMeter::new()) }
    }

    impl Speaker for playback::Playback {
        fn push(&self, samples: &[i16]) { self.push(samples); }
        fn clear(&self) { self.clear(); }
        fn pending(&self) -> bool { self.pending() }
    }

    impl Detector for VoiceActivityDetector {
        fn accept(&self, samples: &[f32]) { self.accept_waveform(samples); }
        fn detected(&self) -> bool { self.detected() }
        fn next(&self) -> Option<Vec<f32>> {
            let segment = self.front()?;
            let speech = segment.samples().to_vec();
            drop(segment);
            self.pop();
            Some(speech)
        }
        fn is_empty(&self) -> bool { self.is_empty() }
        fn clear(&self) { self.clear(); }
        fn flush(&self) { self.flush(); }
        fn reset(&self) { self.reset(); }
    }

    impl Recognizer for OfflineRecognizer {
        fn transcribe(&self, speech: &[f32]) -> String {
            let stream = self.create_stream();
            stream.accept_waveform(RATE, speech);
            self.decode(&stream);
            stream.get_result().map(|result| result.text.trim().to_string()).unwrap_or_default()
        }
    }
}

#[cfg(not(windows))]
impl Sound for Device {
    fn microphones(&self) -> Result<Vec<Microphone>, String> { Ok(Vec::new()) }
    fn listen(&self, _: bool, _: Option<String>) -> Result<(u32, Receiver<AudioChunk>), String> { Err(crate::voice::ONLY_WINDOWS.into()) }
    fn speaker(&self, _: u32) -> Result<Box<dyn Speaker>, String> { Err(crate::voice::ONLY_WINDOWS.into()) }
    fn prepare(&self, _: Option<&Path>) -> bool { false }
    fn detector(&self, _: &Path) -> Result<Box<dyn Detector>, String> { Err(crate::voice::ONLY_WINDOWS.into()) }
    fn recognizer(&self, _: &Path, _: &str) -> Option<Box<dyn Recognizer>> { None }
    fn say(&self, _: &str, _: Option<&Path>, _: &(dyn Fn() -> bool + Sync)) -> Result<(), String> { Err("La voz de trex solo funciona en Windows por ahora.".into()) }
    fn meter(&self) -> Box<dyn Meter> { struct Silence; impl Meter for Silence { fn peak(&mut self) -> f32 { 0. } } Box::new(Silence) }
}
