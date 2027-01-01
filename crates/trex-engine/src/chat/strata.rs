//! Los estratos con los que se reconoce cada carpeta, iguales en la ventana y en el móvil.

/// Tierras: siena, ocre, oliva, pizarra, óxido, hueso, umbra, arcilla y azul de sondeo.
const EARTH: [u32; 9] = [0xb5651d, 0xc9a227, 0x6b7f4e, 0x7c8794, 0x8c3b2a, 0xd8cfb4, 0x4c3d2e, 0xa0764a, 0x5d6f78];

/// Los estratos de una carpeta, de arriba abajo: cuánto ocupa cada uno, sobre 20, y su color. Salen del identificador, así que son
/// siempre los mismos y casi nunca los de otra.
pub fn strata(seed: &str) -> Vec<(u32, u32)> {
    // FNV-1a y xorshift32.
    let mut x = seed.encode_utf16().fold(2166136261u32, |value, unit| (value ^ unit as u32).wrapping_mul(16777619));
    if x == 0 { x = 1; }
    let mut next = || { x ^= x << 13; x ^= x >> 17; x ^= x << 5; x as f64 / 4294967296. };
    let (height, count) = (20i32, 4 + (next() * 2.) as i32);
    let mut left = height;
    (0..count).map(|at| {
        let room = left - 2 * (count - 1 - at);
        let wanted = (height as f64 / count as f64 + (next() - 0.5) * (height as f64 / 4.) + 0.5).floor() as i32;
        let layer = if at == count - 1 { left } else { wanted.min(room).max(2) };
        left -= layer;
        (layer as u32, EARTH[(next() * EARTH.len() as f64) as usize])
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_folder_has_its_own_layers() {
        // Los que ya se veían en la app anterior.
        assert_eq!(strata("p1"), [(7, 0xa0764a), (6, 0x4c3d2e), (5, 0xa0764a), (2, 0xd8cfb4)]);
        assert_eq!(strata("tienda"), [(7, 0xc9a227), (6, 0xb5651d), (5, 0x4c3d2e), (2, 0xa0764a)]);
        assert_eq!(strata("trex-general"), [(2, 0xa0764a), (5, 0xb5651d), (3, 0xb5651d), (4, 0x8c3b2a), (6, 0x4c3d2e)]);
    }
}
