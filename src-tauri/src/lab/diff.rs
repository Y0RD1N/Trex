//! Comparación visual de dos capturas: cuánto cambió, dónde, y una imagen que lo señala.
use super::*;
use base64::Engine;
use image::{Rgb, RgbImage};

const TILE: u32 = 16;
/// Diferencia por canal que ya se nota. Por debajo suele ser suavizado de texto.
const NOTICE: u8 = 24;
fn decode(data: &str) -> Result<RgbImage, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| "Captura no válida.")?;
    Ok(image::load_from_memory(&bytes)
        .map_err(|_| "Captura no válida.")?
        .to_rgb8())
}
pub fn compare(before: &str, after: &str) -> Result<Value, String> {
    let (a, b) = (decode(before)?, decode(after)?);
    let (width, height) = (a.width().min(b.width()), a.height().min(b.height()));
    let note = (a.dimensions() != b.dimensions()).then(|| {
        format!(
            "Las capturas miden distinto ({} × {} y {} × {}). Se compara la parte común.",
            a.width(), a.height(), b.width(), b.height()
        )
    });
    let (columns, rows) = (width.div_ceil(TILE), height.div_ceil(TILE));
    let mut tiles = vec![0u32; (columns * rows) as usize];
    let mut changed = 0u64;
    let mut picture = b.clone();
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let differs = x < width
            && y < height
            && a.get_pixel(x, y).0.iter().zip(pixel.0).any(|(p, q)| p.abs_diff(q) > NOTICE);
        if differs {
            changed += 1;
            tiles[(y / TILE * columns + x / TILE) as usize] += 1;
        } else {
            // Lo que no cambió queda atenuado para que destaque el resto.
            for c in &mut pixel.0 {
                *c = 160 + *c / 4;
            }
        }
    }
    let mut boxes = regions(&mut tiles, columns, rows);
    for b in &mut boxes {
        b[2] = b[2].min(width - b[0]);
        b[3] = b[3].min(height - b[1]);
    }
    boxes.sort_by_key(|b| std::cmp::Reverse(u64::from(b[2]) * u64::from(b[3])));
    boxes.truncate(8);
    for b in &boxes {
        outline(&mut picture, *b);
    }
    let edge = picture.width().max(picture.height());
    if edge > 1600 {
        let scale = |n: u32| (u64::from(n) * 1600 / u64::from(edge)).max(1) as u32;
        picture = image::imageops::thumbnail(&picture, scale(b.width()), scale(b.height()));
    }
    let mut png = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    let total = u64::from(width) * u64::from(height);
    Ok(json!({"percent":changed as f64 * 100. / total.max(1) as f64,"boxes":boxes,"note":note,
        "image":{"data":base64::engine::general_purpose::STANDARD.encode(png.into_inner()),"mimeType":"image/png"}}))
}
/// Junta las casillas con cambios que se tocan en rectángulos `[x, y, ancho, alto]`.
fn regions(tiles: &mut [u32], columns: u32, rows: u32) -> Vec<[u32; 4]> {
    let mut boxes = vec![];
    for start in 0..tiles.len() {
        if tiles[start] == 0 {
            continue;
        }
        tiles[start] = 0;
        let mut stack = vec![(start as u32 % columns, start as u32 / columns)];
        let (mut left, mut top) = stack[0];
        let (mut right, mut bottom) = (left, top);
        while let Some((x, y)) = stack.pop() {
            (left, right) = (left.min(x), right.max(x));
            (top, bottom) = (top.min(y), bottom.max(y));
            for ny in y.saturating_sub(1)..=(y + 1).min(rows - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(columns - 1) {
                    let i = (ny * columns + nx) as usize;
                    if tiles[i] > 0 {
                        tiles[i] = 0;
                        stack.push((nx, ny));
                    }
                }
            }
        }
        boxes.push([left * TILE, top * TILE, (right - left + 1) * TILE, (bottom - top + 1) * TILE]);
    }
    boxes
}
fn outline(picture: &mut RgbImage, [x, y, width, height]: [u32; 4]) {
    let ink = Rgb([224, 32, 140]);
    for t in 0..2 {
        for px in x..x + width {
            for py in [y + t, (y + height).saturating_sub(1 + t)] {
                if px < picture.width() && py < picture.height() {
                    picture.put_pixel(px, py, ink);
                }
            }
        }
        for py in y..y + height {
            for px in [x + t, (x + width).saturating_sub(1 + t)] {
                if px < picture.width() && py < picture.height() {
                    picture.put_pixel(px, py, ink);
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn png(edit: impl Fn(&mut RgbImage)) -> String {
        let mut picture = RgbImage::from_pixel(200, 120, Rgb([250, 250, 250]));
        edit(&mut picture);
        let mut out = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    }
    #[test]
    fn finds_separate_changes_and_ignores_antialiasing() {
        let before = png(|_| {});
        let same = compare(&before, &png(|p| p.put_pixel(4, 4, Rgb([240, 240, 240])))).unwrap();
        assert_eq!((same["percent"].as_f64(), same["boxes"].as_array().unwrap().len()), (Some(0.), 0));
        let after = png(|p| {
            for i in 0..10 {
                p.put_pixel(20 + i, 20, Rgb([0, 0, 0]));
                p.put_pixel(199, 110 + i, Rgb([0, 0, 0]));
            }
        });
        let diff = compare(&before, &after).unwrap();
        assert_eq!(diff["boxes"], json!([[16, 16, 16, 16], [192, 96, 8, 24]]));
        assert!((diff["percent"].as_f64().unwrap() - 20. * 100. / 24000.).abs() < 1e-9);
        assert!(diff["image"]["data"].as_str().unwrap().starts_with("iVBOR"));
        assert!(compare("no", &before).is_err());
    }
}
