//! Mensajes de la persona. De `src/chatMessages.ts` y de lo que usa de `src/chatImages.ts`.
//!
//! Un mensaje anterior se vuelve a enviar con sus imágenes y con las opciones del perfil. Reducir y comprimir
//! las imágenes nuevas le toca a quien las lee.
use serde::{Deserialize, Serialize};

use super::format::js_round;
use super::state::{OutgoingImage, UserItem};
use crate::text::is_space;

/// Lado más largo con el que se envía una imagen.
pub const MAX_IMAGE_EDGE: u32 = 1920;
/// Bytes máximos de una imagen ya codificada: en base64 queda por debajo de los 5 MB que admite la API.
pub const MAX_IMAGE_BYTES: usize = 3_700_000;
/// Imágenes por mensaje.
pub const MAX_IMAGES: usize = 10;
/// Tipos que aceptan los asistentes; los demás se convierten antes.
pub const SENDABLE_IMAGES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// Tamaño que cabe en `max` sin deformar la imagen ni ampliarla.
pub fn fit_within(width: u32, height: u32, max: u32) -> (u32, u32) {
    let scale = (f64::from(max) / f64::from(width.max(height).max(1))).min(1.0);
    let fit = |side: u32| js_round(f64::from(side) * scale).max(1.0) as u32;
    (fit(width), fit(height))
}

/// Imagen adjunta a un mensaje: lo que se envía, su nombre y su vista previa (`data:`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatAttachment {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub image: OutgoingImage,
    pub preview: String,
}

/// Las imágenes de un mensaje ya enviado, listas para enviarse otra vez.
pub fn message_attachments(item: &UserItem) -> Result<Vec<ChatAttachment>, String> {
    if item.images != item.previews.len() { return Err("Las imágenes de este mensaje ya no están disponibles.".into()); }
    item.previews.iter().enumerate().map(|(index, preview)| {
        let image = sendable_image(preview).ok_or("No se pudo recuperar una imagen de este mensaje.")?;
        Ok(ChatAttachment { id: format!("{}-image-{index}", item.id), name: format!("Imagen {}", index + 1), image, preview: preview.clone() })
    }).collect()
}

fn sendable_image(preview: &str) -> Option<OutgoingImage> {
    let (media_type, data) = preview.strip_prefix("data:")?.split_once(";base64,")?;
    let base64 = |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '+' | '/' | '=') || is_space(letter);
    (SENDABLE_IMAGES.contains(&media_type) && !data.is_empty() && data.chars().all(base64)).then(|| OutgoingImage { media_type: media_type.into(), data: data.into() })
}

/// Separa los argumentos libres de un perfil respetando comillas, como el backend. La barra invertida solo escapa dentro de
/// comillas dobles: fuera es parte de las rutas de Windows. Nada si una comilla queda abierta.
pub fn split_profile_args(input: &str) -> Option<Vec<String>> {
    let (mut args, mut current) = (Vec::new(), None::<String>);
    let mut letters = input.chars().peekable();
    while let Some(letter) = letters.next() {
        if is_space(letter) { args.extend(current.take()); continue; }
        let arg = current.get_or_insert_default();
        match letter {
            '\'' => loop { match letters.next()? { '\'' => break, inner => arg.push(inner) } },
            '"' => loop {
                match letters.next()? {
                    '"' => break,
                    '\\' => arg.push(letters.next_if(|next| matches!(next, '"' | '\\')).unwrap_or('\\')),
                    inner => arg.push(inner),
                }
            },
            other => arg.push(other),
        }
    }
    args.extend(current);
    Some(args)
}

/// Las opciones del perfil sin las que eligen conversación: la regeneración abre la suya.
pub fn without_conversation_args(args: Option<&str>) -> Result<Option<String>, String> {
    let tokens = split_profile_args(args.unwrap_or("")).ok_or("No se pudieron interpretar las opciones del perfil.")?;
    let (mut kept, mut rest) = (Vec::new(), tokens.into_iter());
    while let Some(token) = rest.next() {
        match token.split('=').next().unwrap_or("") {
            "--resume" | "-r" | "--session-id" | "--resume-session-at" | "--resume-drops-turn" => if !token.contains('=') { rest.next(); },
            "--continue" | "-c" | "--fork-session" => {}
            _ => kept.push(quoted(token)),
        }
    }
    Ok((!kept.is_empty()).then(|| kept.join(" ")))
}

fn quoted(token: String) -> String {
    let plain = !token.is_empty() && !token.contains(|letter| is_space(letter) || matches!(letter, '"' | '\'' | '\\'));
    if plain { token } else { serde_json::Value::String(token).to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(images: usize, previews: &[&str]) -> UserItem {
        UserItem { id: "u1".into(), text: "á\n漢字".into(), images, previews: previews.iter().map(|preview| preview.to_string()).collect(), provider_turn_id: None, from_queue: None, at: None }
    }

    #[test]
    fn sending_again_keeps_the_images_and_rejects_an_incomplete_history() {
        let preview = "data:image/png;base64,AAAA";
        let images = message_attachments(&user(1, &[preview])).unwrap();
        assert_eq!(images, [ChatAttachment { id: "u1-image-0".into(), name: "Imagen 1".into(), image: OutgoingImage { media_type: "image/png".into(), data: "AAAA".into() }, preview: preview.into() }]);
        assert_eq!(serde_json::to_value(&images[0]).unwrap(), serde_json::json!({ "id": "u1-image-0", "name": "Imagen 1", "mediaType": "image/png", "data": "AAAA", "preview": preview }));
        assert_eq!(message_attachments(&user(1, &[])).unwrap_err(), "Las imágenes de este mensaje ya no están disponibles.");
        for lost in ["https://example.com/image.png", "data:image/svg+xml;base64,AAAA", "data:image/png;base64,", "data:image/png;base64,A*", "data:image/png,AAAA"] {
            assert_eq!(message_attachments(&user(1, &[lost])).unwrap_err(), "No se pudo recuperar una imagen de este mensaje.", "{lost}");
        }
    }

    #[test]
    fn regenerating_replaces_the_conversation_without_losing_model_or_paths() {
        let args = without_conversation_args(Some(r#"--resume=old --fork-session --resume-session-at x --session-id abc --continue --model opus --settings "C:\\Mi cuenta\\config.json" --effort high"#)).unwrap().unwrap();
        assert_eq!(args, r#"--model opus --settings "C:\\Mi cuenta\\config.json" --effort high"#);
        assert_eq!(split_profile_args(&args).unwrap(), ["--model", "opus", "--settings", r"C:\Mi cuenta\config.json", "--effort", "high"]);
        assert_eq!((without_conversation_args(Some("--resume old")), without_conversation_args(None)), (Ok(None), Ok(None)));
        assert_eq!(without_conversation_args(Some("--model \"abierto")).unwrap_err(), "No se pudieron interpretar las opciones del perfil.");
        assert_eq!(without_conversation_args(Some("-c '' a=b")).unwrap().as_deref(), Some("\"\" a=b"));
    }

    #[test]
    fn profile_arguments_respect_quotes_and_windows_paths() {
        let split = |input: &str| split_profile_args(input);
        assert_eq!(split(r#"  -m "gpt 5"  --cd C:\dev\app 'a "b" c' x"y z"w "#).unwrap(), ["-m", "gpt 5", "--cd", r"C:\dev\app", "a \"b\" c", "xy zw"]);
        assert_eq!(split(r#""a\"b\\c\d" """#).unwrap(), ["a\"b\\c\\d", ""]);
        assert_eq!((split(""), split("'abierto"), split("\"abierto\\"), split("\"abierto\\\"")), (Some(Vec::new()), None, None, None));
    }

    #[test]
    fn images_shrink_to_the_sending_size_without_being_enlarged() {
        assert_eq!(fit_within(3840, 2160, MAX_IMAGE_EDGE), (1920, 1080));
        assert_eq!(fit_within(1080, 3000, MAX_IMAGE_EDGE), (691, 1920));
        assert_eq!(fit_within(640, 480, MAX_IMAGE_EDGE), (640, 480));
        assert_eq!((fit_within(1000, 10, 100), fit_within(0, 0, 100)), ((100, 1), (1, 1)));
        assert!(MAX_IMAGE_BYTES * 4 / 3 < 5 * 1024 * 1024, "en base64 cabe en el límite de la API");
    }
}
