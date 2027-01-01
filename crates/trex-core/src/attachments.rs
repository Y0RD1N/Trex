//! Adjuntos del chat: imágenes desde el portapapeles o un archivo, y archivos
//! arrastrados o pegados, que se guardan para que el asistente los lea.
//!
//! Las imágenes se devuelven en base64 para enviarlas al CLI como bloques de imagen. El
//! frontend las ajusta al tamaño final; aquí solo se limita lo que cruza la IPC.
//!
//! Lo que llega por el portapapeles o en binario lo recibe quien aloja el núcleo, que lo guarda
//! con `store_attachment`.
use base64::Engine;
use serde::Serialize;
use std::io::Read;
use crate::{command, Core};

/// Tamaño máximo de un archivo arrastrado o pegado que se guarda para el asistente.
pub const SAVED_MAX_BYTES: usize = 100 * 1024 * 1024;

/// Tamaño máximo de un archivo de imagen que se acepta adjuntar.
const FILE_MAX_BYTES: u64 = 20 * 1024 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageData {
    pub media_type: String,
    pub data: String,
    pub name: String,
}

/// Tipo de imagen según su firma, no según la extensión.
pub(crate) fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

pub(crate) fn read_image(path: &std::path::Path) -> Result<ImageData, String> {
    read_image_limited(path, FILE_MAX_BYTES)
}

fn read_image_limited(path: &std::path::Path, limit: u64) -> Result<ImageData, String> {
    let metadata = std::fs::metadata(path).map_err(|e| format!("No se pudo leer «{}»: {e}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("«{}» no es un archivo.", path.display()));
    }
    let size_error = || format!("La imagen pesa más de {} MB.", limit / (1024 * 1024));
    if metadata.len() > limit {
        return Err(size_error());
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    std::fs::File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("No se pudo leer «{}»: {e}", path.display()))?;
    if bytes.len() as u64 > limit { return Err(size_error()); }
    let media_type = image_type(&bytes).ok_or("Solo se pueden adjuntar imágenes PNG, JPEG, GIF o WebP.")?;
    Ok(ImageData {
        media_type: media_type.into(),
        data: base64::engine::general_purpose::STANDARD.encode(&bytes),
        name: path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
    })
}

#[command]
pub async fn read_image_file(path: String, project: Option<String>) -> Result<ImageData, String> {
    crate::runtime::spawn_blocking(move || match project {
        Some(project) => read_image_limited(&crate::shared_files::project_preview_path(&path, &project)?, 4 * 1024 * 1024),
        None => read_image(std::path::Path::new(&path)),
    })
        .await
        .map_err(|e| e.to_string())?
}

/// Nombre seguro para guardar: solo el último componente y sin caracteres reservados.
pub(crate) fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() { "archivo".into() } else { clean }
}

/// La ventana manda el nombre en una cabecera, codificado con `encodeURIComponent`.
pub fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&value[index + 1..index + 3], 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Carpeta donde se guardan los adjuntos sin ruta (también los que sube el móvil).
pub fn attachments_dir(core: &Core) -> Result<std::path::PathBuf, String> {
    Ok(core.local_data_dir().map_err(|e| format!("No se encontró la carpeta de la app: {e}"))?.join("attachments"))
}

/// Guarda un adjunto en su propia subcarpeta (dos archivos con el mismo nombre no se pisan).
pub fn store_attachment(root: &std::path::Path, name: &str, bytes: &[u8]) -> Result<std::path::PathBuf, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.as_nanos())
        .unwrap_or_default();
    let dir = root.join(format!("{stamp:x}"));
    std::fs::create_dir_all(&dir).map_err(|e| format!("No se pudo guardar el archivo: {e}"))?;
    let path = dir.join(safe_name(name));
    std::fs::write(&path, bytes).map_err(|e| format!("No se pudo guardar el archivo: {e}"))?;
    Ok(path)
}

/// Lo más que cruza de un archivo en cada viaje entre una ventana y el servidor de otro equipo.
const PART: u64 = 4 * 1024 * 1024;

/// Un trozo de un archivo. El último es el que llega al tamaño que dice.
#[derive(Debug, serde::Serialize)]
pub struct FilePart { pub data: String, pub size: u64 }

fn read_part(path: &std::path::Path, from: u64) -> Result<FilePart, String> {
    use std::io::{Read, Seek, SeekFrom};
    let fail = |e: std::io::Error| format!("No se pudo leer «{}»: {e}", path.display());
    let meta = std::fs::metadata(path).map_err(fail)?;
    if !meta.is_file() { return Err(format!("«{}» no es un archivo.", path.display())); }
    let mut bytes = Vec::new();
    std::fs::File::open(path).and_then(|mut file| { file.seek(SeekFrom::Start(from))?; file.take(PART).read_to_end(&mut bytes) }).map_err(fail)?;
    Ok(FilePart { data: base64::engine::general_purpose::STANDARD.encode(bytes), size: meta.len() })
}

/// Lee un archivo por partes, para una ventana que está en otro equipo.
#[command]
pub async fn read_file_part(path: String, from: u64) -> Result<FilePart, String> {
    crate::runtime::spawn_blocking(move || read_part(&crate::shared_files::expand(&path), from)).await.map_err(|e| e.to_string())?
}

/// Añade un trozo a un adjunto que se está recibiendo. Solo escribe dentro de la carpeta de los adjuntos.
fn add_part(root: &std::path::Path, to: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let inside = || Some(to.canonicalize().ok()?.starts_with(root.canonicalize().ok()?));
    if inside() != Some(true) { return Err("Ese adjunto no está en la carpeta de los adjuntos.".into()); }
    std::fs::OpenOptions::new().append(true).open(to).and_then(|mut file| file.write_all(bytes)).map_err(|e| format!("No se pudo guardar el archivo: {e}"))
}

/// Recibe por partes un archivo que se adjunta desde otro equipo. Contesta dónde quedó, que es el `to` de las siguientes.
#[command]
pub async fn attach_file_part(core: Core, name: String, data: String, to: Option<String>) -> Result<String, String> {
    let root = attachments_dir(&core)?;
    crate::runtime::spawn_blocking(move || {
        let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).map_err(|e| e.to_string())?;
        match to {
            Some(to) => add_part(&root, std::path::Path::new(&to), &bytes).map(|()| to),
            None => store_attachment(&root, &name, &bytes).map(|path| path.to_string_lossy().into_owned()),
        }
    }).await.map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_crosses_in_parts_and_only_lands_among_the_attachments() {
        let dir = tempfile::tempdir().unwrap();
        let (root, whole) = (dir.path().join("attachments"), vec![7_u8; PART as usize + 3]);
        let source = dir.path().join("grande.bin");
        std::fs::write(&source, &whole).unwrap();
        let decode = |part: &FilePart| base64::engine::general_purpose::STANDARD.decode(&part.data).unwrap();
        let first = read_part(&source, 0).unwrap();
        let (one, two) = (decode(&first), decode(&read_part(&source, PART).unwrap()));
        assert_eq!((first.size, one.len(), two.len()), (whole.len() as u64, PART as usize, 3));
        assert!(read_part(&source, first.size).unwrap().data.is_empty() && read_part(dir.path(), 0).is_err());

        let stored = store_attachment(&root, "../grande.bin", &one).unwrap();
        add_part(&root, &stored, &two).unwrap();
        assert!(stored.starts_with(&root) && std::fs::read(&stored).unwrap() == whole);
        for outside in [source.clone(), root.join("../grande.bin"), root.join("no-existe")] { assert!(add_part(&root, &outside, b"x").is_err(), "{}", outside.display()); }
        assert_eq!(std::fs::read(&source).unwrap(), whole);
    }

    #[test]
    fn images_are_recognized_by_their_signature() {
        assert_eq!(image_type(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(image_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(image_type(b"GIF89a..."), Some("image/gif"));
        assert_eq!(image_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(image_type(b"<svg xmlns"), None);
        assert_eq!(image_type(b""), None);
    }

    #[test]
    fn saved_names_stay_inside_their_folder() {
        assert_eq!(safe_name("informe.pdf"), "informe.pdf");
        assert_eq!(safe_name("../../secreto.txt"), "secreto.txt");
        assert_eq!(safe_name("C:\\Windows\\win.ini"), "win.ini");
        assert_eq!(safe_name("a<b>:c?.txt"), "a_b__c_.txt");
        assert_eq!(safe_name(".."), "archivo");
        assert_eq!(safe_name(""), "archivo");
        assert_eq!(percent_decode("informe%20final%C3%B1.pdf"), "informe finalñ.pdf");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn only_real_image_files_are_read() {
        let dir = std::env::temp_dir().join(format!("trex-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("captura.png");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n0000").unwrap();
        let fake = dir.join("notas.png");
        std::fs::write(&fake, b"no soy una imagen").unwrap();

        let image = read_image(&png).unwrap();
        assert_eq!((image.media_type.as_str(), image.name.as_str()), ("image/png", "captura.png"));
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(image.data).unwrap(), b"\x89PNG\r\n\x1a\n0000");
        assert!(read_image(&fake).is_err());
        assert!(read_image(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
