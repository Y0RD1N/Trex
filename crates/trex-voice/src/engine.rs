//! El motor: micrófono → detector de voz → Whisper, o la llamada en tiempo real.
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sherpa_onnx::LinearResampler;

use crate::dictation::{clean, PreviewAudio};
use crate::live::{self, LiveLink, LiveOptions};
use crate::models::dictation_installed;
use crate::voice::{summon, DictationRequest, Inner, VoiceConfig, CONVERSATION_WINDOW};
use crate::{keys, lock, wake, Detector, Recognizer, Sound};

const EVENT_UTTERANCE: &str = "voice://utterance";
const EVENT_LEVEL: &str = "voice://level";
pub const RATE: i32 = 16_000;
pub const VAD_WINDOW: usize = 512;
/// Whisper ocupa cientos de MB mientras está cargado. Se carga en cuanto el
/// detector oye voz (la frase aún no ha terminado, así que la carga no se nota)
/// y se libera tras este tiempo sin transcribir nada, fuera de una conversación.
const WHISPER_IDLE: Duration = Duration::from_secs(120);
/// Muestras del arranque de una frase que bastan para saber si empieza por «oye trex» (3,5 s).
const WAKE_PROBE: usize = RATE as usize * 7 / 2;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Utterance {
    /// Lo que Whisper entendió, completo.
    text: String,
    /// La orden: el texto sin el "oye trex" inicial.
    command: String,
    /// `true` si la frase llamó a trex; `false` si llegó dentro de la ventana de conversación.
    wake: bool,
    at: u64,
}

/// Nivel del micrófono para el medidor de Ajustes.
#[derive(Clone, Serialize)]
struct Level {
    /// Pico del último tramo, de 0 a 1.
    peak: f32,
    /// El detector cree que alguien está hablando.
    voice: bool,
    /// trex está hablando y no escucha.
    deaf: bool,
}

/// Abre una llamada en tiempo real si hay clave.
fn start_live(inner: &Arc<Inner>, config: &VoiceConfig, first_words: &str) -> Option<LiveLink> {
    let key = keys::load(&*inner.app, "gemini")?;
    let options = LiveOptions { key, voice: config.live_voice.clone(), barge_in: config.barge_in, first_words: first_words.to_string() };
    Some(live::start(inner.app.clone(), inner.live.clone(), options))
}

fn load_base(sound: &dyn Sound, models: &Path) -> Result<Box<dyn Recognizer>, String> {
    sound.recognizer(models, "base").ok_or_else(|| "No se pudo cargar el modelo de reconocimiento de voz.".into())
}

enum Decode {
    Partial(u32, Vec<f32>),
    Final(u32, Vec<f32>),
    End,
}

struct DictationDecoder {
    jobs: SyncSender<Decode>,
    pending: Arc<AtomicUsize>,
    finalized: Arc<AtomicU32>,
}

impl DictationDecoder {
    fn start(inner: &Arc<Inner>, request: &Arc<DictationRequest>, models: &Path,
             mut base: Option<Box<dyn Recognizer>>) -> Result<Self, String> {
        let (jobs, receiver) = sync_channel(8);
        let pending = Arc::new(AtomicUsize::new(1));
        let finalized = Arc::new(AtomicU32::new(0));
        let load = models.to_path_buf();
        let small = inner.dictation_dir().filter(|dir| dictation_installed(dir));
        if small.is_some() { base = None; }
        let sound = inner.app.sound();
        let inner = inner.clone();
        let request = request.clone();
        let queued = pending.clone();
        let done = finalized.clone();
        std::thread::Builder::new().name("trex-dictation".into()).spawn(move || {
            if !request.current(&inner) { return; }
            let model = small.as_deref().and_then(|dir| sound.recognizer(dir, "small"))
                .or(base).map_or_else(|| load_base(&*sound, &load), Ok);
            queued.fetch_sub(1, Ordering::AcqRel);
            let model = match model {
                Ok(model) => model,
                Err(error) => { request.end(&inner, Some(error)); return; }
            };
            while let Ok(job) = receiver.recv() {
                if !request.current(&inner) { return; }
                match job {
                    Decode::End => { request.end(&inner, None); return; }
                    Decode::Partial(segment, speech) => {
                        let relevant = || segment >= done.load(Ordering::Acquire) && request.finish_at().is_none();
                        if relevant() {
                            let text = clean(&model.transcribe(&speech));
                            if let Some(text) = text.filter(|_| relevant()) {
                                request.emit(&inner, "partial", Some(segment), Some(text));
                            }
                        }
                    }
                    Decode::Final(segment, speech) => {
                        let text = clean(&model.transcribe(&speech)).unwrap_or_default();
                        request.emit(&inner, "final", Some(segment), Some(text));
                    }
                }
                queued.fetch_sub(1, Ordering::AcqRel);
            }
        }).map_err(|error| format!("No se pudo iniciar el reconocimiento del dictado: {error}"))?;
        Ok(Self { jobs, pending, finalized })
    }

    fn send_required(&self, job: Decode) -> Result<(), String> {
        self.pending.fetch_add(1, Ordering::AcqRel);
        if self.jobs.try_send(job).is_err() {
            self.pending.fetch_sub(1, Ordering::AcqRel);
            return Err("El reconocimiento de voz no pudo procesar el audio pendiente.".into());
        }
        Ok(())
    }

    fn preview(&self, segment: u32, audio: &mut PreviewAudio) {
        // Una inferencia a la vez, sin acumular parciales que van a quedar viejos.
        if self.pending.load(Ordering::Acquire) == 0 {
            if let Some(samples) = audio.take_preview() {
                let _ = self.send_required(Decode::Partial(segment, samples));
            }
        }
    }

    fn final_segment(&self, segment: u32, speech: Vec<f32>) -> Result<(), String> {
        self.finalized.store(segment.saturating_add(1), Ordering::Release);
        self.send_required(Decode::Final(segment, speech))
    }
}

struct DictationCapture {
    request: Arc<DictationRequest>,
    decoder: DictationDecoder,
    preview: PreviewAudio,
    segment: u32,
}

impl DictationCapture {
    fn drain(&mut self, vad: &dyn Detector) -> Result<(), String> {
        while let Some(speech) = vad.next() {
            self.decoder.final_segment(self.segment, speech)?;
            self.segment = self.segment.saturating_add(1);
            self.preview.reset();
        }
        Ok(())
    }

    fn feed(&mut self, vad: &dyn Detector, window: &[f32]) -> Result<(), String> {
        vad.accept(window);
        self.preview.push(window, vad.detected());
        self.drain(vad)
    }

    fn feed_samples(&mut self, vad: &dyn Detector, pending: &mut Vec<f32>, samples: &[f32]) -> Result<(), String> {
        pending.extend_from_slice(samples);
        let whole = pending.len() / VAD_WINDOW * VAD_WINDOW;
        for window in pending[..whole].as_chunks::<VAD_WINDOW>().0 { self.feed(vad, window)?; }
        pending.drain(..whole);
        Ok(())
    }
}

/// En una llamada solo interesa la actividad, no los segmentos de Whisper.
fn live_speech(vad: &dyn Detector, pending: &mut Vec<f32>, samples: &[f32]) -> bool {
    pending.extend_from_slice(samples);
    let whole = pending.len() / VAD_WINDOW * VAD_WINDOW;
    let mut speaking = vad.detected();
    for window in pending[..whole].as_chunks::<VAD_WINDOW>().0 {
        vad.accept(window);
        speaking |= vad.detected() || !vad.is_empty();
        if !vad.is_empty() { vad.clear(); }
    }
    pending.drain(..whole);
    speaking
}

pub fn run(inner: &Arc<Inner>, generation: u64, models: &Path, settings: &VoiceConfig) -> Result<(), String> {
    let (raw, device) = (settings.raw_capture, settings.device.clone());
    // Los modelos se cargan al oír voz y se liberan cuando ya no hacen falta: en silencio
    // el motor solo tiene el detector de voz (~2 MB) y el micrófono abiertos.
    let mut recognizer: Option<Box<dyn Recognizer>> = None;
    let mut used_at = Instant::now();
    let mut dictation: Option<DictationCapture> = None;
    let mut closing: Option<Arc<DictationRequest>> = None;
    // Con una llamada en tiempo real abierta, el micrófono va directo a ella.
    let mut live: Option<LiveLink> = None;
    let alive = || inner.generation.load(Ordering::SeqCst) == generation;

    // Leer y verificar las DLL de voz puede tardar en frío. Aquí ya estamos
    // en trex-voice, fuera del inicio de la ventana y de engine_control.
    let sound = inner.app.sound();
    if !sound.prepare(inner.runtime_dir().as_deref()) {
        return Err("Falta el componente de reconocimiento de voz: descárgalo con los modelos en Ajustes › Voz.".into());
    }
    if !alive() { return Ok(()); }
    let vad = sound.detector(models)?;
    let vad = &*vad;

    if !alive() { return Ok(()); }
    let (mic_rate, audio) = sound.listen(raw, Some(device).filter(|id| !id.is_empty()))?;
    if cfg!(debug_assertions) { eprintln!("[voz] micrófono abierto a {mic_rate} Hz (crudo: {raw})"); }
    let mut peak = 0f32;
    let mut level_at = Instant::now();
    // El último nivel enviado fue de silencio: los siguientes iguales no se repiten.
    let mut level_quiet = false;
    let resampler = if mic_rate as i32 != RATE {
        Some(LinearResampler::create(mic_rate as i32, RATE).ok_or("No se pudo adaptar el audio del micrófono.")?)
    } else {
        None
    };
    inner.set_phase("idle");

    let mut pending: Vec<f32> = Vec::new();
    // Hasta cuándo se aceptan frases sin "oye trex" delante: `inner.conversation`.
    let conversing = || lock(&inner.conversation).is_some_and(|until| Instant::now() < until);
    // Tras hablar trex se descarta un instante más de audio: la cola de su propia voz.
    let mut deaf_until = Instant::now();
    loop {
        if !alive() { return Ok(()); }
        let request = lock(&inner.dictation).clone();
        if !settings.enabled && request.is_none() { return Ok(()); }
        if dictation.as_ref().is_some_and(|capture| !capture.request.current(inner)) {
            dictation = None;
            pending.clear();
            vad.reset();
            if let Some(resampler) = &resampler { resampler.reset(); }
        }
        if closing.as_ref().is_some_and(|entry| !entry.current(inner)) { closing = None; }
        if let Some(request) = &request {
            if live.as_ref().is_some_and(|call| call.alive()) {
                request.end(inner, Some("Hay una llamada en curso.".into()));
                continue;
            }
            if let Some(stopped_at) = request.finish_at().filter(|_| closing.is_none()) {
                if !settings.enabled { inner.set_phase("off"); }
                if let Some(mut capture) = dictation.take() {
                    // Incluye los bloques ya capturados al parar, aunque aún esperen en el canal.
                    for packet in audio.try_iter().take_while(|packet| packet.captured_at <= stopped_at) {
                        if packet.captured_at < request.started_at || packet.captured_at < deaf_until { continue; }
                        let samples = match &resampler {
                            Some(resampler) => resampler.resample(&packet.samples, false),
                            None => packet.samples,
                        };
                        capture.feed_samples(vad, &mut pending, &samples)?;
                    }
                    if let Some(resampler) = &resampler { pending.extend(resampler.resample(&[], true)); }
                    for window in pending.chunks(VAD_WINDOW) {
                        if window.len() < VAD_WINDOW {
                            let mut padded = [0.; VAD_WINDOW];
                            padded[..window.len()].copy_from_slice(window);
                            capture.feed(vad, &padded)?;
                        } else { capture.feed(vad, window)?; }
                    }
                    vad.flush();
                    capture.drain(vad)?;
                    capture.decoder.send_required(Decode::End)?;
                } else { request.end(inner, None); }
                pending.clear();
                vad.reset();
                if let Some(resampler) = &resampler { resampler.reset(); }
                // El decodificador termina sus resultados aunque ya se haya cerrado el micrófono.
                if !settings.enabled { return Ok(()); }
                closing = Some(request.clone());
            } else if dictation.is_none() && closing.is_none() {
                pending.clear();
                vad.reset();
                if let Some(resampler) = &resampler { resampler.reset(); }
                *lock(&inner.conversation) = None;
                let decoder = DictationDecoder::start(inner, request, models, recognizer.take())?;
                dictation = Some(DictationCapture { request: request.clone(), decoder,
                    preview: PreviewAudio::new(RATE as usize), segment: 0 });
                inner.set_phase("dictating");
                request.emit(inner, "started", None, None);
            }
        }
        let quiet = !conversing();
        if recognizer.is_some() && quiet && !vad.detected() && used_at.elapsed() >= WHISPER_IDLE {
            recognizer = None;
            if cfg!(debug_assertions) { eprintln!("[voz] Whisper liberado tras {} s sin uso", WHISPER_IDLE.as_secs()); }
        }
        let chunk = match audio.recv_timeout(Duration::from_millis(250)) {
            Ok(chunk) => chunk,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Err("El micrófono dejó de responder.".into()),
        };
        if let Some(capture) = &dictation {
            if chunk.captured_at < capture.request.started_at
                || capture.request.finish_at().is_some_and(|time| chunk.captured_at > time) { continue; }
        }
        let chunk = chunk.samples;
        if inner.speaking.load(Ordering::SeqCst) {
            deaf_until = Instant::now() + Duration::from_millis(400);
            // Después de responder, la persona puede seguir hablando sin repetir "oye trex".
            *lock(&inner.conversation) = Some(Instant::now() + CONVERSATION_WINDOW);
        } else if inner.orb.chiming() {
            // Suena la activación de la esfera: que Whisper no la tome por una frase.
            deaf_until = deaf_until.max(Instant::now() + Duration::from_millis(150));
        }
        let deaf = Instant::now() < deaf_until;
        // Medidor de Ajustes: unas cuatro veces por segundo, también mientras trex habla.
        let chunk_peak = chunk.iter().fold(0f32, |max, sample| max.max(sample.abs()));
        peak = peak.max(chunk_peak);
        // La esfera, si está a la vista, reacciona a tu voz (no a la de trex).
        if !deaf { inner.orb.feed_mic(chunk_peak); }
        if level_at.elapsed() >= Duration::from_millis(250) {
            let voice = !deaf && vad.detected();
            // En silencio se avisa una vez y no cuatro por segundo: la ventana no tiene nada que pintar.
            let quiet = !voice && !deaf && peak < 0.012;
            if !(quiet && level_quiet) {
                inner.emit(EVENT_LEVEL, Level { peak: peak.min(1.0), voice, deaf });
            }
            level_quiet = quiet;
            peak = 0.0;
            level_at = Instant::now();
        }
        if closing.is_some() { continue; }
        if deaf {
            if let Some(capture) = &mut dictation {
                vad.flush();
                capture.drain(vad)?;
                capture.preview.reset();
            }
            pending.clear();
            vad.reset();
            continue;
        }
        let samples = match &resampler {
            Some(resampler) => resampler.resample(&chunk, false),
            None => chunk,
        };
        if let Some(call) = &live {
            if call.alive() {
                // La transcripción remota puede tardar hasta que termine la frase.
                // Usa el detector local que ya está cargado, sin iniciar Whisper.
                let speaking = live_speech(vad, &mut pending, &samples);
                call.send(samples.iter().map(|sample| (sample.clamp(-1.0, 1.0) * 32767.0) as i16).collect(), speaking);
                continue;
            }
            // La llamada terminó: vuelve la escucha local, sin restos de audio anteriores.
            live = None;
            pending.clear();
            vad.reset();
            *lock(&inner.conversation) = None;
            inner.set_phase("idle");
        }
        if let Some(capture) = &mut dictation {
            if !capture.request.current(inner) { pending.clear(); continue; }
            capture.feed_samples(vad, &mut pending, &samples)?;
            if vad.detected() && capture.request.finish_at().is_none() {
                capture.decoder.preview(capture.segment, &mut capture.preview);
            }
            continue;
        }
        pending.extend_from_slice(&samples);
        while pending.len() >= VAD_WINDOW {
            vad.accept(&pending[..VAD_WINDOW]);
            pending.drain(..VAD_WINDOW);
        }
        // Alguien habla: el modelo se carga ya, mientras la frase sigue, para que la
        // transcripción no tenga que esperarlo cuando termine.
        if vad.detected() || !vad.is_empty() {
            if recognizer.is_none() { recognizer = Some(load_base(&*sound, models)?); }
            used_at = Instant::now();
            // Puede que le llamen: la esfera se prepara oculta para aparecer sin esperar.
            if lock(&inner.config).orb { inner.orb.prewarm(); }
        }
        if vad.is_empty() {
            inner.set_phase(if vad.detected() { "hearing" } else { "idle" });
            continue;
        }

        while let Some(speech) = vad.next() {
            if !alive() { return Ok(()); }

            inner.set_phase("transcribing");
            let Some(model) = recognizer.as_ref() else { continue };
            let in_conversation = conversing();
            // Fuera de una conversación solo importa si la frase empieza llamando a trex: se
            // transcribe su arranque y, solo si le llama, la frase entera. Lo que no va con
            // trex (una tele, otra conversación) cuesta una fracción y nunca se transcribe completo.
            let probe = !in_conversation && speech.len() > WAKE_PROBE + RATE as usize;
            let started = Instant::now();
            let mut text = model.transcribe(if probe { &speech[..WAKE_PROBE] } else { &speech });
            if cfg!(debug_assertions) {
                eprintln!("[voz] oído ({:.1} s{} en {} ms): «{text}»", speech.len() as f32 / RATE as f32,
                    if probe { ", solo el arranque" } else { "" }, started.elapsed().as_millis());
            }
            if probe {
                if wake::wake_command(&text).is_none() { continue; }
                // Le llamó: la esfera aparece ya, mientras se transcribe la frase entera.
                summon(inner);
                let started = Instant::now();
                text = model.transcribe(&speech);
                if cfg!(debug_assertions) { eprintln!("[voz] llamó a trex; frase entera en {} ms: «{text}»", started.elapsed().as_millis()); }
            }
            if text.is_empty() { continue; }

            let (command, wake) = match wake::wake_command(&text) {
                Some(command) => (command, true),
                None if in_conversation => (text.clone(), false),
                // El arranque sí le llamaba, aunque la frase entera se haya transcrito distinto.
                None if probe => (text.clone(), true),
                // Nadie llamó a trex: la frase no sale de este hilo.
                None => continue,
            };
            // La conversación sigue (o empieza): la esfera está a la vista. Si ya se había ido
            // mientras se transcribía la frase, vuelve.
            summon(inner);
            if wake && settings.mode == "live" && lock(&inner.dictation).is_none() {
                // Sin clave se sigue por el camino local: trex contesta igual, solo que más despacio.
                if let Some(call) = start_live(inner, settings, &command) {
                    if cfg!(debug_assertions) { eprintln!("[voz] llamada en tiempo real abierta"); }
                    live = Some(call);
                    pending.clear();
                    vad.reset();
                    inner.set_phase("live");
                    break;
                }
            }
            let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            inner.emit(EVENT_UTTERANCE, Utterance { text, command, wake, at });
        }
        if live.is_none() { inner.set_phase("idle"); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{load_runtime_from, RUNTIME_DIR};
    use crate::Device;

    #[test]
    #[ignore = "requiere Silero local y un WAV de voz de 16 kHz"]
    fn live_speech_survives_long_phrases_without_cloud_transcripts() {
        let models = std::path::PathBuf::from(std::env::var_os("TREX_TEST_VOICE_MODELS").unwrap());
        let fixture = std::env::var("TREX_TEST_DICTATION_WAV").unwrap();
        assert!(load_runtime_from(&models.parent().unwrap().join(RUNTIME_DIR)));
        let wave = sherpa_onnx::Wave::read(&fixture).expect("WAV reproducible");
        assert_eq!(wave.sample_rate(), RATE);
        let vad = Device.detector(&models).unwrap();
        let mut pending = Vec::new();
        let mut duration = 0;
        let mut last_voice = 0;
        assert!(wave.samples().len() >= RATE as usize);
        while duration < 75 * RATE as usize {
            for samples in wave.samples().chunks(800) {
                duration += samples.len();
                if live_speech(&*vad, &mut pending, samples) { last_voice = duration; }
                assert!(duration - last_voice < 5 * RATE as usize);
                assert!(pending.len() < VAD_WINDOW && vad.is_empty());
            }
        }
        for i in 0..800 {
            let speaking = live_speech(&*vad, &mut pending, &[0.0; 800]);
            if i > 40 { assert!(!speaking, "el silencio no debe mantener la sesión activa"); }
        }
    }

    #[test]
    #[ignore = "requiere modelos Whisper locales y un WAV español de 16 kHz"]
    fn spanish_dictation_partial_and_stop() {
        let models = std::path::PathBuf::from(std::env::var_os("TREX_TEST_VOICE_MODELS").unwrap());
        let fixture = std::env::var("TREX_TEST_DICTATION_WAV").unwrap();
        assert!(load_runtime_from(&models.parent().unwrap().join(RUNTIME_DIR)));
        let wave = sherpa_onnx::Wave::read(&fixture).expect("WAV reproducible");
        assert_eq!(wave.sample_rate(), RATE);
        let loaded_at = Instant::now();
        let model = load_base(&Device, &models).unwrap();
        let load_ms = loaded_at.elapsed().as_millis();
        let vad = Device.detector(&models).unwrap();
        let mut preview = PreviewAudio::new(RATE as usize);
        let mut timings = Vec::new();

        for (index, window) in wave.samples().as_chunks::<VAD_WINDOW>().0.iter().enumerate() {
            vad.accept(window);
            if !vad.is_empty() { vad.clear(); preview.reset(); }
            preview.push(window, vad.detected());
            if let Some(samples) = preview.take_preview().filter(|_| vad.detected()) {
                let started = Instant::now();
                let text = clean(&model.transcribe(&samples));
                if text.is_some() {
                    timings.push(((index + 1) * VAD_WINDOW * 1000 / RATE as usize, started.elapsed().as_millis()));
                }
                if timings.len() == 3 { break; }
            }
        }
        assert!(!timings.is_empty(), "debe aparecer un parcial antes de terminar de hablar");
        assert!(vad.detected(), "se detiene en plena frase");
        vad.flush();
        let tail = vad.next().expect("el cierre entrega el audio pendiente");
        let started = Instant::now();
        let final_text = clean(&model.transcribe(&tail));
        assert!(final_text.is_some());
        println!("Whisper Base: inicio {load_ms} ms, parciales (audio, CPU) {timings:?} ms, cierre {} ms", started.elapsed().as_millis());
    }
}
