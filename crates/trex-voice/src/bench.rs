//! Un equipo de sonido de mentira: «oye» lo que se escribe y apunta lo que «suena». No abre el micrófono ni los altavoces.
//!
//! Cada letra viaja como un tono cuyo volumen es la propia letra, así que lo que se reconoce es justo lo que se escribió y
//! el resto de la voz (cortar frases, adelantar lo que se dicta, callar mientras Trex habla) trabaja como siempre.
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{lock, AudioChunk, Detector, Meter, Microphone, Recognizer, Sound, Speaker};

pub use crate::models::pretend;

const RATE: u32 = 16_000;
/// Lo que dura una letra: 50 ms.
const LETTER: usize = 800;
/// Un silencio de medio segundo termina la frase, como en el detector de verdad.
const PAUSE: usize = RATE as usize / 2;
/// Lo que suena un trozo del micrófono: 20 ms.
const CHUNK: usize = 320;

fn encode(letter: char) -> f32 { 0.25 + letter as u32 as f32 / (1 << 23) as f32 }
fn decode(level: f32) -> Option<char> { char::from_u32(((level - 0.25) * (1 << 23) as f32).round() as u32) }

#[derive(Default)]
struct State {
    /// Lo que le queda por oír.
    heard: VecDeque<f32>,
    /// Hasta cuándo suena lo que se mandó a los altavoces.
    until: Option<Instant>,
    /// Lo que ha sonado, en orden.
    log: Vec<String>,
    /// Dónde se escribe lo que tiene que oír y cuánto se ha leído ya.
    script: Option<(PathBuf, usize)>,
}

#[derive(Clone, Default)]
pub struct Bench(Arc<Mutex<State>>);

impl Bench {
    /// Oye las líneas que se vayan añadiendo a `script` y apunta lo que suena en otro archivo a su lado.
    pub fn reading(script: PathBuf) -> Self {
        let read = std::fs::metadata(&script).map_or(0, |file| file.len() as usize);
        Self(Arc::new(Mutex::new(State { script: Some((script, read)), ..State::default() })))
    }

    /// Alguien dice una frase delante del micrófono.
    pub fn hear(&self, phrase: &str) { lock(&self.0).hear(phrase); }

    /// Lo que ha sonado hasta ahora.
    pub fn log(&self) -> Vec<String> { lock(&self.0).log.clone() }
}

impl State {
    fn hear(&mut self, phrase: &str) {
        self.heard.extend(std::iter::repeat_n(0., PAUSE));
        for letter in phrase.chars() { self.heard.extend(std::iter::repeat_n(encode(letter), LETTER)); }
        self.heard.extend(std::iter::repeat_n(0., PAUSE * 2));
    }

    fn read(&mut self) {
        let Some((script, read)) = &mut self.script else { return };
        let Ok(text) = std::fs::read(&*script) else { return };
        let Some(end) = text.iter().rposition(|byte| *byte == b'\n').map(|at| at + 1).filter(|end| *end > *read) else { return };
        let fresh = String::from_utf8_lossy(&text[*read..end]).into_owned();
        *read = end;
        for line in fresh.lines().map(str::trim).filter(|line| !line.is_empty()) { self.hear(line); }
    }

    fn note(&mut self, line: String) {
        if let Some((script, _)) = &self.script {
            use std::io::Write;
            let played = script.with_file_name("sonado.txt");
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(played) { let _ = writeln!(file, "{line}"); }
        }
        self.log.push(line);
    }

    fn sounding(&self) -> bool { self.until.is_some_and(|until| Instant::now() < until) }
}

impl Sound for Bench {
    fn available(&self) -> bool { true }

    fn microphones(&self) -> Result<Vec<Microphone>, String> {
        Ok([("banco-1", "Micrófono de pruebas", true), ("banco-2", "Auriculares de pruebas", false)].map(|(id, name, is_default)| Microphone { id: id.into(), name: name.into(), is_default }).into())
    }

    fn listen(&self, _: bool, _: Option<String>) -> Result<(u32, Receiver<AudioChunk>), String> {
        let (sender, receiver) = channel();
        let state = self.0.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(20));
            let samples: Vec<f32> = { let mut state = lock(&state); state.read(); (0..CHUNK).map(|_| state.heard.pop_front().unwrap_or(0.)).collect() };
            if sender.send(AudioChunk { captured_at: Instant::now(), samples }).is_err() { return; }
        });
        Ok((RATE, receiver))
    }

    fn speaker(&self, rate: u32) -> Result<Box<dyn Speaker>, String> { Ok(Box::new(Silent { rate, state: self.0.clone() })) }
    fn prepare(&self, _: Option<&Path>) -> bool { true }
    fn detector(&self, _: &Path) -> Result<Box<dyn Detector>, String> { Ok(Box::new(Ear::default())) }
    fn recognizer(&self, _: &Path, _: &str) -> Option<Box<dyn Recognizer>> { Some(Box::new(Reader)) }

    fn say(&self, text: &str, _: Option<&Path>, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<(), String> {
        let until = Instant::now() + Duration::from_millis(40 * text.chars().count() as u64);
        { let mut state = lock(&self.0); state.note(format!("dice: {text}")); state.until = Some(until); }
        while Instant::now() < until && !cancelled() { std::thread::sleep(Duration::from_millis(10)); }
        lock(&self.0).until = None;
        Ok(())
    }

    fn meter(&self) -> Box<dyn Meter> { Box::new(Needle(self.0.clone(), Instant::now())) }
}

/// Unos altavoces que tardan lo mismo que los de verdad, pero no suenan.
struct Silent { rate: u32, state: Arc<Mutex<State>> }

impl Speaker for Silent {
    fn push(&self, samples: &[i16]) {
        let mut state = lock(&self.state);
        let from = state.until.filter(|until| *until > Instant::now()).unwrap_or_else(Instant::now);
        state.until = Some(from + Duration::from_secs_f32(samples.len() as f32 / self.rate as f32));
        state.note(format!("suena: {} muestras a {} Hz", samples.len(), self.rate));
    }
    fn clear(&self) { let mut state = lock(&self.state); if state.sounding() { state.note("calla".into()); } state.until = None; }
    fn pending(&self) -> bool { lock(&self.state).sounding() }
}

struct Needle(Arc<Mutex<State>>, Instant);
impl Meter for Needle {
    fn peak(&mut self) -> f32 { if lock(&self.0).sounding() { 0.25 + 0.2 * (self.1.elapsed().as_secs_f32() * 11.).sin() } else { 0. } }
}

/// Una frase es lo que hay entre dos silencios.
#[derive(Default)]
struct Ear(std::cell::RefCell<Hearing>);
#[derive(Default)]
struct Hearing { speech: Vec<f32>, quiet: usize, done: VecDeque<Vec<f32>> }

impl Hearing { fn finish(&mut self) { self.quiet = 0; let speech = std::mem::take(&mut self.speech); if !speech.is_empty() { self.done.push_back(speech); } } }

impl Detector for Ear {
    fn accept(&self, samples: &[f32]) {
        let mut hearing = self.0.borrow_mut();
        for sample in samples {
            if *sample > 0.1 { hearing.speech.push(*sample); hearing.quiet = 0; continue; }
            if hearing.speech.is_empty() { continue; }
            hearing.quiet += 1;
            if hearing.quiet >= PAUSE { hearing.finish(); }
        }
    }
    fn detected(&self) -> bool { !self.0.borrow().speech.is_empty() }
    fn next(&self) -> Option<Vec<f32>> { self.0.borrow_mut().done.pop_front() }
    fn is_empty(&self) -> bool { self.0.borrow().done.is_empty() }
    fn clear(&self) { self.0.borrow_mut().done.clear(); }
    fn flush(&self) { self.0.borrow_mut().finish(); }
    fn reset(&self) { *self.0.borrow_mut() = Hearing::default(); }
}

struct Reader;
impl Recognizer for Reader {
    fn transcribe(&self, speech: &[f32]) -> String {
        let spoken: Vec<f32> = speech.iter().copied().filter(|sample| *sample > 0.1).collect();
        spoken.chunks(LETTER).filter_map(|letter| decode(letter[letter.len() / 2])).collect::<String>().trim().into()
    }
}
