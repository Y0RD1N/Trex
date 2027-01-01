//! La hora del equipo, llevada a la luz y al cielo de la oficina. De `src/office/daylight.ts`.
use super::building::WIDTH;
use super::stage::Area;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Light { Morning, Day, Evening, Night }

impl Light {
    pub const ALL: [Self; 4] = [Self::Morning, Self::Day, Self::Evening, Self::Night];
    pub fn id(self) -> &'static str { match self { Self::Morning => "morning", Self::Day => "day", Self::Evening => "evening", Self::Night => "night" } }
    pub fn read(id: &str) -> Option<Self> { Self::ALL.into_iter().find(|light| light.id() == id) }
    /// La hora que la representa cuando se elige a mano.
    fn typical(self) -> f64 { match self { Self::Morning => 8., Self::Day => 12., Self::Evening => 18.5, Self::Night => 22. } }

    pub fn at(hour: f64) -> Self {
        if !(DAWN..DUSK).contains(&hour) { Self::Night } else if hour < 10. { Self::Morning } else if hour < 17. { Self::Day } else { Self::Evening }
    }
}

/// Lo que cambia en el cielo sin cambiar de luz. De 0 a 1: cuántas estrellas han salido y cuánta ciudad duerme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky { pub disc: (i32, i32), pub stars: f64, pub asleep: f64 }

const DAWN: f64 = 6.;
const DUSK: f64 = 20.;
/// Lado del dibujo del sol y de la luna.
pub const DISC: i32 = 43;

/// Si la luz elegida es la que toca ahora, el cielo sigue el reloj; si no, se queda en su hora típica.
pub fn sky_hour(light: Light, now: f64) -> f64 { if Light::at(now) == light { now } else { light.typical() } }

/// Une con tramos rectos los puntos (entrada, valor), en orden.
fn along(at: f64, points: &[(f64, f64)]) -> f64 {
    match points.iter().position(|(start, _)| at < *start) {
        None => points[points.len() - 1].1,
        Some(0) => points[0].1,
        Some(next) => { let ((from, low), (to, high)) = (points[next - 1], points[next]); low + (high - low) * (at - from) / (to - from) }
    }
}

/// El sol cruza el cielo de seis de la mañana a ocho de la tarde y la luna, el resto. Suben por la izquierda desde detrás de la ciudad,
/// pasan sobre la azotea (el edificio nunca los tapa) y bajan por la derecha. La esquina de los botones la cruzan deprisa.
fn disc_at(hour: f64, world: Area, street: i32) -> (i32, i32) {
    let way = if (DAWN..DUSK).contains(&hour) { (hour - DAWN) / (DUSK - DAWN) } else { (hour - DUSK + 24.) % 24. / (24. - DUSK + DAWN) };
    let top = (world.y - 50).max(4);
    let low = (world.y + street - 145).max(top);
    let (side, end) = (world.x - DISC, world.w - DISC);
    if side <= 0 { return ((f64::from(end) * way).round() as i32, top); }
    let (side, start, end) = (f64::from(side), f64::from(world.x), f64::from(end));
    let wide = f64::from(WIDTH);
    let x = along(way, &[(0., 0.), (0.28, side), (0.62, start + wide * 0.55), (0.67, start + wide), (1., end)]);
    // Cuánto le falta para llegar al edificio: 1 en el borde de la vista, 0 al tocarlo.
    let gap = (if way < 0.5 { side - x } else { x - start - wide }).max(0.) / side;
    (x.round() as i32, (f64::from(top) + f64::from(low - top) * gap.min(1.).powf(0.8)).round() as i32)
}

/// De veinte en veinte: el fondo no se repinta por una estrella. Tras la medianoche se sigue contando desde 24.
fn share(hour: f64, points: &[(f64, f64)]) -> f64 { (along(if hour < 12. { hour + 24. } else { hour }, points) * 20.).round() / 20. }

pub fn sky_at(hour: f64, world: Area, street: i32) -> Sky {
    Sky { disc: disc_at(hour, world, street), stars: share(hour, &[(19., 0.), (21., 1.), (28.5, 1.), (30., 0.2), (30., 0.)]), asleep: share(hour, &[(22., 0.), (25.5, 1.), (28.5, 1.), (30., 0.5), (30., 0.)]) }
}
