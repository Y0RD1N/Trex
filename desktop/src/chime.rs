//! El aviso con sonido: dos tonos cortos y suaves, los mismos de siempre (`src/hooks/useNotificationSound.ts`).
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const RATE: f32 = 44_100.;
/// Cuándo empieza cada tono, en segundos, y su altura.
const TONES: [(f32, f32); 2] = [(0., 660.), (0.14, 880.)];
const LOUD: f32 = 0.085;
/// Lo que termina a la vez suena una vez.
const APART: Duration = Duration::from_secs(1);

/// Cuánto suena un tono a los `at` segundos de empezar: sube rápido y se apaga poco a poco.
fn swell(at: f32) -> f32 {
    match at {
        _ if at < 0.015 => LOUD * at / 0.015,
        _ if at < 0.23 => LOUD * (0.001 / LOUD).powf((at - 0.015) / 0.215),
        _ => 0.001 * (1. - (at - 0.23) / 0.02).max(0.),
    }
}

/// El sonido entero como un archivo WAV.
fn wave() -> Vec<u8> {
    let count = (RATE * 0.42) as usize;
    let sound = (0..count).flat_map(|sample| {
        let at = sample as f32 / RATE;
        let level: f32 = TONES.iter().map(|(start, pitch)| (at - start, pitch)).filter(|(at, _)| (0. ..0.26).contains(at)).map(|(at, pitch)| (at * pitch * std::f32::consts::TAU).sin() * swell(at)).sum();
        ((level * f32::from(i16::MAX)) as i16).to_le_bytes()
    });
    let size = (count * 2) as u32;
    let mut file = Vec::with_capacity(44 + count * 2);
    file.extend(b"RIFF"); file.extend((36 + size).to_le_bytes()); file.extend(b"WAVEfmt "); file.extend(16u32.to_le_bytes());
    // Sin comprimir, un canal, 16 bits.
    file.extend(1u16.to_le_bytes()); file.extend(1u16.to_le_bytes()); file.extend((RATE as u32).to_le_bytes()); file.extend((RATE as u32 * 2).to_le_bytes()); file.extend(2u16.to_le_bytes()); file.extend(16u16.to_le_bytes());
    file.extend(b"data"); file.extend(size.to_le_bytes()); file.extend(sound);
    file
}

/// Suena sin esperar a que acabe.
pub fn ring() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if last.is_some_and(|last| last.elapsed() < APART) { return; }
    *last = Some(Instant::now());
    static WAVE: OnceLock<Vec<u8>> = OnceLock::new();
    play(WAVE.get_or_init(wave));
}

#[cfg(windows)]
fn play(wave: &'static [u8]) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    // SAFETY: con `SND_MEMORY` el puntero es a un WAV en memoria, que dura lo que el programa.
    let _ = unsafe { PlaySoundW(windows::core::PCWSTR(wave.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
}

/// Con el reproductor que trae el sistema: así no hace falta una salida de audio propia para medio segundo.
#[cfg(not(windows))]
fn play(wave: &'static [u8]) {
    std::thread::spawn(move || {
        let file = std::env::temp_dir().join(format!("trex-aviso-{}.wav", std::process::id()));
        if std::fs::write(&file, wave).is_err() { return; }
        for player in if cfg!(target_os = "macos") { &["afplay"][..] } else { &["pw-play", "paplay", "aplay"][..] } {
            if std::process::Command::new(player).arg(&file).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|done| done.success()) { break; }
        }
        let _ = std::fs::remove_file(file);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_soft_tones_that_start_and_end_in_silence() {
        let file = wave();
        assert_eq!((&file[..4], u32::from_le_bytes(file[4..8].try_into().unwrap()) as usize), (&b"RIFF"[..], file.len() - 8));
        let sound: Vec<i16> = file[44..].as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
        let loudest = |from: f32, to: f32| sound[(from * RATE) as usize..(to * RATE) as usize].iter().map(|sample| sample.unsigned_abs()).max().unwrap();
        assert!(sound[0] == 0 && loudest(0.405, 0.42) < 40, "sin chasquidos");
        assert!((1_500..3_000).contains(&loudest(0., 0.1)) && loudest(0.15, 0.2) > loudest(0.11, 0.13), "suena el segundo encima del primero");
    }
}
