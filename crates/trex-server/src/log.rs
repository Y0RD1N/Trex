//! El registro del servidor: qué arranca, qué falla y quién se conecta. Nunca lo que se dice en un chat.
//!
//! Va a `server.log` en la carpeta de datos, a la salida del programa (systemd la guarda en su diario) y
//! a la pantalla de Registro.
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use trex_protocol::{LogLevel, LogLine};

const FILE: &str = "server.log";
/// Líneas que se tienen a mano para enseñarlas.
const KEEP: usize = 500;
/// Al llegar aquí se empieza un archivo nuevo y se conserva el anterior.
const MAX_BYTES: u64 = 1024 * 1024;

pub struct Log {
    inner: Mutex<Inner>,
    added: Box<dyn Fn() + Send + Sync>,
}

struct Inner {
    path: PathBuf,
    /// `None` si no se puede escribir en el disco: el servidor sigue sin él.
    file: Option<File>,
    size: u64,
    lines: VecDeque<LogLine>,
}

pub fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64) }

impl Log {
    /// `added` se llama tras cada línea nueva.
    pub fn open(folder: &Path, added: impl Fn() + Send + Sync + 'static) -> Self {
        let path = folder.join(FILE);
        let previous = fs::read(&path).unwrap_or_default();
        let previous = String::from_utf8_lossy(&previous);
        let lines = previous.lines().rev().take(KEEP).filter_map(read).collect::<Vec<_>>().into_iter().rev().collect();
        let file = append_to(&path);
        Self { inner: Mutex::new(Inner { size: previous.len() as u64, path, file, lines }), added: Box::new(added) }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

    pub fn info(&self, text: impl Into<String>) { self.add(LogLevel::Info, text.into()); }
    pub fn warn(&self, text: impl Into<String>) { self.add(LogLevel::Warn, text.into()); }
    pub fn error(&self, text: impl Into<String>) { self.add(LogLevel::Error, text.into()); }

    fn add(&self, level: LogLevel, text: String) {
        // Un salto de línea dentro de un error no puede parecer otra entrada.
        let line = LogLine { at: now_ms(), level, text: text.split_whitespace().collect::<Vec<_>>().join(" ") };
        // Sin terminal ni systemd al otro lado escribir puede fallar, y no importa.
        let _ = writeln!(std::io::stdout(), "{}", if level == LogLevel::Info { line.text.clone() } else { format!("{}: {}", name(level), line.text) });
        {
            let mut inner = self.lock();
            let written = format!("{} {} {}\n", date(line.at), name(level), line.text);
            if inner.size + written.len() as u64 > MAX_BYTES { inner.rotate(); }
            if let Some(file) = &mut inner.file { if file.write_all(written.as_bytes()).is_ok() { inner.size += written.len() as u64; } }
            if inner.lines.len() == KEEP { inner.lines.pop_front(); }
            inner.lines.push_back(line);
        }
        (self.added)();
    }

    /// Las últimas `count`, de la más antigua a la más reciente.
    pub fn last(&self, count: usize) -> Vec<LogLine> {
        let inner = self.lock();
        inner.lines.iter().skip(inner.lines.len().saturating_sub(count)).cloned().collect()
    }
}

impl Inner {
    fn rotate(&mut self) {
        self.file = None;
        let _ = fs::rename(&self.path, self.path.with_extension("log.1"));
        self.file = append_to(&self.path);
        self.size = 0;
    }
}

fn append_to(path: &Path) -> Option<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).ok()
}

fn name(level: LogLevel) -> &'static str {
    match level { LogLevel::Info => "INFO", LogLevel::Warn => "AVISO", LogLevel::Error => "ERROR" }
}

/// Una línea escrita por una ejecución anterior.
fn read(line: &str) -> Option<LogLine> {
    let mut parts = line.splitn(3, ' ');
    let at = trex_engine::text::parse_date(parts.next()?)?;
    let level = match parts.next()? { "INFO" => LogLevel::Info, "AVISO" => LogLevel::Warn, "ERROR" => LogLevel::Error, _ => return None };
    Some(LogLine { at, level, text: parts.next()?.into() })
}

/// `2026-12-30T17:05:03Z`. En UTC: el archivo se lee igual aunque el equipo cambie de zona horaria.
fn date(ms: u64) -> String {
    let (days, seconds) = ((ms / 86_400_000) as i64, ms / 1000 % 86_400);
    // El día 0 pasa a ser el 1 de marzo del año 0: así el día que sobra en los bisiestos queda al final.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn dates_go_out_and_come_back() {
        for at in [0, 951_782_400_000, 1_709_251_199_000, 1_798_649_220_000, 4_102_444_800_000] { assert_eq!(trex_engine::text::parse_date(&date(at)), Some(at)); }
        assert_eq!(date(1_798_649_220_123), "2026-12-30T16:47:00Z");
        assert_eq!(date(1_709_164_800_000), "2024-02-29T00:00:00Z");
    }

    #[test]
    fn what_was_logged_is_still_there_after_a_restart() {
        let folder = tempfile::tempdir().unwrap();
        let added = Arc::new(AtomicUsize::new(0));
        let count = added.clone();
        let log = Log::open(folder.path(), move || { count.fetch_add(1, Ordering::Relaxed); });
        log.info("Servidor en marcha");
        log.error("No se pudo escuchar:\n  puerto ocupado");
        assert_eq!(added.load(Ordering::Relaxed), 2);
        drop(log);
        let log = Log::open(folder.path(), || {});
        log.warn("Otra vez");
        let lines: Vec<(LogLevel, String)> = log.last(10).into_iter().map(|line| (line.level, line.text)).collect();
        assert_eq!(lines, [(LogLevel::Info, "Servidor en marcha".into()), (LogLevel::Error, "No se pudo escuchar: puerto ocupado".into()), (LogLevel::Warn, "Otra vez".into())]);
        assert_eq!(log.last(1).len(), 1);
    }

    #[test]
    fn the_file_does_not_grow_forever() {
        let folder = tempfile::tempdir().unwrap();
        let log = Log::open(folder.path(), || {});
        log.lock().size = MAX_BYTES;
        log.info("Empieza otro archivo");
        assert!(folder.path().join("server.log.1").exists());
        assert!(fs::read_to_string(folder.path().join(FILE)).unwrap().ends_with("INFO Empieza otro archivo\n"));
    }
}
