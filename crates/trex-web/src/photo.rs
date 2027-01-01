//! Las fotos se reducen en el móvil antes de subirlas, como en el equipo: suben antes y gastan menos contexto.
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Blob, CanvasRenderingContext2d, HtmlCanvasElement, HtmlImageElement, ImageBitmap, Url};

use crate::page;

/// Lado más largo con el que se envía una imagen.
const EDGE: f64 = 1920.;
/// Lo que puede pesar: escrita en base64 queda por debajo de 5 MB, el límite de la API.
const WEIGHT: f64 = 3_700_000.;
const SENDABLE: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

pub fn is_picture(kind: &str) -> bool { matches!(kind.to_ascii_lowercase().as_str(), "image/png" | "image/jpg" | "image/jpeg" | "image/gif" | "image/webp" | "image/heic" | "image/heif") }

/// El tamaño que cabe en `max` sin deformar la imagen ni ampliarla.
fn fit(wide: u32, high: u32, max: f64) -> (u32, u32) {
    let scale = (max / f64::from(wide.max(high).max(1))).min(1.);
    let side = |side: u32| (f64::from(side) * scale).round().max(1.) as u32;
    (side(wide), side(high))
}

/// El nombre con la extensión de lo que de verdad se manda.
pub fn renamed(name: &str, kind: &str) -> String {
    let end = match kind { "image/jpeg" => "jpg", "image/png" => "png", _ => return name.into() };
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    format!("{}.{end}", if stem.is_empty() { "foto" } else { stem })
}

fn canvas(wide: u32, high: u32) -> Option<(HtmlCanvasElement, CanvasRenderingContext2d)> {
    let canvas: HtmlCanvasElement = page::document().create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width(wide);
    canvas.set_height(high);
    let brush = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    Some((canvas, brush))
}

async fn encode(canvas: &HtmlCanvasElement, kind: &str) -> Option<Blob> {
    let (done, blob) = tokio::sync::oneshot::channel();
    let done = Closure::once_into_js(move |blob: Option<Blob>| { let _ = done.send(blob); });
    canvas.to_blob_with_type_and_encoder_options(done.unchecked_ref(), kind, &JsValue::from_f64(0.86)).ok()?;
    blob.await.ok().flatten()
}

async fn reduce(photo: &Blob) -> Option<Blob> {
    let bitmap: ImageBitmap = page::done(page::window().create_image_bitmap_with_blob(photo)).await.ok()?.dyn_into().ok()?;
    let mut size = fit(bitmap.width(), bitmap.height(), EDGE);
    if size.0 == bitmap.width() && photo.size() <= WEIGHT && SENDABLE.contains(&photo.type_().as_str()) { bitmap.close(); return Some(photo.clone()); }
    let mut ready = None;
    for _ in 0..4 {
        let (canvas, brush) = canvas(size.0, size.1)?;
        brush.draw_image_with_image_bitmap_and_dw_and_dh(&bitmap, 0., 0., size.0.into(), size.1.into()).ok()?;
        let mut blob = encode(&canvas, "image/png").await?;
        if blob.size() > WEIGHT { blob = encode(&canvas, "image/jpeg").await?; }
        if blob.size() <= WEIGHT { ready = Some(blob); break; }
        size = fit(size.0, size.1, (f64::from(size.0.max(size.1)) * 0.75).round());
    }
    bitmap.close();
    ready
}

/// El HEIC de algunos iPhone no se abre como mapa de bits, pero una etiqueta `<img>` sí lo entiende.
async fn redraw(photo: &Blob) -> Option<Blob> {
    let url = Url::create_object_url_with_blob(photo).ok()?;
    let drawn = async {
        let image = HtmlImageElement::new().ok()?;
        image.set_src(&url);
        page::done(Ok(image.decode())).await.ok()?;
        let (wide, high) = fit(image.natural_width(), image.natural_height(), EDGE);
        let (canvas, brush) = canvas(wide, high)?;
        brush.draw_image_with_html_image_element_and_dw_and_dh(&image, 0., 0., wide.into(), high.into()).ok()?;
        encode(&canvas, "image/jpeg").await
    }.await;
    let _ = Url::revoke_object_url(&url);
    drawn
}

/// La foto lista para subir. Si el navegador no sabe abrirla, viaja tal cual y el equipo la trata como un archivo.
pub async fn prepare(photo: Blob) -> Blob {
    if let Some(ready) = reduce(&photo).await { return ready; }
    redraw(&photo).await.unwrap_or(photo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_fits_without_growing() {
        assert_eq!([fit(4000, 3000, EDGE), fit(800, 600, EDGE), fit(1, 9000, EDGE), fit(0, 0, EDGE)], [(1920, 1440), (800, 600), (1, 1920), (1, 1)]);
    }

    #[test]
    fn the_name_says_what_is_sent() {
        assert_eq!([renamed("IMG_1.HEIC", "image/jpeg"), renamed("a.b.png", "image/png"), renamed(".heic", "image/jpeg"), renamed("x.webp", "image/webp")], ["IMG_1.jpg", "a.b.png", "foto.jpg", "x.webp"]);
    }
}
