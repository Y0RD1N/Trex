//! Lo que acompaña a un mensaje. Las imágenes se reducen aquí antes de enviarlas, para respetar el límite de los asistentes sin
//! gastar contexto en píxeles que no aprovechan; los demás archivos viajan como rutas.
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use gpui_kit::component::input::{InlineToken, InputContent};
use gpui_kit::{Image, ImageFormat as Drawn, SharedString};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder as _, ImageFormat, ImageReader};
use serde_json::{json, Value};
use trex_engine::chat::references::{base_name, file_reference, image_reference, reference_parts, ReferenceKind, TextPart};
use trex_engine::chat::state::UserItem;

use super::media::{data_url, media_type_of};
use crate::far;

/// Imágenes y archivos por mensaje.
pub const MAX_IMAGES: usize = 10;
pub const MAX_FILES: usize = 10;
/// Lado más largo con el que se envía una imagen y lo que puede ocupar: en base64 queda por debajo de 5 MB.
const EDGE: u32 = 1920;
const BYTES: usize = 3_700_000;

#[derive(Clone)]
pub struct Shot {
    pub id: u64,
    pub name: SharedString,
    /// `None` mientras se prepara.
    pub image: Option<Arc<Image>>,
}

#[derive(Clone)]
pub struct Paper {
    pub id: u64,
    pub name: SharedString,
    pub path: String,
    pub size: Option<u64>,
    /// Va de camino al equipo en el que trabaja el chat.
    pub moving: bool,
}

/// Un mensaje sin enviar.
#[derive(Clone, Default)]
pub struct Draft { pub text: String, pub shots: Vec<Shot>, pub papers: Vec<Paper> }

impl Draft {
    pub fn empty(&self) -> bool { self.text.trim().is_empty() && self.shots.is_empty() && self.papers.is_empty() }
    pub fn preparing(&self) -> bool { self.shots.iter().any(|shot| shot.image.is_none()) || self.papers.iter().any(|paper| paper.moving) }

    pub fn images(&self) -> Vec<Value> { self.shots.iter().filter_map(|shot| shot.image.as_ref()).map(|image| json!({ "mediaType": media_type_of(image.format()), "data": encode(image) })).collect() }
    pub fn previews(&self) -> Vec<String> { self.shots.iter().filter_map(|shot| shot.image.as_ref()).map(|image| format!("data:{};base64,{}", media_type_of(image.format()), encode(image))).collect() }
    /// Las rutas como las conoce el equipo del chat.
    pub fn files(&self) -> Vec<String> { self.papers.iter().map(|paper| far::bare(&paper.path).to_string()).collect() }

    /// Lo que se envió, para cambiarlo. `None` si alguna de sus imágenes ya no está.
    pub fn of(message: &UserItem, text: String, files: Vec<String>, mut next: impl FnMut() -> u64) -> Option<Self> {
        if message.images != message.previews.len() { return None; }
        let shots = message.previews.iter().enumerate().map(|(at, url)| Some(Shot { id: next(), name: format!("Imagen {}", at + 1).into(), image: Some(data_url(url)?) })).collect::<Option<_>>()?;
        let papers = files.into_iter().map(|path| Paper { id: next(), name: base_name(&path).to_string().into(), path, size: None, moving: false }).collect();
        Some(Self { text, shots, papers })
    }
}

fn encode(image: &Image) -> String { base64::engine::general_purpose::STANDARD.encode(image.bytes()) }

/// Las que se ven en el chat; cualquier otro archivo se adjunta por su ruta.
pub fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|end| end.to_str()).is_some_and(|end| ["png", "jpg", "jpeg", "gif", "webp"].contains(&end.to_ascii_lowercase().as_str()))
}

/// Deja una imagen lista para enviar: tal cual si cabe y, si no, reducida y comprimida.
pub fn prepare(bytes: Vec<u8>, name: &str) -> Result<Arc<Image>, String> {
    let unknown = |_| format!("«{name}» no es una imagen que se pueda abrir.");
    let reader = || ImageReader::new(Cursor::new(&bytes)).with_guessed_format();
    let guessed = reader().map_err(|_| format!("«{name}» no es una imagen que se pueda abrir."))?;
    let sendable = match guessed.format() { Some(ImageFormat::Png) => Some(Drawn::Png), Some(ImageFormat::Jpeg) => Some(Drawn::Jpeg), Some(ImageFormat::Gif) => Some(Drawn::Gif), Some(ImageFormat::WebP) => Some(Drawn::Webp), _ => None };
    let mut decoder = guessed.into_decoder().map_err(unknown)?;
    let (width, height) = decoder.dimensions();
    if let Some(format) = sendable.filter(|_| width.max(height) <= EDGE && bytes.len() <= BYTES) {
        // Se abre igual: una imagen dañada no se manda.
        DynamicImage::from_decoder(decoder).map_err(unknown)?;
        return Ok(Arc::new(Image::from_bytes(format, bytes)));
    }
    // Las fotos del móvil dicen aparte hacia dónde van giradas, y al volver a comprimirlas eso se pierde.
    let turn = decoder.orientation().map_err(unknown)?;
    let mut picture = DynamicImage::from_decoder(decoder).map_err(unknown)?;
    picture.apply_orientation(turn);
    let mut edge = width.max(height).min(EDGE);
    for _ in 0..4 {
        let small = if edge < picture.width().max(picture.height()) { picture.resize(edge, edge, FilterType::Triangle) } else { picture.clone() };
        let mut made = Vec::new();
        small.write_to(&mut Cursor::new(&mut made), ImageFormat::Png).map_err(unknown)?;
        if made.len() <= BYTES { return Ok(Arc::new(Image::from_bytes(Drawn::Png, made))); }
        made.clear();
        small.to_rgb8().write_with_encoder(JpegEncoder::new_with_quality(&mut made, 86)).map_err(unknown)?;
        if made.len() <= BYTES { return Ok(Arc::new(Image::from_bytes(Drawn::Jpeg, made))); }
        edge = edge * 3 / 4;
    }
    Err(format!("«{name}» es demasiado grande para enviarla."))
}

/// El texto del compositor con las citas de sus adjuntos como piezas enteras: se borran y se recorren de una vez.
pub fn content(text: &str, shots: usize, papers: usize) -> InputContent {
    let (mut content, mut at) = (InputContent::new(text.to_string()), 0);
    for part in reference_parts(text, Some(shots), Some(papers)) {
        let (piece, token) = match part {
            TextPart::Text(text) => (text, None),
            TextPart::Reference { kind, index, text } => { let id = match kind { ReferenceKind::Image => image_reference(index), ReferenceKind::File => file_reference(index) }; (text.clone(), Some(InlineToken::new(id, text))) }
        };
        let range = at..at + piece.len();
        at = range.end;
        if let Some(token) = token { if let Ok(marked) = content.clone().with_token(range, token) { content = marked; } }
    }
    content
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut made = Vec::new();
        DynamicImage::new_rgb8(width, height).write_to(&mut Cursor::new(&mut made), ImageFormat::Png).unwrap();
        made
    }

    fn size(image: &Image) -> (u32, u32) { let picture = image::load_from_memory(image.bytes()).unwrap(); (picture.width(), picture.height()) }

    #[test]
    fn a_picture_that_fits_goes_as_it_is_and_a_big_one_is_reduced() {
        let small = png(40, 30);
        assert_eq!(prepare(small.clone(), "a").unwrap().bytes(), small);
        assert_eq!(size(&prepare(png(3840, 1000), "b").unwrap()), (1920, 500));
        // Un formato que los asistentes no aceptan cambia de formato aunque quepa.
        let mut bmp = Vec::new();
        DynamicImage::new_rgb8(20, 10).write_to(&mut Cursor::new(&mut bmp), ImageFormat::Bmp).unwrap();
        let sent = prepare(bmp, "c").unwrap();
        assert_eq!((sent.format(), size(&sent)), (Drawn::Png, (20, 10)));
    }

    #[test]
    fn what_is_not_a_picture_says_so() {
        assert!(prepare(b"hola".to_vec(), "nota").unwrap_err().contains("«nota» no es una imagen"));
        assert!(prepare(png(40, 30)[..60].to_vec(), "rota").is_err());
        assert!(is_picture(Path::new("C:/a/Foto.JPG")) && !is_picture(Path::new("C:/a/plano.svg")) && !is_picture(Path::new("png")));
    }

    #[test]
    fn only_the_references_of_what_is_attached_are_pieces() {
        let content = content("Mira [Imagen 1] y [Imagen 2], también [Archivo 1]…", 1, 1);
        assert_eq!(content.tokens().iter().map(|token| (token.range(), token.token().text().to_string())).collect::<Vec<_>>(), [(5..15, "[Imagen 1]".to_string()), (39..50, "[Archivo 1]".to_string())]);
    }

    #[test]
    fn a_message_comes_back_with_what_it_had() {
        let mut id = 0;
        let mut next = || { id += 1; id };
        let sent = |images, previews: &[&str]| UserItem { id: "u".into(), text: String::new(), images, previews: previews.iter().map(|url| url.to_string()).collect(), provider_turn_id: None, from_queue: None, at: None };
        let draft = Draft::of(&sent(1, &["data:image/png;base64,iVBORw0KGgo="]), "Mira".into(), vec!["C:/a/b.txt".into()], &mut next).unwrap();
        assert_eq!((draft.text.as_str(), draft.previews(), draft.files(), draft.papers[0].name.as_ref()), ("Mira", vec!["data:image/png;base64,iVBORw0KGgo=".to_string()], vec!["C:/a/b.txt".to_string()], "b.txt"));
        assert!(!draft.empty() && !draft.preparing());
        assert!(Draft::of(&sent(2, &["data:image/png;base64,iVBORw0KGgo="]), String::new(), vec![], next).is_none(), "falta una imagen");
    }
}
