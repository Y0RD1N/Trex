//! Project-scoped originals, thumbnails and metadata. Never follow caller-selected output paths.
use super::{now, Profile};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};

pub(super) const MAX: usize = 20 * 1024 * 1024;
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub id: String,
    pub path: PathBuf,
    pub preview: PathBuf,
    pub created: u64,
    pub prompt: String,
    pub transparent: bool,
    pub width: u32,
    pub height: u32,
    pub source: Option<String>,
}
pub(super) fn key(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
pub(super) fn project_dir(base: &Path, cwd: &Path) -> PathBuf {
    base.join("library").join(key(&cwd.to_string_lossy()))
}
fn bounded(path: &Path, root: &Path) -> Result<Vec<u8>, String> {
    let error = "Archivo de imagen no disponible o fuera de la carpeta permitida.";
    let real = crate::shared_files::project_preview_path(
        path.to_str().ok_or(error)?,
        root.to_str().ok_or(error)?,
    )
    .map_err(|_| error)?;
    if !real.is_file() {
        return Err(error.into());
    }
    let mut bytes = Vec::new();
    fs::File::open(real)
        .map_err(|_| error)?
        .take((MAX + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| error)?;
    validate(&bytes)?;
    Ok(bytes)
}
fn validate(data: &[u8]) -> Result<&'static str, String> {
    if data.len() > MAX {
        return Err("La imagen supera 20 MiB.".into());
    }
    match crate::attachments::image_type(data) {
        Some(kind @ ("image/png" | "image/jpeg")) => Ok(kind),
        _ => Err("Se necesita una imagen PNG o JPEG válida.".into()),
    }
}
fn decode(data: &str) -> Result<Vec<u8>, String> {
    if data.len() > MAX * 4 / 3 + 4 {
        return Err("Imagen demasiado grande.".into());
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| "Codex entregó una imagen dañada.")?;
    validate(&bytes)?;
    Ok(bytes)
}
pub(super) fn extract(item: &Value, profile: &Profile, cwd: &Path) -> Result<Vec<u8>, String> {
    if item["failure"]["type"] == "usageLimitExceeded" {
        return Err("Límite de generación de imágenes alcanzado. Consulta Uso en Codex.".into());
    }
    if item["status"] != "completed" || !item["failure"].is_null() {
        return Err("Codex no pudo completar esta imagen.".into());
    }
    if let Some(path) = item["savedPath"].as_str() {
        for root in [
            profile.home()?.join("generated_images"),
            cwd.join("generated_images"),
        ] {
            if let Ok(bytes) = bounded(Path::new(path), &root) {
                return Ok(bytes);
            }
        }
    }
    if let Some(result) = item["result"].as_str().filter(|s| !s.is_empty()) {
        return decode(result);
    }
    Err("Codex no entregó un archivo local accesible ni datos de imagen. No se ha repetido la solicitud.".into())
}
pub(super) fn reference(
    source: &str,
    cwd: &Path,
    dir: &Path,
    inline: bool,
) -> Result<String, String> {
    let bytes = if inline && source.starts_with("data:image/") {
        decode(
            source
                .split_once(";base64,")
                .ok_or("Referencia inválida.")?
                .1,
        )?
    } else if let Some(photo) = get(dir, source) {
        bounded(&photo.path, dir)?
    } else {
        let path = cwd.join(source);
        bounded(&path, cwd)?
    };
    Ok(format!(
        "data:{};base64,{}",
        validate(&bytes)?,
        STANDARD.encode(&bytes)
    ))
}
pub(super) fn get(dir: &Path, id: &str) -> Option<Photo> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut photo: Photo = serde_json::from_reader(
        fs::File::open(dir.join(format!("{id}.json")))
            .ok()?
            .take(65536),
    )
    .ok()?;
    if photo.id != id {
        return None;
    }
    photo.path = dir.join(format!("{id}.png"));
    photo.preview = dir.join(format!("{id}.preview.png"));
    (photo.path.is_file() && photo.preview.is_file()).then_some(photo)
}
pub(super) fn list(dir: &Path) -> Result<Vec<Photo>, String> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mut photos = Vec::new();
    for entry in fs::read_dir(dir)
        .map_err(|_| "No se pudo abrir la biblioteca.")?
        .flatten()
    {
        let file = entry.file_name();
        if let Some(photo) = file
            .to_str()
            .and_then(|s| s.strip_suffix(".json"))
            .and_then(|id| get(dir, id))
        {
            photos.push(photo);
        }
    }
    photos.sort_by_key(|p| std::cmp::Reverse(p.created));
    Ok(photos)
}
pub(super) fn store(
    dir: &Path,
    id: &str,
    prompt: &str,
    transparent: bool,
    source: Option<String>,
    data: &[u8],
) -> Result<Photo, String> {
    if let Some(photo) = get(dir, id) {
        return Ok(photo);
    }
    if validate(data)? != "image/png" {
        return Err("Codex no entregó un original PNG.".into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(data), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|_| "El PNG está dañado o supera el límite de resolución.")?;
    let mut thumb = Cursor::new(Vec::new());
    image
        .thumbnail(440, 340)
        .write_to(&mut thumb, ImageFormat::Png)
        .map_err(|_| "No se pudo crear la miniatura.")?;
    let photo = Photo {
        id: id.into(),
        created: now(),
        path: dir.join(format!("{id}.png")),
        preview: dir.join(format!("{id}.preview.png")),
        prompt: prompt.chars().take(6000).collect(),
        width: image.width(),
        height: image.height(),
        transparent,
        source,
    };
    fs::create_dir_all(dir).map_err(|_| "No se pudo crear la biblioteca de imágenes.")?;
    let meta = dir.join(format!("{id}.json"));
    let json = serde_json::to_vec(&photo).map_err(|e| e.to_string())?;
    let mut created = vec![];
    for (target, content) in [
        (&photo.path, data),
        (&photo.preview, thumb.get_ref().as_slice()),
        (&meta, json.as_slice()),
    ] {
        let result = fs::File::create_new(target).and_then(|mut f| {
            created.push(target);
            f.write_all(content)
        });
        if result.is_err() {
            for path in created {
                let _ = fs::remove_file(path);
            }
            return get(dir, id).ok_or_else(|| {
                "No se pudo guardar la imagen. Comprueba el espacio y los permisos.".into()
            });
        }
    }
    Ok(photo)
}
