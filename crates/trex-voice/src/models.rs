//! Los modelos de voz: qué archivos son, cuáles faltan y cómo se descargan.
//!
//! No vienen con trex: se descargan tras un clic explícito, con dirección y SHA-256 fijados. Con ellos viajan las
//! bibliotecas que los usan, así que el instalador tampoco las lleva: quien no usa la voz no carga con nada.
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
#[cfg(windows)]
use std::sync::Mutex;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::voice::Inner;

/// Carpeta de los modelos dentro de la de la voz. El sufijo cambia si cambia la lista de archivos.
const MODELS_DIR: &str = "whisper-base-1";

/// Dónde está cada cosa.
impl Inner {
    fn folder(&self, name: &str) -> Option<PathBuf> { Some(self.app.local_data_dir().ok()?.join("voice").join(name)) }
    pub fn models_dir(&self) -> Option<PathBuf> { self.folder(MODELS_DIR) }
    pub fn speech_dir(&self) -> Option<PathBuf> { self.folder(SPEECH_DIR) }
    pub fn runtime_dir(&self) -> Option<PathBuf> { self.folder(RUNTIME_DIR) }
    pub fn dictation_dir(&self) -> Option<PathBuf> { self.folder(DICTATION_DIR) }
}

struct ModelFile {
    name: &'static str,
    url: &'static str,
    sha256: &'static str,
    size: u64,
}

/// Whisper base cuantizado (repositorio de sherpa-onnx, fijado a un commit) y
/// el detector de voz Silero (descargas de sherpa-onnx en GitHub).
const MODEL_FILES: &[ModelFile] = &[
    ModelFile {
        name: "silero_vad.onnx",
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
        sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
        size: 643_854,
    },
    ModelFile {
        name: "base-encoder.int8.onnx",
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-base/resolve/bb53ee204431c90d314c1cc08d28d23e5b7927cc/base-encoder.int8.onnx",
        sha256: "0b8fb1304b6109976038efff5ace81720e00386f3ff6b54ee8c75291ca0a1e11",
        size: 29_120_534,
    },
    ModelFile {
        name: "base-decoder.int8.onnx",
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-base/resolve/bb53ee204431c90d314c1cc08d28d23e5b7927cc/base-decoder.int8.onnx",
        sha256: "9759d217388a01b3a4c7c15533201067b48ae819c4daafc8624e64b9409dc02d",
        size: 130_672_026,
    },
    ModelFile {
        name: "base-tokens.txt",
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-base/resolve/bb53ee204431c90d314c1cc08d28d23e5b7927cc/base-tokens.txt",
        sha256: "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126",
        size: 816_730,
    },
];

pub fn total_bytes() -> u64 {
    MODEL_FILES.iter().map(|file| file.size).sum()
}

/// Modelo del dictado: Whisper small cuantizado. Opcional y con su propia descarga;
/// sin él se dicta con el modelo base, que se equivoca más con nombres y tecnicismos.
const DICTATION_DIR: &str = "whisper-small-1";
const DICTATION_FILES: &[ModelFile] = &[
    ModelFile {
        name: "small-encoder.int8.onnx",
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309/small-encoder.int8.onnx",
        sha256: "4cbe7b22fa9026b843b60a68640c747de05bafb1a11b57edc0e66c232d9f33a9",
        size: 112_442_483,
    },
    ModelFile {
        name: "small-decoder.int8.onnx",
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309/small-decoder.int8.onnx",
        sha256: "acad50b5c782696e91b55914cc5ab4f756f1532f76e22aa6fc615f39fb69a8ee",
        size: 262_226_114,
    },
    ModelFile {
        name: "small-tokens.txt",
        url: "https://huggingface.co/csukuangfj/sherpa-onnx-whisper-small/resolve/8f3c18b358db4d1f2fc1eae49d75cd20989e4309/small-tokens.txt",
        sha256: "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126",
        size: 816_730,
    },
];

pub fn dictation_bytes() -> u64 {
    DICTATION_FILES.iter().map(|file| file.size).sum()
}

pub fn dictation_installed(dir: &Path) -> bool {
    DICTATION_FILES.iter().all(|file| {
        std::fs::metadata(dir.join(file.name)).is_ok_and(|meta| meta.is_file() && meta.len() == file.size)
    })
}

/// La voz de trex: Supertonic 3 (MIT), del paquete que publica sherpa-onnx. Es
/// opcional: sin ella trex habla con la voz que trae Windows.
const SPEECH_DIR: &str = "supertonic-3-1";
const SPEECH_ARCHIVE_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2";
const SPEECH_ARCHIVE_SHA256: &str = "82fa96f91c4ef8abaae3a14a3f4153facf88bed821d1f7331cec2700f432c427";
const SPEECH_ARCHIVE_SIZE: u64 = 128_774_318;
/// Carpeta de primer nivel dentro del paquete.
#[cfg(windows)]
const SPEECH_ARCHIVE_DIR: &str = "sherpa-onnx-supertonic-3-tts-int8-2026-05-11";

struct SpeechFile {
    name: &'static str,
    sha256: &'static str,
    size: u64,
}

const SPEECH_FILES: &[SpeechFile] = &[
    SpeechFile { name: "duration_predictor.int8.onnx", sha256: "c3eb91414d5ff8a7a239b7fe9e34e7e2bf8a8140d8375ffb14718b1c639325db", size: 3_700_147 },
    SpeechFile { name: "text_encoder.int8.onnx", sha256: "c7befd5ea8c3119769e8a6c1486c4edc6a3bc8365c67621c881bbb774b9902ff", size: 36_416_150 },
    SpeechFile { name: "vector_estimator.int8.onnx", sha256: "20cd86fa5c6effedfda0e7cffe5b0569ca401c440a0c3a1d72bf39286c0db3fd", size: 78_400_833 },
    SpeechFile { name: "vocoder.int8.onnx", sha256: "e923d60f53f95eb1ce235f1dc33ec56d9c057823c96fa6f8acf98f32b0da6152", size: 25_991_073 },
    SpeechFile { name: "tts.json", sha256: "42078d3aef1cd43ab43021f3c54f47d2d75ceb4e75f627f118890128b06a0d09", size: 8_253 },
    SpeechFile { name: "unicode_indexer.bin", sha256: "8402ca48e5189a8950138580b0fff64db6f072f24ac07cd54ba8b2fbb9883b30", size: 262_144 },
    SpeechFile { name: "voice.bin", sha256: "67d5209b0ee8ce6c74105ffbe12fe6a7628aea3b4ba2fcb308a4a67938a93ce8", size: 517_168 },
];

/// Bibliotecas de reconocimiento (sherpa-onnx y onnxruntime), del mismo paquete
/// oficial con el que se compila trex. No van en el instalador: quien no usa la
/// voz no las descarga.
pub const RUNTIME_DIR: &str = "runtime-2.0.1";
const RUNTIME_ARCHIVE_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.1/sherpa-onnx-v2.0.1-win-x64-shared-MT-Release-lib.tar.bz2";
const RUNTIME_ARCHIVE_SHA256: &str = "afa4de3ca4ab0afd53bb4aab40d28ee15608364b549ffc0fe0caf6489bfc39a5";
const RUNTIME_ARCHIVE_SIZE: u64 = 7_899_712;
#[cfg(windows)]
const RUNTIME_ARCHIVE_DIR: &str = "sherpa-onnx-v2.0.1-win-x64-shared-MT-Release-lib/lib";
const RUNTIME_FILES: &[SpeechFile] = &[
    SpeechFile { name: "onnxruntime.dll", sha256: "7f66f939a881baf4f46a2216496798edf4a1429878b646d12674aa62f27d8a25", size: 17_799_168 },
    SpeechFile { name: "onnxruntime_providers_shared.dll", sha256: "551d0e1fe4c227d8542314ba718d52f4379e0c7bfe729a37c59833a884e27b4d", size: 104_960 },
    SpeechFile { name: "sherpa-onnx-c-api.dll", sha256: "0965a6e4c0254da2beff489cf7a8aaffaf7dc94f90b43b3e66448b8cab4177ea", size: 4_294_656 },
];

pub fn speech_installed(dir: &Path) -> bool {
    SPEECH_FILES.iter().all(|file| {
        std::fs::metadata(dir.join(file.name)).is_ok_and(|meta| meta.is_file() && meta.len() == file.size)
    })
}

pub fn models_installed(dir: &Path) -> bool {
    MODEL_FILES.iter().all(|file| {
        std::fs::metadata(dir.join(file.name)).is_ok_and(|meta| meta.is_file() && meta.len() == file.size)
    })
}

/// Las bibliotecas de reconocimiento se cargan bajo demanda (ver `build.rs` de cada app), así
/// que trex arranca sin ellas. En desarrollo están junto al ejecutable; en una
/// instalación se descargan con los modelos.
#[cfg(windows)]
fn runtime_beside_exe() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let Some(dir) = exe.parent() else { return false };
    ["sherpa-onnx-c-api.dll", "onnxruntime.dll"].iter().all(|name| dir.join(name).is_file())
}

fn runtime_installed(dir: &Path) -> bool {
    RUNTIME_FILES.iter().all(|file| {
        std::fs::metadata(dir.join(file.name)).is_ok_and(|meta| meta.is_file() && meta.len() == file.size)
    })
}

/// Hay bibliotecas de reconocimiento que usar (junto al ejecutable o descargadas).
pub fn runtime_ready(inner: &Inner) -> bool {
    #[cfg(windows)]
    if runtime_beside_exe() { return true; }
    inner.runtime_dir().is_some_and(|dir| runtime_installed(&dir))
}

/// Deja las bibliotecas listas para el primer uso. Las descargadas se cargan por su
/// ruta completa y tras comprobar su SHA-256: así no se usa por error otra
/// `onnxruntime.dll` del sistema ni un archivo cambiado después de instalarlo.
#[cfg(windows)]
pub fn load_runtime(folder: Option<&Path>) -> bool {
    runtime_beside_exe() || folder.is_some_and(load_runtime_from)
}

#[cfg(windows)]
pub fn load_runtime_from(dir: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH};
    // La escucha y una primera lectura en voz alta pueden arrancar a la vez.
    // Solo los hilos de voz esperan a que termine la comprobación.
    static LOADED: Mutex<bool> = Mutex::new(false);
    let mut loaded = crate::lock(&LOADED);
    if *loaded { return true; }
    if !runtime_installed(dir) { return false; }
    if !RUNTIME_FILES.iter().all(|file| digest_file(&dir.join(file.name)).is_ok_and(|digest| digest == file.sha256)) { return false; }
    // Primero onnxruntime: la otra biblioteca la importa por nombre y encuentra la ya cargada.
    for name in ["onnxruntime.dll", "sherpa-onnx-c-api.dll"] {
        let path: Vec<u16> = dir.join(name).as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        if unsafe { LoadLibraryExW(PCWSTR(path.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH) }.is_err() { return false; }
    }
    *loaded = true;
    true
}

fn digest_file(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        digest.update(&buffer[..n]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

fn http_client() -> Result<reqwest::blocking::Client, String> {
    // Las fuentes redirigen a su CDN: se siguen pocas redirecciones y solo por HTTPS.
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(30 * 60))
        .https_only(true)
        .redirect(reqwest::redirect::Policy::limited(5))
        .build()
        .map_err(|_| "No se pudo preparar la descarga de los modelos de voz.".to_string())
}

/// Descarga `url` a `path` y solo lo da por bueno con el tamaño y el SHA-256 esperados.
fn fetch(inner: &Inner, client: &reqwest::blocking::Client, url: &str, name: &str, size: u64, sha256: &str, path: &Path) -> Result<(), String> {
    let mut response = client.get(url).send().and_then(|r| r.error_for_status())
        .map_err(|_| format!("No se pudo descargar {name}."))?;
    if response.content_length().is_some_and(|length| length != size) {
        return Err(format!("{name} no tiene el tamaño esperado; no se instaló."));
    }
    let mut output = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut buffer = [0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        let n = response.read(&mut buffer).map_err(|_| format!("Se interrumpió la descarga de {name}."))?;
        if n == 0 { break; }
        written += n as u64;
        if written > size {
            return Err(format!("{name} excede el tamaño esperado; no se instaló."));
        }
        output.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        inner.downloaded.fetch_add(n as u64, Ordering::SeqCst);
    }
    output.sync_all().map_err(|e| e.to_string())?;
    drop(output);
    if written != size || digest_file(path)? != sha256 {
        return Err(format!("La verificación SHA-256 de {name} falló; no se instaló."));
    }
    Ok(())
}

/// Lo que falta por descargar, en bytes: los modelos de escucha y, aparte, la voz de
/// trex y las bibliotecas de reconocimiento.
pub fn pending_download(listen: &Path, speech: &Path, runtime_missing: bool) -> (bool, bool, u64) {
    let need_listen = !models_installed(listen);
    let need_speech = cfg!(windows) && !speech_installed(speech);
    let bytes = if need_listen { total_bytes() } else { 0 }
        + if need_speech { SPEECH_ARCHIVE_SIZE } else { 0 }
        + if runtime_missing { RUNTIME_ARCHIVE_SIZE } else { 0 };
    (need_listen, need_speech, bytes)
}

/// Descarga lo que falte. `runtime` es la carpeta de las bibliotecas si no están instaladas.
pub fn download_models(inner: &Inner, listen: &Path, speech: &Path, runtime: Option<&Path>) -> Result<(), String> {
    let (need_listen, need_speech, bytes) = pending_download(listen, speech, runtime.is_some());
    inner.downloaded.store(0, Ordering::SeqCst);
    inner.download_total.store(bytes, Ordering::SeqCst);
    if !need_listen && !need_speech && runtime.is_none() { return Ok(()); }
    let root = listen.parent().ok_or("Carpeta de modelos no válida.")?;
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let token = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let stage = root.join(format!("download-{}-{token}", std::process::id()));
    std::fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = (|| {
        let client = http_client()?;
        #[cfg(windows)]
        if let Some(target) = runtime { download_archive(inner, &client, &stage, target, &RUNTIME_ARCHIVE)?; }
        if need_listen { download_listen(inner, &client, &stage, listen)?; }
        #[cfg(windows)]
        if need_speech { download_archive(inner, &client, &stage, speech, &SPEECH_ARCHIVE)?; }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&stage);
    result
}

fn download_listen(inner: &Inner, client: &reqwest::blocking::Client, stage: &Path, target: &Path) -> Result<(), String> {
    download_files(inner, client, stage, target, MODEL_FILES)
}

/// Descarga el modelo del dictado. Solo se llama tras un clic explícito en Ajustes.
pub fn download_dictation(inner: &Inner, target: &Path) -> Result<(), String> {
    inner.downloaded.store(0, Ordering::SeqCst);
    inner.download_total.store(dictation_bytes(), Ordering::SeqCst);
    if dictation_installed(target) { return Ok(()); }
    let root = target.parent().ok_or("Carpeta de modelos no válida.")?;
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let token = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let stage = root.join(format!("download-{}-{token}", std::process::id()));
    std::fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let result = http_client().and_then(|client| download_files(inner, &client, &stage, target, DICTATION_FILES));
    let _ = std::fs::remove_dir_all(&stage);
    result
}

fn download_files(inner: &Inner, client: &reqwest::blocking::Client, stage: &Path, target: &Path, files: &[ModelFile]) -> Result<(), String> {
    for file in files {
        fetch(inner, client, file.url, file.name, file.size, file.sha256, &stage.join(file.name))?;
    }
    // Todo verificado: se publica archivo a archivo en la carpeta definitiva.
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    for file in files {
        let destination = target.join(file.name);
        let _ = std::fs::remove_file(&destination);
        std::fs::rename(stage.join(file.name), &destination)
            .map_err(|_| "No se pudieron instalar los modelos de voz verificados.".to_string())?;
    }
    Ok(())
}

/// Un paquete .tar.bz2 del que solo interesan unos archivos concretos.
#[cfg(windows)]
struct Archive {
    /// Cómo se nombra en los mensajes de error.
    label: &'static str,
    url: &'static str,
    sha256: &'static str,
    size: u64,
    /// Carpeta dentro del paquete donde están los archivos.
    dir: &'static str,
    files: &'static [SpeechFile],
}

#[cfg(windows)]
const SPEECH_ARCHIVE: Archive = Archive {
    label: "la voz de trex", url: SPEECH_ARCHIVE_URL, sha256: SPEECH_ARCHIVE_SHA256, size: SPEECH_ARCHIVE_SIZE,
    dir: SPEECH_ARCHIVE_DIR, files: SPEECH_FILES,
};

#[cfg(windows)]
const RUNTIME_ARCHIVE: Archive = Archive {
    label: "el componente de reconocimiento", url: RUNTIME_ARCHIVE_URL, sha256: RUNTIME_ARCHIVE_SHA256, size: RUNTIME_ARCHIVE_SIZE,
    dir: RUNTIME_ARCHIVE_DIR, files: RUNTIME_FILES,
};

/// Se verifica el paquete entero, se sacan solo los archivos esperados (nunca
/// rutas del paquete) y cada uno se vuelve a verificar antes de instalarlo.
#[cfg(windows)]
fn download_archive(inner: &Inner, client: &reqwest::blocking::Client, stage: &Path, target: &Path, archive: &Archive) -> Result<(), String> {
    let packed = stage.join(format!("{}.tar.bz2", archive.sha256));
    fetch(inner, client, archive.url, archive.label, archive.size, archive.sha256, &packed)?;
    let unpacked = stage.join(archive.sha256);
    std::fs::create_dir(&unpacked).map_err(|e| e.to_string())?;
    let reader = std::io::BufReader::new(std::fs::File::open(&packed).map_err(|e| e.to_string())?);
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(reader));
    let broken = || format!("No se pudo leer {}; no se instaló.", archive.label);
    for entry in tar.entries().map_err(|_| broken())? {
        let mut entry = entry.map_err(|_| broken())?;
        if !entry.header().entry_type().is_file() { continue; }
        let path = entry.path().map_err(|_| broken())?.into_owned();
        let Some(file) = archive.files.iter().find(|file| path == Path::new(archive.dir).join(file.name)) else { continue };
        if entry.size() != file.size { return Err(broken()); }
        let mut output = std::fs::OpenOptions::new().write(true).create_new(true).open(unpacked.join(file.name)).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry.by_ref().take(file.size), &mut output).map_err(|_| broken())?;
        output.sync_all().map_err(|e| e.to_string())?;
    }
    for file in archive.files {
        let path = unpacked.join(file.name);
        if !std::fs::metadata(&path).is_ok_and(|meta| meta.len() == file.size) || digest_file(&path)? != file.sha256 {
            return Err(format!("La verificación SHA-256 de {} falló; no se instaló.", file.name));
        }
    }
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    for file in archive.files {
        let destination = target.join(file.name);
        let _ = std::fs::remove_file(&destination);
        std::fs::rename(unpacked.join(file.name), &destination)
            .map_err(|_| format!("No se pudo instalar {}.", archive.label))?;
    }
    Ok(())
}

/// Archivos vacíos con el tamaño de los de verdad, para que cuenten como instalados. Solo los entiende el banco de pruebas.
#[cfg(any(test, feature = "pruebas"))]
pub fn pretend(data: &Path, small: bool) -> std::io::Result<()> {
    let put = |folder: &str, name: &str, size: u64| {
        let folder = data.join("voice").join(folder);
        std::fs::create_dir_all(&folder)?;
        std::fs::File::create(folder.join(name))?.set_len(size)
    };
    for file in MODEL_FILES { put(MODELS_DIR, file.name, file.size)?; }
    for file in RUNTIME_FILES { put(RUNTIME_DIR, file.name, file.size)?; }
    for file in SPEECH_FILES { put(SPEECH_DIR, file.name, file.size)?; }
    if small { for file in DICTATION_FILES { put(DICTATION_DIR, file.name, file.size)?; } }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_list_is_pinned_and_https() {
        for file in MODEL_FILES {
            assert!(file.url.starts_with("https://"), "{}", file.name);
            assert_eq!(file.sha256.len(), 64, "{}", file.name);
            assert!(file.size > 0, "{}", file.name);
        }
        assert_eq!(total_bytes(), 161_253_144);
        assert!(SPEECH_ARCHIVE_URL.starts_with("https://"));
        assert_eq!(SPEECH_ARCHIVE_SHA256.len(), 64);
        for file in SPEECH_FILES {
            assert_eq!(file.sha256.len(), 64, "{}", file.name);
            assert!(file.size > 0, "{}", file.name);
        }
    }

    #[test]
    fn only_what_is_missing_gets_downloaded() {
        let dir = std::env::temp_dir().join(format!("trex-voice-pending-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (listen, speech) = (dir.join("listen"), dir.join("speech"));
        std::fs::create_dir_all(&listen).unwrap();
        let (need_listen, need_speech, bytes) = pending_download(&listen, &speech, false);
        assert!(need_listen);
        assert_eq!(need_speech, cfg!(windows));
        assert_eq!(bytes, total_bytes() + if cfg!(windows) { SPEECH_ARCHIVE_SIZE } else { 0 });
        // Las bibliotecas de reconocimiento se suman cuando faltan.
        assert_eq!(pending_download(&listen, &speech, true).2, bytes + RUNTIME_ARCHIVE_SIZE);
        assert!(!runtime_installed(&dir));
        assert!(RUNTIME_ARCHIVE_URL.starts_with("https://") && RUNTIME_ARCHIVE_SHA256.len() == 64);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn models_count_as_installed_only_when_complete() {
        let dir = std::env::temp_dir().join(format!("trex-voice-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!models_installed(&dir));
        // Un archivo con el nombre correcto pero otro tamaño no vale.
        for file in MODEL_FILES { std::fs::write(dir.join(file.name), b"x").unwrap(); }
        assert!(!models_installed(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
