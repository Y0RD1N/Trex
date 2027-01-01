//! Lo que puede haber en una planta: estilos, despachos y cuartitos. De `src/office/rooms.ts`; los nombres y las medidas son los de los
//! dibujos, y una prueba de `building.rs` comprueba que coinciden.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Agent { Claude, Codex, Trex, Agy }

impl Agent {
    pub const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Trex, Self::Agy];

    /// Cómo lo llaman los dibujos.
    pub fn id(self) -> &'static str { match self { Self::Claude => "claude", Self::Codex => "codex", Self::Trex => "trex", Self::Agy => "agy" } }

    /// Despachos distintos que tiene en cada estilo.
    pub fn looks(self) -> usize { if self == Self::Claude { 4 } else { 3 } }
}

/// El último es el de la planta baja; los demás se reparten entre los proyectos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Style(pub usize);

pub const COUNT: usize = 9;
pub const GENERAL: Style = Style(COUNT);

type Nook = (&'static str, i32);
struct Kind { name: &'static str, nooks: [Nook; 4], play: &'static str, sign: u32 }

/// Nombre, cuartitos propios con su ancho, sala de recreo para las plantas con mucho sitio y color de la placa.
const KINDS: [Kind; COUNT] = [
    Kind { name: "ladrillo", nooks: [("nursery", 44), ("tank", 70), ("board", 40), ("seedlings", 38)], play: "arcade", sign: 0x2c6d5f },
    Kind { name: "madera", nooks: [("coffee", 46), ("ladder", 38), ("booth", 30), ("copies", 33)], play: "greenhouse", sign: 0x6b2f35 },
    Kind { name: "vineta", nooks: [("reading", 46), ("drawing", 37), ("photos", 33), ("figures", 41)], play: "cinema", sign: 0x8a4f86 },
    Kind { name: "costa", nooks: [("aquarium", 44), ("surf", 36), ("juice", 46), ("hammock", 44)], play: "pool", sign: 0x2a6f86 },
    Kind { name: "metro", nooks: [("studio", 48), ("vending", 35), ("train", 45), ("gate", 37)], play: "laundry", sign: 0x8a5f0c },
    Kind { name: "nieve", nooks: [("stove", 42), ("skis", 36), ("cablecar", 48), ("cocoa", 40)], play: "karaoke", sign: 0x4c6794 },
    Kind { name: "espacio", nooks: [("porthole", 46), ("bunks", 38), ("hydro", 42), ("airlock", 40)], play: "robots", sign: 0x33386f },
    Kind { name: "circo", nooks: [("popcorn", 38), ("cannon", 44), ("trapeze", 40), ("mirrors", 38)], play: "bowling", sign: 0xb12b36 },
    Kind { name: "papel", nooks: [("tatami", 46), ("bonsai", 36), ("sand", 44), ("ramen", 46)], play: "golf", sign: 0x4c5a33 },
];

impl Style {
    pub fn all() -> impl Iterator<Item = Self> { (0..COUNT).map(Self) }
    pub fn name(self) -> &'static str { KINDS.get(self.0).map_or("general", |kind| kind.name) }
    pub fn sign(self) -> u32 { KINDS.get(self.0).map_or(0x8a5a38, |kind| kind.sign) }
    pub fn nooks(self) -> &'static [Nook] { KINDS.get(self.0).map_or(&[], |kind| &kind.nooks) }
    pub fn play(self) -> &'static str { KINDS.get(self.0).map_or("", |kind| kind.play) }

    /// El que le toca a un nombre: siempre el mismo, aunque cambie el orden de los proyectos.
    pub fn of(name: &str) -> Self {
        // Elegida para que los primeros proyectos se vean como en el diseño aprobado y los demás se repartan bien.
        let hash = name.encode_utf16().fold(30528u32, |hash, unit| (hash ^ u32::from(unit)).wrapping_mul(16_777_619));
        Self((hash ^ (hash >> 13)) as usize % COUNT)
    }
}

/// Ancho mínimo de una sala y cuánto puede crecer para que la planta encaje.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size { pub w: i32, pub grow: i32 }
pub const OFFICE: Size = Size { w: 78, grow: 12 };
/// Chats de dos asistentes: trabajan juntos en una sala más ancha.
pub const MEETING: Size = Size { w: 113, grow: 0 };
pub const FREE: Size = Size { w: 58, grow: 18 };
pub const MAIL: Size = Size { w: 83, grow: 21 };
/// La sala de espera de la planta baja, cuando General no está a la vista.
pub const LOUNGE: Size = Size { w: 58, grow: 18 };
pub const NOOK_GROW: i32 = 14;
pub const LEISURE_W: i32 = 113;

/// Los despachos de Codex que tienen un armario de servidores junto a la mesa.
pub const RACKS: [&str; 6] = ["codex0-ladrillo", "codex2-madera", "codex1-vineta", "codex2-costa", "codex1-metro", "codex0-general"];
