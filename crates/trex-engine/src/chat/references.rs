//! Citas del borrador, archivos compartidos y capturas. De `src/imageReferences.ts`, `src/sharedFiles.ts`,
//! `src/capturePreviews.ts` y las instrucciones de `src/planDiagram.ts`.
//!
//! Las posiciones van en bytes, como se corta un `&str`.
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::commands::around;
use super::format::{js_round, to_fixed};
use crate::json::{list, Fields, Json};
use crate::text::{byte_at, is_space, len16, script_regex, trim};

// --- Citas ------------------------------------------------------------------------

/// Qué adjunto se cita: `[Imagen 1]` o `[Archivo 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReferenceKind {
    #[serde(rename = "Imagen")]
    Image,
    #[serde(rename = "Archivo")]
    File,
}

pub fn reference(kind: ReferenceKind, index: usize) -> String {
    format!("[{} {}]", if kind == ReferenceKind::Image { "Imagen" } else { "Archivo" }, index + 1)
}

pub fn image_reference(index: usize) -> String { reference(ReferenceKind::Image, index) }

pub fn file_reference(index: usize) -> String { reference(ReferenceKind::File, index) }

/// Las citas del texto: dónde está cada una, de qué es y su número, que empieza en 1.
fn references(text: &str) -> impl Iterator<Item = (Range<usize>, ReferenceKind, usize)> + '_ {
    static REFERENCE: LazyLock<Regex> = LazyLock::new(|| script_regex(r"\[(Imagen|Archivo) ([0-9]+)\]"));
    REFERENCE.captures_iter(text).filter_map(|found| {
        let kind = if &found[1] == "Imagen" { ReferenceKind::Image } else { ReferenceKind::File };
        Some((found.get(0)?.range(), kind, found[2].parse().ok()?))
    })
}

struct TextEdit { range: Range<usize>, text: String }

/// Dónde queda una posición tras los cambios. Dentro de un trozo cambiado, a la misma distancia de su principio.
fn move_offset(text: &str, offset: usize, edits: &[TextEdit]) -> usize {
    let (mut added, mut removed) = (0, 0);
    for TextEdit { range, text: new } in edits {
        if offset <= range.start { break; }
        if offset < range.end { return range.start + added - removed + byte_at(new, len16(around(&text[range.start..], offset - range.start).0)); }
        added += new.len();
        removed += range.len();
    }
    offset + added - removed
}

/// Una lectura del portapapeles puede terminar después de que la persona haya seguido escribiendo.
pub fn move_selection(before: &str, after: &str, selection: Range<usize>) -> Range<usize> {
    let same = |pairs: &mut dyn Iterator<Item = (char, char)>| pairs.take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum::<usize>();
    let start = same(&mut before.chars().zip(after.chars()));
    let end = same(&mut before[start..].chars().rev().zip(after[start..].chars().rev()));
    let edits = [TextEdit { range: start..before.len() - end, text: after[start..after.len() - end].to_string() }];
    move_offset(before, selection.start, &edits)..move_offset(before, selection.end, &edits)
}

/// Cita `count` adjuntos desde el número `first` en lugar de lo seleccionado, y deja el cursor detrás.
pub fn insert_image_references(text: &str, selection: Range<usize>, first: usize, count: usize, kind: ReferenceKind) -> (String, Range<usize>) {
    if count == 0 { return (text.to_string(), selection); }
    let (before, after) = (around(text, selection.start).0, around(text, selection.end).1);
    let cited: Vec<String> = (first..first + count).map(|index| reference(kind, index)).collect();
    let glue = if before.is_empty() || before.ends_with(is_space) { "" } else { " " };
    let start = format!("{before}{glue}{} ", cited.join(" "));
    let caret = start.len();
    (start + after.strip_prefix(' ').unwrap_or(after), caret..caret)
}

/// Quitar un adjunto elimina sus citas y renumera las restantes sin mover el cursor al final.
pub fn remove_image_reference(text: &str, selection: Range<usize>, index: usize, total: usize, kind: ReferenceKind) -> (String, Range<usize>) {
    let edits: Vec<TextEdit> = references(text).filter(|(_, of, number)| *of == kind && (index + 1..=total).contains(number)).map(|(range, _, number)| {
        // Con una cita se va también el espacio que la sigue.
        if number == index + 1 { TextEdit { range: range.start..range.end + usize::from(text[range.end..].starts_with(' ')), text: String::new() } }
        else { TextEdit { range, text: reference(kind, number - 2) } }
    }).collect();
    let (mut value, mut copied) = (String::new(), 0);
    for edit in &edits {
        value.push_str(&text[copied..edit.range.start]);
        value.push_str(&edit.text);
        copied = edit.range.end;
    }
    (value + &text[copied..], move_offset(text, selection.start, &edits)..move_offset(text, selection.end, &edits))
}

/// El historial conserva el texto original, sin repetir las etiquetas del transporte: al principio del mensaje, cada
/// imagen viaja detrás de la suya.
pub fn without_image_labels(content: Vec<&Json>) -> Vec<&Json> {
    let labelled = |index: &usize| content.get(index * 2).is_some_and(|part| part.text("type") == "text" && part.text("text") == image_reference(*index))
        && content.get(index * 2 + 1).is_some_and(|part| matches!(part.text("type"), "image" | "localImage"));
    let end = (0..).take_while(labelled).count() * 2;
    content.into_iter().enumerate().filter(|(index, _)| *index >= end || index % 2 == 1).map(|(_, part)| part).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextPart { Text(String), Reference { kind: ReferenceKind, index: usize, text: String } }

/// Trozos del texto con las citas separadas, para pintarlas como etiquetas. Con un límite de imágenes o de archivos, las
/// que se pasan de él son texto.
pub fn reference_parts(text: &str, images: Option<usize>, files: Option<usize>) -> Vec<TextPart> {
    let (mut parts, mut last) = (Vec::new(), 0);
    for (range, kind, number) in references(text) {
        let limit = if kind == ReferenceKind::Image { images } else { files };
        if number == 0 || limit.is_some_and(|limit| number > limit) { continue; }
        if range.start > last { parts.push(TextPart::Text(text[last..range.start].to_string())); }
        parts.push(TextPart::Reference { kind, index: number - 1, text: text[range.clone()].to_string() });
        last = range.end;
    }
    if last < text.len() || parts.is_empty() { parts.push(TextPart::Text(text[last..].to_string())); }
    parts
}

// --- Archivos adjuntos ------------------------------------------------------------

/// Los archivos viajan como rutas al final del mensaje: el asistente los lee con sus herramientas y el historial los
/// recupera sin guardar nada aparte.
pub const FILES_HEADER: &str = "Archivos adjuntos:";

pub fn with_attached_files(text: &str, paths: &[String]) -> String {
    if paths.is_empty() { return text.to_string(); }
    let list: Vec<String> = paths.iter().enumerate().map(|(index, path)| format!("{}: {path}", file_reference(index))).collect();
    format!("{text}{}{FILES_HEADER}\n{}", if text.is_empty() { "" } else { "\n\n" }, list.join("\n"))
}

/// El texto que escribió la persona y las rutas que adjuntó.
pub fn split_attached_files(text: &str) -> (String, Vec<String>) {
    static ATTACHED: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?:^|\n\n)Archivos adjuntos:\n((?:\[Archivo [0-9]+\]: [^\n]+(?:\n|$))+)\s*$"));
    let Some(found) = ATTACHED.captures(text) else { return (text.to_string(), Vec::new()) };
    let files = trim(&found[1]).split('\n').map(|line| trim(line.split_once("]: ").map_or(line, |(_, path)| path)).to_string()).collect();
    (text[..found.get(0).map_or(0, |found| found.start())].to_string(), files)
}

// --- Archivos compartidos ---------------------------------------------------------

macro_rules! plan_diagram { () => { concat!(
    "Plans/flows/architecture: trex-map JSON fence {title,headline?,focus?,steps:[{label,detail,owner?,caption?,icon?,color?}],links?:[[from,to,label?]]}. ",
    "2-16 steps, 1-based, default sequential.") } }

macro_rules! file_sharing { ($example:literal) => { concat!("For each file, attach it by Markdown link to its absolute local path on a line of its own. ", $example, " ",
    plan_diagram!(), " Other diagrams: Mermaid. Local images: Markdown. ",
    "Mockups: attach self-contained project HTML (<256 KiB). Verify it renders offline without JS (inline CSS/assets, radio tabs, details or noscript).") } }

/// Ayuda de presentación común a los cuatro agentes. No cambia el modo de trabajo.
pub const PLAN_DIAGRAM_INSTRUCTIONS: &str = plan_diagram!();

/// Lo que se añade a las instrucciones del asistente para que sepa adjuntar archivos. Una sola línea, sin comillas dobles
/// ni `\`: viaja como argumento del CLI. En Windows el ejemplo lleva la unidad; con uno de Unix, los agentes escribían
/// `/C:/…` o `/c/…` (Git Bash).
pub const FILE_SHARING_INSTRUCTIONS: &str = if cfg!(windows) { file_sharing!("Use [CV.pdf](<C:/My Files/CV.pdf>), never /C:/ or /c/.") }
    else { file_sharing!("Use [CV.pdf](</home/me/My Files/CV.pdf>).") };

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileKind { Image, Pdf, Document, Sheet, Slides, Code, Archive, Audio, Video, Text, Other }

/// Lo que sigue al último punto, en minúsculas.
fn extension(name: &str) -> String { name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default() }

/// Tipo de archivo según la extensión (para el icono y la vista previa).
pub fn file_kind(name: &str) -> FileKind {
    match extension(name).as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => FileKind::Image,
        "pdf" => FileKind::Pdf,
        "doc" | "docx" | "odt" | "rtf" | "pages" => FileKind::Document,
        "xls" | "xlsx" | "ods" | "csv" | "tsv" | "numbers" => FileKind::Sheet,
        "ppt" | "pptx" | "odp" | "key" => FileKind::Slides,
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" => FileKind::Archive,
        "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" | "opus" => FileKind::Audio,
        "mp4" | "mkv" | "webm" | "mov" | "avi" => FileKind::Video,
        "txt" | "md" | "markdown" | "log" | "rst" => FileKind::Text,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "json" | "py" | "rs" | "go" | "java" | "kt" | "swift" | "rb" | "php" | "c" | "h" | "cpp" | "hpp" | "cs"
        | "css" | "scss" | "htm" | "html" | "xml" | "svg" | "yml" | "yaml" | "toml" | "ini" | "sh" | "bash" | "zsh" | "ps1" | "sql" | "lua" => FileKind::Code,
        _ => FileKind::Other,
    }
}

/// Cómo se describe un archivo en su tarjeta y en el visor: «Markdown», «PDF», «Hoja de cálculo»… Algunos formatos se
/// reconocen mejor por su nombre que por su tipo.
pub fn file_kind_label(name: &str) -> &'static str {
    match extension(name).as_str() {
        "md" | "markdown" => return "Markdown",
        "html" | "htm" => return "Página web",
        "svg" => return "Imagen SVG",
        "json" => return "JSON",
        "log" => return "Registro",
        _ => {}
    }
    match file_kind(name) {
        FileKind::Image => "Imagen",
        FileKind::Pdf => "PDF",
        FileKind::Document => "Documento",
        FileKind::Sheet => "Hoja de cálculo",
        FileKind::Slides => "Presentación",
        FileKind::Code => "Código",
        FileKind::Archive => "Archivo comprimido",
        FileKind::Audio => "Audio",
        FileKind::Video => "Vídeo",
        FileKind::Text => "Texto",
        FileKind::Other => "Archivo",
    }
}

/// Tamaño legible: «830 B», «12 KB», «3,4 MB».
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 { return format!("{bytes} B"); }
    let (mut value, mut units) = (bytes as f64 / 1024.0, ["KB", "MB", "GB", "TB"].into_iter());
    let mut unit = units.next().unwrap_or_default();
    while value >= 1024.0 {
        let Some(larger) = units.next() else { break };
        (value, unit) = (value / 1024.0, larger);
    }
    let number = if value < 10.0 { to_fixed(value, 1).replace('.', ",").replace(",0", "") } else { js_round(value).to_string() };
    format!("{number} {unit}")
}

fn is_windows_path(value: &str) -> bool { matches!(value.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic()) }

/// Ruta de red de Windows (`\\servidor\carpeta`).
fn is_unc_path(value: &str) -> bool { value.strip_prefix(r"\\").is_some_and(|rest| !rest.is_empty() && !rest.starts_with(['\\', '/'])) }

/// Unidad de Windows escrita como ruta de Unix: `/C:/Users/…` (lo que queda de `file:///C:/…`) o `/c/Users/…` (Git Bash,
/// el terminal de los agentes en Windows). Windows no encuentra ninguna de las dos, así que se pasan a `C:/Users/…`.
/// `/c/…` solo se traduce si el proyecto está en Windows: en Unix es una ruta normal.
fn windows_drive(value: String, cwd: &str) -> String {
    match value.as_bytes() {
        [b'/', ..] if is_windows_path(&value[1..]) => value[1..].to_string(),
        [b'/', drive, b'/', ..] if drive.is_ascii_alphabetic() && (is_windows_path(cwd) || is_unc_path(cwd)) => {
            format!("{}:{}", drive.to_ascii_uppercase() as char, &value[2..])
        }
        _ => value,
    }
}

/// `decodeURIComponent(value)`: nada si algún `%` no es la escritura de un carácter.
fn decode_uri(value: &str) -> Option<String> {
    let (mut bytes, mut rest) = (Vec::new(), value.as_bytes());
    while let Some((byte, after)) = rest.split_first() {
        rest = after;
        if *byte != b'%' { bytes.push(*byte); continue; }
        let digit = |at: usize| (*after.get(at)? as char).to_digit(16);
        bytes.push((digit(0)? * 16 + digit(1)?) as u8);
        rest = &after[2..];
    }
    String::from_utf8(bytes).ok()
}

/// Ruta local a la que apunta un enlace, o nada si es una web, un ancla u otra cosa. Admite `file://`, rutas absolutas
/// (también de Windows y de red), `~/` y rutas relativas al proyecto; quita las referencias a líneas (`:12`, `:12:3`, `#L12`).
pub fn local_file_path(href: &str, cwd: &str) -> Option<String> {
    static FILE_HOST: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^[Ff][Ii][Ll][Ee]://([^/]+)(/.*)?$"));
    static FILE: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^[Ff][Ii][Ll][Ee]:(?://[^/]*)?"));
    static SCHEME: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^[A-Za-z][A-Za-z0-9+.-]*:"));
    static LINE_ANCHOR: LazyLock<Regex> = LazyLock::new(|| script_regex(r"#[Ll][0-9]+(?:-[Ll]?[0-9]+)?$"));
    static LINE_SUFFIX: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(\.[A-Za-z0-9]+):[0-9]+(?::[0-9]+)?$"));
    let href = trim(href);
    if href.is_empty() || href.starts_with('#') { return None; }
    // Se decodifica una vez y antes de mirar qué es: `C:%5CUsers` es `C:\Users`.
    let mut value = decode_uri(href).unwrap_or_else(|| href.to_string());
    if FILE.is_match(&value) {
        value = match FILE_HOST.captures(&value).filter(|found| !found[1].eq_ignore_ascii_case("localhost")) {
            Some(found) => format!(r"\\{}{}", &found[1], found.get(2).map_or("", |path| path.as_str()).replace('/', r"\")),
            None => FILE.replace(&value, "").into_owned(),
        };
    } else if SCHEME.is_match(&value) && !is_windows_path(&value) {
        return None;
    }
    let value = windows_drive(value, cwd);
    let value = LINE_ANCHOR.replace(&value, "");
    let value = LINE_SUFFIX.replace(&value, "$1").into_owned();
    if value.is_empty() { return None; }
    if value.starts_with('/') || value.starts_with("~/") || is_windows_path(&value) || is_unc_path(&value) { return Some(value); }
    if cwd.is_empty() { return None; }
    let separators = ['\\', '/'];
    let mut resolved: Vec<&str> = Vec::new();
    for part in cwd.trim_end_matches(separators).split(separators).chain(value.split(separators)) {
        match part {
            ".." => if resolved.len() > 1 { resolved.pop(); },
            "." => {}
            "" if !resolved.is_empty() => {}
            _ => resolved.push(part),
        }
    }
    Some(resolved.join(if cwd.contains('\\') && !cwd.contains('/') { r"\" } else { "/" })).filter(|path| !path.is_empty())
}

/// Si una vista previa automática se queda dentro del proyecto, antes de resolver la ruta física.
pub fn can_preview_project_file(path: &str, project: &str) -> bool {
    let normalize = |value: &str| value.replace('\\', "/").trim_end_matches('/').to_string();
    let (root, candidate) = (normalize(project) + "/", normalize(path));
    if project.is_empty() || project.replace('\\', "/").starts_with("//") || candidate.starts_with("//") { return false; }
    if is_windows_path(project) { return candidate.to_lowercase().starts_with(&root.to_lowercase()); }
    project.starts_with('/') && candidate.starts_with(&root)
}

/// Nombre del archivo de una ruta.
pub fn base_name(path: &str) -> &str { path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or(path) }

/// Carpeta del archivo, relativa al proyecto si está dentro y con `~` para la carpeta personal (la más concreta de las
/// dos). En Windows no distingue mayúsculas.
pub fn folder_label(path: &str, cwd: &str, home: &str) -> String {
    let separators = ['\\', '/'];
    let path = path.trim_end_matches(separators);
    let folder = match path.rfind(separators).map_or(path, |at| &path[..at]) { "" => "/", folder => folder };
    let (project, home) = (cwd.trim_end_matches(separators), home.trim_end_matches(separators));
    let fold = |value: &str| if is_windows_path(folder) || is_unc_path(folder) { value.to_lowercase() } else { value.to_string() };
    // Lo que queda de la carpeta dentro de otra (vacío si es la misma), o nada si está fuera.
    let inside = |root: &str| {
        if root.is_empty() { return None; }
        if fold(folder) == fold(root) { return Some(""); }
        let (head, rest) = folder.split_at(byte_at(folder, len16(root) + 1));
        (fold(head).strip_suffix(separators) == Some(fold(root).as_str())).then_some(rest)
    };
    match (inside(project), inside(home)) {
        (Some(rest), personal) if personal.is_none() || len16(project) >= len16(home) => if rest.is_empty() { base_name(project) } else { rest }.to_string(),
        (_, Some("")) => "~".into(),
        (_, Some(rest)) => format!("~{}{rest}", if folder.contains('\\') { '\\' } else { '/' }),
        _ => folder.to_string(),
    }
}

// --- Capturas ---------------------------------------------------------------------

/// Una captura de la extensión no pasa de unos pocos MiB en base64.
const MAX_CAPTURE: usize = 12 * 1024 * 1024;

/// Huella de una imagen en base64: FNV-1a de 32 bits más su longitud.
fn fingerprint(data: &str) -> String {
    let hash = data.encode_utf16().fold(0x811c_9dc5_u32, |hash, unit| (hash ^ u32::from(unit)).wrapping_mul(0x0100_0193));
    let (mut length, mut digits) = (len16(data), Vec::new());
    while length > 0 { digits.extend(char::from_digit((length % 36) as u32, 36)); length /= 36; }
    format!("capture:{hash:08x}-{}", digits.iter().rev().collect::<String>())
}

/// Las capturas de un resultado MCP (`[{ type: "image", mimeType, data }, …]`) como artefactos del chat. Sus bytes no
/// entran en el estado, que pesaría demasiado: queda solo su huella.
pub fn capture_preview_artifacts(content: &Value) -> Vec<Value> {
    list(content).iter().take(8).filter_map(|block| {
        let (kind, data) = (block.text("mimeType"), block.text("data"));
        let valid = block.text("type") == "image" && matches!(kind, "image/jpeg" | "image/png") && !data.is_empty() && len16(data) <= MAX_CAPTURE;
        valid.then(|| json!({ "id": fingerprint(data), "mimeType": kind, "kind": "capture", "storage": "local", "provenance": null }))
    }).collect()
}

/// Los artefactos de un resultado, si contiene capturas.
pub fn capture_result(content: &Value) -> Option<Vec<Value>> { Some(capture_preview_artifacts(content)).filter(|artifacts| !artifacts.is_empty()) }

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: ReferenceKind = ReferenceKind::Image;
    const FILE: ReferenceKind = ReferenceKind::File;

    #[test]
    fn pasting_cites_each_image_at_the_caret() {
        let insert = |text: &str, selection: Range<usize>, first, count| insert_image_references(text, selection, first, count, IMAGE);
        assert_eq!(insert("Compara con esta", 8..8, 0, 2), ("Compara [Imagen 1] [Imagen 2] con esta".into(), 30..30));
        assert_eq!(insert("Mira esto", 4..4, 0, 1), ("Mira [Imagen 1] esto".into(), 16..16));
        assert_eq!(insert("", 0..0, 0, 1), ("[Imagen 1] ".into(), 11..11));
        let text = "á漢🙂\nfin";
        assert_eq!(insert(text, text.find("fin").unwrap()..text.len(), 2, 1).0, "á漢🙂\n[Imagen 3] ");
        assert_eq!(insert("Mira", 1..2, 0, 0), ("Mira".into(), 1..2));
        assert_eq!(insert_image_references("Lee", 3..3, 1, 1, FILE).0, "Lee [Archivo 2] ");
    }

    #[test]
    fn removing_an_image_drops_its_citations_and_renumbers_the_rest() {
        let text = "[Imagen 1] compara [Imagen 2] y [Imagen 3]. Mira [Imagen 2] otra vez.";
        let (next, selection) = remove_image_reference(text, text.find("Mira").unwrap()..text.len(), 1, 3, IMAGE);
        assert_eq!(next, "[Imagen 1] compara y [Imagen 2]. Mira otra vez.");
        assert_eq!(&next[selection], "Mira otra vez.");
        assert_eq!(remove_image_reference("[Imagen 1] ", 11..11, 0, 1, IMAGE), (String::new(), 0..0));
        assert_eq!(remove_image_reference("[Imagen 1] [Imagen 99]", 0..0, 0, 1, IMAGE).0, "[Imagen 99]");
        assert_eq!(remove_image_reference("[Imagen 1] [Archivo 1] [Archivo 2]", 0..0, 0, 2, FILE).0, "[Imagen 1] [Archivo 1]");
        assert_eq!(remove_image_reference("[Imagen 10]é", 9..12, 0, 10, IMAGE), ("[Imagen 9]é".into(), 9..11), "el cursor dentro de una cita se queda en ella");
    }

    #[test]
    fn a_late_clipboard_read_keeps_the_paste_point_while_typing() {
        assert_eq!(move_selection("Mira esto", "Mira esto ahora", 9..9), 9..9);
        assert_eq!(move_selection("Mira esto", "Por favor, Mira esto", 9..9), 20..20);
        assert_eq!(move_selection("Mira esto", "Mira esto", 5..9), 5..9);
        assert_eq!(move_selection("añé", "añèó", 5..5), 7..7, "las letras no se parten por en medio");
    }

    #[test]
    fn transport_labels_are_not_shown_from_the_history() {
        let read = |content: Value| without_image_labels(list(&content).iter().filter_map(Value::as_object).collect()).into_iter().cloned().map(Value::Object).collect::<Vec<_>>();
        let text = "[Imagen 2] compárala con [Imagen 1].";
        let sent = json!([{ "type": "text", "text": "[Imagen 1]" }, { "type": "image", "url": "a" }, { "type": "text", "text": "[Imagen 2]" }, { "type": "localImage", "path": "b" },
            { "type": "text", "text": text }]);
        assert_eq!(read(sent), [json!({ "type": "image", "url": "a" }), json!({ "type": "localImage", "path": "b" }), json!({ "type": "text", "text": text })]);
        let legacy = json!([{ "type": "image", "url": "old" }, { "type": "text", "text": "[Imagen 1]" }]);
        assert_eq!(read(legacy.clone()), list(&legacy));
        let alone = json!([{ "type": "text", "text": "[Imagen 1]" }]);
        assert_eq!(read(alone.clone()), list(&alone), "sin imagen detrás es lo que escribió la persona");
    }

    #[test]
    fn attached_files_travel_as_paths_at_the_end() {
        let paths = [r"C:\Users\Ana\informe final.pdf".to_string(), "/home/ana/datos.csv".into()];
        let text = with_attached_files("Resume [Archivo 1] con [Archivo 2]", &paths);
        assert_eq!(text, "Resume [Archivo 1] con [Archivo 2]\n\nArchivos adjuntos:\n[Archivo 1]: C:\\Users\\Ana\\informe final.pdf\n[Archivo 2]: /home/ana/datos.csv");
        assert_eq!(split_attached_files(&text), ("Resume [Archivo 1] con [Archivo 2]".into(), paths.to_vec()));
        assert_eq!(split_attached_files(&with_attached_files("", &paths[1..])), (String::new(), paths[1..].to_vec()));
        assert_eq!(split_attached_files("Sin adjuntos"), ("Sin adjuntos".into(), vec![]));
        assert_eq!(split_attached_files("Archivos adjuntos:\n[Archivo 1]: a\n\nY esto"), ("Archivos adjuntos:\n[Archivo 1]: a\n\nY esto".into(), vec![]));
        assert_eq!(with_attached_files("Hola", &[]), "Hola");
    }

    #[test]
    fn citations_are_split_from_the_text() {
        let text = |text: &str| TextPart::Text(text.into());
        assert_eq!(reference_parts("Mira [Imagen 1] y [Archivo 3]", Some(1), Some(2)),
            [text("Mira "), TextPart::Reference { kind: IMAGE, index: 0, text: "[Imagen 1]".into() }, text(" y [Archivo 3]")]);
        assert_eq!(reference_parts("[Archivo 3]", None, None), [TextPart::Reference { kind: FILE, index: 2, text: "[Archivo 3]".into() }]);
        assert_eq!(reference_parts("[Imagen 0]", None, None), [text("[Imagen 0]")]);
        assert_eq!(reference_parts("", None, None), [text("")]);
    }

    #[test]
    fn links_to_local_files_are_recognized() {
        let cwd = "/home/ana/proyecto";
        for (href, path) in [("/home/ana/cv/CV.pdf", "/home/ana/cv/CV.pdf"), ("file:///home/ana/Mis%20archivos/Informe.pdf", "/home/ana/Mis archivos/Informe.pdf"),
            ("~/Descargas/foto.png", "~/Descargas/foto.png"), ("output/pdf/CV.pdf", "/home/ana/proyecto/output/pdf/CV.pdf"), ("./src/../README.md", "/home/ana/proyecto/README.md"),
            ("src/app.ts:42", "/home/ana/proyecto/src/app.ts"), ("src/app.ts:42:7", "/home/ana/proyecto/src/app.ts"),
            ("/home/ana/proyecto/src/app.ts#L10-L20", "/home/ana/proyecto/src/app.ts"), (r"C:\Users\ana\cv.pdf", r"C:\Users\ana\cv.pdf"),
            ("100%.txt", "/home/ana/proyecto/100%.txt"), ("a%C3%B1o.md", "/home/ana/proyecto/año.md"), ("a%C3.md", "/home/ana/proyecto/a%C3.md")] {
            assert_eq!(local_file_path(href, cwd).as_deref(), Some(path), "{href}");
        }
        assert_eq!(local_file_path("file:///C:/Users/ana/cv.pdf", "").as_deref(), Some("C:/Users/ana/cv.pdf"));
        for web in ["https://example.com/a.pdf", "mailto:a@b.c", "#seccion", "", "javascript:alert(1)"] { assert_eq!(local_file_path(web, cwd), None, "{web}"); }
        assert_eq!(local_file_path("docs/a.md", ""), None, "sin proyecto no hay base para una ruta relativa");
    }

    #[test]
    fn windows_drives_written_as_unix_paths_point_to_the_real_file() {
        let (windows, unix) = (r"D:\proyecto", "/home/ana/proyecto");
        for (href, cwd, path) in [("/C:/Users/Mi PC/AppData/Local/Temp/r.png", windows, "C:/Users/Mi PC/AppData/Local/Temp/r.png"),
            ("/d:/proyecto/src/app.ts:12", "", "d:/proyecto/src/app.ts"), (r"/C:\Users\ana\a.pdf", unix, r"C:\Users\ana\a.pdf"),
            // `/c/…`: Git Bash, solo si el proyecto está en Windows; en Unix es una carpeta normal.
            ("/c/Users/Mi PC/a.png", windows, "C:/Users/Mi PC/a.png"), ("/d/proyecto/out/CV.pdf#L3", "D:/proyecto", "D:/proyecto/out/CV.pdf"),
            ("/c/Users/ana/a.png", unix, "/c/Users/ana/a.png"), ("/home/ana/a.png", windows, "/home/ana/a.png"), ("out/a.md", windows, r"D:\proyecto\out\a.md"),
            ("file://servidor/compartida/Informe.pdf", "", r"\\servidor\compartida\Informe.pdf"), ("file://localhost/home/ana/a.pdf", "", "/home/ana/a.pdf"),
            ("C:%5CUsers%5CMi%20PC%5Ca.md", "", r"C:\Users\Mi PC\a.md"), ("%5C%5Cservidor%5Cdocs%5Ca.md", "", r"\\servidor\docs\a.md")] {
            assert_eq!(local_file_path(href, cwd).as_deref(), Some(path), "{href}");
        }
    }

    #[test]
    fn automatic_previews_stay_under_the_project() {
        let root = "X:/Projects/trex";
        assert!(can_preview_project_file(r"x:\Projects\trex\assets\mockup.png", root));
        assert!(!can_preview_project_file("X:/Projects/trex-other/mockup.png", root));
        assert!(!can_preview_project_file("//server/share/file.png", "//server/share"));
        assert!(can_preview_project_file("/home/ana/project/diagram.png", "/home/ana/project"));
    }

    #[test]
    fn files_are_described_by_kind_size_and_folder() {
        assert_eq!(["CV.pdf", "foto.JPG", "datos.csv", "app.tsx", "notas.md", "x.zip", "raro.xyz"].map(file_kind),
            [FileKind::Pdf, FileKind::Image, FileKind::Sheet, FileKind::Code, FileKind::Text, FileKind::Archive, FileKind::Other]);
        assert_eq!(["informe.md", "landing.HTML", "logo.svg", "datos.json", "servidor.log", "CV.pdf", "ventas.csv", "x.docx", "LICENSE"].map(file_kind_label),
            ["Markdown", "Página web", "Imagen SVG", "JSON", "Registro", "PDF", "Hoja de cálculo", "Documento", "Archivo"]);
        assert_eq!([830, 2048, 12_345, 3_565_158, 52_428_800, 5 << 30, 10_239, 1 << 60].map(format_bytes),
            ["830 B", "2 KB", "12 KB", "3,4 MB", "50 MB", "5 GB", "10 KB", "1048576 TB"]);
        let cwd = "/home/ana/proyecto";
        for (path, label) in [("/home/ana/proyecto/output/pdf/CV.pdf", "output/pdf"), ("/home/ana/proyecto/CV.pdf", "proyecto"), ("/home/ana/Descargas/CV.pdf", "~/Descargas"),
            ("/tmp/CV.pdf", "/tmp"), ("/CV.pdf", "/")] {
            assert_eq!(folder_label(path, cwd, "/home/ana"), label);
        }
        assert_eq!(base_name("/home/ana/cv/"), "cv");
        let home = r"C:\Users\Mi PC";
        for (path, cwd, label) in [(r"C:\Users\Mi PC\Documents\a.md", r"C:\", r"~\Documents"), (r"c:\users\mi pc\Documents\a.md", r"D:\proyecto", r"~\Documents"),
            (r"C:\Users\Mi PC\a.md", "", "~"), (r"D:\Proyecto\out\a.pdf", r"d:\proyecto", "out"), (r"C:\Users\Mi PC\app\src\a.ts", r"C:\Users\Mi PC\app", "src"),
            (r"E:\Copias\a.zip", r"D:\proyecto", r"E:\Copias")] {
            assert_eq!(folder_label(path, cwd, home), label, "{path}");
        }
    }

    #[test]
    fn the_agents_are_told_how_to_attach_files_in_a_single_shell_safe_line() {
        assert!(!FILE_SHARING_INSTRUCTIONS.contains(['"', '\n', '\r', '\\']));
        assert!(FILE_SHARING_INSTRUCTIONS.contains("absolute local path on a line of its own"));
        assert!(FILE_SHARING_INSTRUCTIONS.contains(PLAN_DIAGRAM_INSTRUCTIONS));
    }

    #[test]
    fn captures_leave_only_their_fingerprint_in_the_chat() {
        let data = format!("/9j/4AAQSkZJRgABAQ{}", "A".repeat(200));
        let image = json!({ "type": "image", "mimeType": "image/jpeg", "data": data });
        let content = json!([{ "type": "text", "text": "Captura 1280×720 de «Tienda»" }, image, { "type": "image", "mimeType": "text/html", "data": "PGI+" }]);
        let artifacts = capture_preview_artifacts(&content);
        assert_eq!(artifacts, [json!({ "id": "capture:8ee76acf-62", "mimeType": "image/jpeg", "kind": "capture", "storage": "local", "provenance": null })]);
        assert_eq!(capture_result(&json!([image])), Some(artifacts), "la misma captura conserva su identificador");
        assert_eq!(capture_result(&json!([{ "type": "text", "text": "Clic hecho." }])), None);
        assert_eq!(capture_result(&Value::Null), None);
    }
}
