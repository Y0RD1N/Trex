//! Sirve los archivos del proyecto para probar una maqueta sin montar un servidor.
//! Solo loopback, con un nombre de host aleatorio que ninguna otra web conoce.
use super::*;
use axum::{
    body::Body,
    extract::State,
    http::{header, HeaderMap, Method, Response, StatusCode, Uri},
    Router,
};
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 64 * 1024 * 1024;
#[derive(Clone)]
struct Files {
    host: Arc<str>,
    root: Arc<PathBuf>,
    /// Carpeta de la última maqueta. Un sitio compilado pide «/assets» desde su propia carpeta.
    base: Arc<Mutex<PathBuf>>,
}
pub struct Site {
    files: Files,
    task: tauri::async_runtime::JoinHandle<()>,
}
impl Drop for Site {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Site {
    pub fn start(root: PathBuf) -> Result<Self, String> {
        let fail = |err: std::io::Error| format!("No se pudo servir el proyecto. {err}");
        let listener =
            std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).map_err(fail)?;
        listener.set_nonblocking(true).map_err(fail)?;
        let port = listener.local_addr().map_err(fail)?.port();
        let name = crate::remote::hex(&crate::remote::random_bytes::<12>()?);
        let files = Files {
            host: format!("{name}.localhost:{port}").into(),
            base: Arc::new(Mutex::new(root.clone())),
            root: root.into(),
        };
        let app = Router::new().fallback(serve).with_state(files.clone());
        let task = tauri::async_runtime::spawn(async move {
            if let Ok(listener) = tokio::net::TcpListener::from_std(listener) {
                let _ = axum::serve(listener, app).await;
            }
        });
        Ok(Self { files, task })
    }
    pub fn root(&self) -> &Path {
        &self.files.root
    }
    /// La dirección de un archivo que ya se comprobó que está dentro del proyecto.
    pub fn url(&self, file: &Path) -> Result<String, String> {
        let relative = file
            .strip_prefix(self.root())
            .map_err(|_| "El archivo está fuera del proyecto.")?;
        *self.files.base.lock().unwrap_or_else(|e| e.into_inner()) =
            file.parent().unwrap_or(self.root()).to_path_buf();
        let mut url = reqwest::Url::parse(&format!("http://{}/", self.files.host))
            .map_err(|e| e.to_string())?;
        url.path_segments_mut()
            .map_err(|_| "Ruta no válida.")?
            .extend(
                relative
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned()),
            );
        Ok(url.into())
    }
}
fn decode(raw: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(raw.len());
    let mut rest = raw.bytes();
    while let Some(b) = rest.next() {
        bytes.push(if b == b'%' {
            let pair = [rest.next()?, rest.next()?];
            u8::from_str_radix(std::str::from_utf8(&pair).ok()?, 16).ok()?
        } else {
            b
        });
    }
    String::from_utf8(bytes).ok()
}
/// Nada oculto (.env, .git), ni enlaces, ni tramos que salgan de la carpeta.
fn find(folder: &Path, path: &str) -> Option<PathBuf> {
    let mut file = folder.to_path_buf();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if part.starts_with('.') || part.contains(['\\', ':', '\0']) {
            return None;
        }
        file.push(part);
        if std::fs::symlink_metadata(&file).ok()?.file_type().is_symlink() {
            return None;
        }
    }
    if file.is_dir() {
        file.push("index.html");
    }
    let meta = std::fs::symlink_metadata(&file).ok()?;
    (meta.is_file() && meta.len() <= MAX_FILE).then_some(file)
}
fn mime(file: &Path) -> &'static str {
    match file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" | "webmanifest" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "txt" | "md" | "csv" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
async fn serve(
    State(files): State<Files>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response<Body> {
    let reply = |status: StatusCode, kind: &str, body: Vec<u8>| {
        Response::builder()
            .status(status)
            .header(header::CONTENT_TYPE, kind)
            .header(header::CACHE_CONTROL, "no-store")
            .header("X-Content-Type-Options", "nosniff")
            .body(Body::from(body))
            .unwrap_or_default()
    };
    let known = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| h.eq_ignore_ascii_case(&files.host));
    if !known || !matches!(method, Method::GET | Method::HEAD) {
        return reply(StatusCode::FORBIDDEN, "text/plain", vec![]);
    }
    let found = tauri::async_runtime::spawn_blocking(move || {
        let path = decode(uri.path())?;
        let base = files.base.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let file = find(&files.root, &path).or_else(|| find(&base, &path))?;
        Some((mime(&file), std::fs::read(&file).ok()?))
    })
    .await;
    match found {
        Ok(Some((kind, body))) => reply(StatusCode::OK, kind, body),
        _ => reply(StatusCode::NOT_FOUND, "text/plain; charset=utf-8", "No existe en el proyecto.".into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_visible_project_files_are_served() {
        let root = std::env::temp_dir().join(format!("trex-site-{}", std::process::id()));
        std::fs::create_dir_all(root.join("sub")).unwrap();
        for (file, text) in [("sub/index.html", "hola"), (".env", "CLAVE"), ("a b.css", "x")] {
            std::fs::write(root.join(file), text).unwrap();
        }
        assert!(find(&root, "/sub/").unwrap().ends_with("index.html"));
        assert!(find(&root, &decode("/a%20b.css").unwrap()).is_some());
        for path in ["/.env", "/sub/../.env", "/../x", "/C:/Windows/win.ini", "/sub\\index.html", "/nada"] {
            assert!(find(&root, path).is_none(), "{path}");
        }
        assert!(decode("/%zz").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
