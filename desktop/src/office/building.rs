//! El campus de la oficina, con dos edificios unidos por un puente de cristal: la casa, donde descansan los asistentes (una planta
//! para cada uno), y Trex, donde trabajan (una planta por cada proyecto a la vista en la barra lateral y un despacho por chat).
//! Todo se mide en píxeles del dibujo: la columna 0 es el muro izquierdo de la casa y la fila 0, lo más alto que llega un edificio.
//! De `src/office/building.ts`.
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};

use super::rooms::{self, Agent, Size, Style, FREE, GENERAL, LEISURE_W, LOUNGE, MAIL, MEETING, NOOK_GROW, OFFICE};
use super::stage::Area;

/// Qué hace un chat: trabaja, te necesita, ha terminado y no lo has visto, está en espera o su proceso se cerró.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mood { Work, Ask, Done, Idle, Off }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wants { Permission, Question, Plan }

/// Lo que un chat espera de la persona.
#[derive(Debug, Clone, PartialEq)]
pub struct Need {
    pub kind: Wants,
    /// La petición, para responderla; `None` si solo se puede ver en el chat.
    pub item: Option<String>,
    pub label: String,
    /// Todo lo que pide, sin recortar. Sin esto no se puede responder desde aquí.
    pub full: Option<String>,
    /// Es un comando: se lee entero de un vistazo.
    pub command: bool,
    /// Para qué lo pide, si el asistente lo dijo.
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chat {
    pub id: String,
    pub project: String,
    pub agent: Agent,
    pub title: String,
    /// Nombre del perfil: «Claude Code», «Codex trabajo»…
    pub profile: String,
    pub mood: Mood,
    /// Qué hace ahora («Editando App.tsx»).
    pub activity: Option<String>,
    pub need: Option<Need>,
    /// Hechas y en total.
    pub tasks: (usize, usize),
    pub updated_at: u64,
    /// Subagentes trabajando ahora mismo: sus crías.
    pub babies: Vec<String>,
    /// El otro asistente, si el chat es de dos.
    pub partner: Option<Agent>,
}

impl Chat {
    /// Trabaja, te necesita o acaba de terminar: está en su despacho y no en casa.
    pub fn awake(&self) -> bool { matches!(self.mood, Mood::Work | Mood::Ask | Mood::Done) }
    fn size(&self) -> Size { if self.partner.is_some() { MEETING } else { OFFICE } }
}

/// `general` es el espacio de los chats fuera de los proyectos: vive en la planta baja.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project { pub id: String, pub name: String, pub general: bool }

/// `Office` y `Meeting` son despachos con chat; `Nook`, los cuartitos sin dueño; `Den`, el rincón de un asistente en la casa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomKind { Office, Meeting, Free, Nook, Mail, Lounge, Lobby, Servers, Garage, Den, Canteen }

#[derive(Debug, Clone, PartialEq)]
pub struct Room {
    pub key: String,
    pub kind: RoomKind,
    /// Dibujo de la sala; `None` si ya viene en el del edificio.
    pub art: Option<String>,
    pub area: Area,
    /// Planta contada desde la calle: la baja es la 0 y el sótano, la -1.
    pub level: i32,
    /// Quién trabaja o vive aquí.
    pub agent: Option<Agent>,
    pub chat: Option<String>,
    pub project: Option<String>,
}

/// Una planta de Trex con proyecto. `area` es su interior.
#[derive(Debug, Clone, PartialEq)]
pub struct Floor {
    /// Sale del proyecto y no de la altura: sigue siendo la misma aunque se añada otra debajo.
    pub key: String,
    pub level: i32,
    pub area: Area,
    pub style: Style,
    pub project: Option<Project>,
    /// Solo la primera planta de cada proyecto lleva su nombre.
    pub sign: Option<String>,
    /// Tabiques entre sus salas.
    pub walls: Vec<i32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Building {
    pub rooms: Vec<Room>,
    /// De arriba abajo; la última es la baja, donde vive General.
    pub floors: Vec<Floor>,
    /// Fila de la acera.
    pub street: i32,
    /// La última planta es un ático: a su derecha queda una terraza.
    pub attic: bool,
}

impl Building {
    pub fn room(&self, key: &str) -> Option<&Room> { self.rooms.iter().find(|room| room.key == key) }
    pub fn floor(&self, key: &str) -> Option<&Floor> { self.floors.iter().find(|floor| floor.key == key) }
    /// Una sala o una planta, por su clave.
    pub fn place(&self, key: &str) -> Option<Area> { self.room(key).map(|room| room.area).or_else(|| self.floor(key).map(|floor| floor.area)) }
}

pub const WALL: i32 = 5;
pub const PARTITION: i32 = 3;
pub const SLAB: i32 = 8;
pub const ROOM_H: i32 = 54;
pub const GROUND_H: i32 = 64;
/// La casa, el hueco entre los dos edificios y Trex, de izquierda a derecha.
pub const HOUSE_W: i32 = 188;
pub const HQ_X: i32 = 236;
pub const HQ_W: i32 = 448;
pub const WIDTH: i32 = HQ_X + HQ_W;
pub const SHAFT_X: i32 = 241;
pub const SHAFT_W: i32 = 26;
/// Interior de una planta de Trex, y lo que mide un ático.
pub const INSIDE_X: i32 = 268;
pub const INSIDE_W: i32 = 411;
pub const ATTIC_W: i32 = 244;
/// Alto de la casa, con su cúpula.
const HOUSE_H: i32 = 288;
const PITCH: i32 = ROOM_H + SLAB;
const LOBBY_W: i32 = 226;
const SERVERS_W: i32 = 113;
/// El garaje llega hasta el muro derecho: su puerta da al túnel por el que sale la furgoneta.
const GARAGE_X: i32 = 500;
/// Despachos de una planta antes de que los chats en reposo dejen sitio a los cuartitos.
const ROOMY: usize = 3;
/// En lo alto, uno menos: así cabe en un ático y queda terraza.
const ROOMY_ATTIC: usize = 2;

/// Fila donde empieza cada planta. Los dos edificios comparten alturas: por eso el puente es recto.
pub fn top_of(level: i32, street: i32) -> i32 {
    match level { 1.. => street - GROUND_H - level * PITCH, 0 => street - GROUND_H, _ => street + SLAB }
}
/// Fila por la que se anda en cada planta.
pub fn feet_of(level: i32, street: i32) -> i32 { top_of(level, street) + if level == 0 { GROUND_H } else { ROOM_H } - 3 }

// ------------------------------------------------------------------ qué salas caben en una planta

type Nook = (&'static str, i32);
/// Lo que puede llevar una planta además de despachos: sus cuartitos y su sala de recreo.
struct Fun { nooks: Vec<Nook>, play: &'static str }

impl Fun {
    fn of(style: Style) -> Self { Self { nooks: style.nooks().to_vec(), play: style.play() } }

    /// Lo de otros estilos, una cosa de cada uno: para la segunda planta de un estilo que ya gastó lo suyo.
    fn medley(style: Style, round: usize) -> Self {
        let others: Vec<Style> = Style::all().filter(|other| *other != style).collect();
        let other = |index: usize| others[(index + round * 4) % others.len()];
        Self { nooks: (0..4).map(|index| { let nooks = other(index).nooks(); nooks[(index + round) % nooks.len()] }).collect(), play: other(4).play() }
    }
}

#[derive(Debug, Clone)]
struct Piece { kind: RoomKind, art: String, min: i32, grow: i32, chat: Option<(String, Agent)> }

impl Piece {
    fn new(kind: RoomKind, art: impl Into<String>, size: Size) -> Self { Self { kind, art: art.into(), min: size.w, grow: size.grow, chat: None } }
    fn office(chat: &Chat, art: String) -> Self {
        Self { chat: Some((chat.id.clone(), chat.agent)), ..Self::new(if chat.partner.is_some() { RoomKind::Meeting } else { RoomKind::Office }, art, chat.size()) }
    }
}

/// ¿Caben estos despachos en una planta?
fn fits<'a>(chats: impl Iterator<Item = &'a Chat>) -> bool { chats.map(|chat| chat.size().w + PARTITION).sum::<i32>() - PARTITION <= INSIDE_W }

/// Completa una planta con cuartitos hasta que no sobre ni un píxel: los del estilo del proyecto primero, su sala de recreo si queda
/// mucho sitio y, en último caso, alguno de otro estilo. `None` si no hay manera.
fn furnish(width: i32, offices: &[Piece], style: Style, free: bool, used: &HashSet<String>, mine: &Fun) -> Option<Vec<Piece>> {
    let nook = |(name, min): &Nook| Piece::new(RoomKind::Nook, *name, Size { w: *min, grow: NOOK_GROW });
    let taken: HashSet<&str> = mine.nooks.iter().map(|(name, _)| *name).collect();
    let mut pool = Vec::new();
    if free { pool.push(Piece::new(RoomKind::Free, format!("free-{}", style.name()), FREE)); }
    if !used.contains(mine.play) { pool.push(Piece::new(RoomKind::Nook, mine.play, Size { w: LEISURE_W, grow: 0 })); }
    pool.push(Piece::new(RoomKind::Nook, format!("meeting-{}", style.name()), Size { w: MEETING.w, grow: 0 }));
    pool.extend(mine.nooks.iter().filter(|(name, _)| !used.contains(*name)).map(nook));
    let others: Vec<Piece> = Style::all().filter(|other| *other != style).flat_map(Style::nooks_of).filter(|(name, _)| !taken.contains(name) && !used.contains(*name)).map(|found| nook(&found)).collect();
    let (base, grown) = offices.iter().fold((0, 0), |(min, grow), piece| (min + piece.min, grow + piece.grow));
    let met = offices.iter().any(|piece| piece.kind == RoomKind::Meeting);
    for borrowed in [0, 2, 4] {
        let pool: Vec<&Piece> = pool.iter().chain(others.iter().take(borrowed)).collect();
        let (mut best, mut score) = (0u32, -1);
        for mask in 0..1u32 << pool.len() {
            let (mut count, mut min, mut max, mut points) = (offices.len() as i32, base, base + grown, 0);
            // La pecera es otra sala de reuniones: con una por planta basta.
            let (mut tank, mut meeting) = (false, met);
            for (index, piece) in pool.iter().enumerate() {
                if mask >> index & 1 == 0 { continue; }
                count += 1;
                min += piece.min;
                max += piece.min + piece.grow;
                points += if piece.kind == RoomKind::Free { 50 } else if piece.grow > 0 { 10 } else { 7 };
                tank |= piece.art == "tank";
                meeting |= piece.art.starts_with("meeting");
            }
            let gaps = (count - 1) * PARTITION;
            if count > 0 && points > score && min + gaps <= width && max + gaps >= width && !(tank && meeting) { (best, score) = (mask, points); }
        }
        if score >= 0 { return Some(offices.iter().chain(pool.iter().enumerate().filter(|(index, _)| best >> index & 1 == 1).map(|(_, piece)| *piece)).cloned().collect()); }
    }
    None
}

impl Style { fn nooks_of(self) -> impl Iterator<Item = Nook> { self.nooks().iter().copied() } }

/// Alterna despachos y cuartitos, para que ninguna planta sea una fila de puertas iguales.
fn mingle(offices: &[Piece], others: &[Piece]) -> Vec<Piece> {
    let (mut out, mut a, mut b) = (Vec::with_capacity(offices.len() + others.len()), 0, 0);
    while a < offices.len() || b < others.len() {
        if b >= others.len() || a < offices.len() && a * others.len() <= b * offices.len() { out.push(offices[a].clone()); a += 1; } else { out.push(others[b].clone()); b += 1; }
    }
    out
}

/// Reparte los chats de un proyecto en plantas. Quien está despierto siempre tiene despacho; los demás, mientras quede sitio para los cuartitos.
fn allot<'a>(chats: &[&'a Chat], roomy: usize) -> Vec<Vec<&'a Chat>> {
    let mut floors: Vec<Vec<&Chat>> = vec![Vec::new()];
    for &chat in chats.iter().filter(|chat| chat.awake()) {
        let last = floors.last_mut().expect("siempre hay una planta");
        if fits(last.iter().copied().chain([chat])) { last.push(chat); } else { floors.push(vec![chat]); }
    }
    let mut resting: Vec<&Chat> = chats.iter().copied().filter(|chat| !chat.awake()).collect();
    resting.sort_by_key(|chat| Reverse(chat.updated_at));
    for chat in resting {
        if let Some(floor) = floors.iter_mut().find(|floor| floor.len() < roomy && fits(floor.iter().copied().chain([chat]))) { floor.push(chat); }
    }
    let order = |chat: &&Chat| chats.iter().position(|other| other.id == chat.id);
    for floor in &mut floors { floor.sort_by_key(order); }
    floors
}

/// Qué despacho lleva cada chat: el que le toca por orden de llegada, salvo que esté cogido. Si un asistente tiene más chats que
/// despachos distintos, sigue con los de otro estilo.
struct Decorator<'a> { chats: &'a [&'a Chat], style: Style, taken: HashSet<String> }

impl<'a> Decorator<'a> {
    fn new(chats: &'a [&'a Chat], style: Style) -> Self { Self { chats, style, taken: HashSet::new() } }

    fn name(&mut self, chat: &Chat) -> String {
        if chat.partner.is_some() { return format!("meeting-{}", self.style.name()); }
        let (agent, count) = (chat.agent, chat.agent.looks());
        let first = self.chats.iter().filter(|other| other.agent == agent && other.partner.is_none()).position(|other| other.id == chat.id).unwrap_or(0);
        let named = |style: Style, index: usize| format!("{}{}-{}", agent.id(), (first + index) % count, style.name());
        let name = [self.style].into_iter().chain(Style::all().filter(|other| *other != self.style)).flat_map(|style| (0..count).map(move |index| (style, index)))
            .map(|(style, index)| named(style, index)).find(|name| !self.taken.contains(name)).unwrap_or_else(|| named(self.style, 0));
        self.taken.insert(name.clone());
        name
    }
}

/// Cada proyecto conserva su estilo: enseñar u ocultar uno no cambia de aspecto a los demás. Si a dos les toca el mismo, el segundo toma
/// uno que nadie más quiera. Con más proyectos que estilos se empieza otra vuelta, sin repetir el de la planta de al lado.
fn dress(projects: &[&Project]) -> HashMap<String, Style> {
    let mut styles: HashMap<String, Style> = HashMap::new();
    let mut below = None;
    for group in projects.chunks(rooms::COUNT) {
        let mut free: HashSet<Style> = Style::all().collect();
        let mut take = |project: &Project, not: Option<Style>, styles: &mut HashMap<String, Style>, only_first: bool| {
            let first = Style::of(&project.name);
            if only_first && !free.contains(&first) { return; }
            let Some(style) = (0..rooms::COUNT).map(|step| Style((first.0 + step) % rooms::COUNT)).find(|style| free.contains(style) && Some(*style) != not) else { return };
            free.remove(&style);
            styles.insert(project.id.clone(), style);
        };
        take(group[0], below, &mut styles, false);
        for only_first in [true, false] { for project in group { if !styles.contains_key(&project.id) { take(project, None, &mut styles, only_first); } } }
        below = group.last().and_then(|project| styles.get(&project.id).copied());
    }
    styles
}

/// Coloca las salas de izquierda a derecha y reparte entre ellas los píxeles que sobran. Devuelve sus tabiques.
fn lay(rooms: &mut Vec<Room>, pieces: &[Piece], key: &str, level: i32, project: Option<&str>, place: Area) -> Vec<i32> {
    let mut spare = place.w - pieces.iter().map(|piece| piece.min).sum::<i32>() - (pieces.len() as i32 - 1) * PARTITION;
    let mut grown = vec![0; pieces.len()];
    while spare > 0 {
        let before = spare;
        for (piece, grown) in pieces.iter().zip(&mut grown) { if spare > 0 && *grown < piece.grow { *grown += 1; spare -= 1; } }
        if spare == before { break; }
    }
    let mut x = place.x;
    let mut walls: Vec<i32> = pieces.iter().zip(grown).map(|(piece, grown)| {
        let w = piece.min + grown;
        let name = match (&piece.chat, piece.kind) { (Some((id, _)), _) => id.clone(), (_, RoomKind::Mail) => "mail".into(), _ => format!("{}@{key}", piece.art) };
        rooms.push(Room { key: name, kind: piece.kind, art: Some(piece.art.clone()), area: Area { x, w, ..place }, level,
            agent: piece.chat.as_ref().map(|(_, agent)| *agent), chat: piece.chat.as_ref().map(|(id, _)| id.clone()), project: project.map(String::from) });
        x += w + PARTITION;
        x - PARTITION
    }).collect();
    walls.pop();
    walls
}

/// Levanta los dos edificios. `projects` son los que se ven en la barra lateral y en su orden: cada uno tiene su planta, con chats o sin
/// ellos. El primero queda junto al puente y los demás se apilan encima.
pub fn build(projects: &[Project], chats: &[Chat]) -> Building {
    // `nth` es cuál de las plantas de su proyecto.
    struct Plan<'a> { project: Option<&'a Project>, style: Style, offices: Vec<Piece>, nth: usize }
    let of = |project: &Project| -> Vec<&Chat> { chats.iter().filter(|chat| chat.project == project.id).collect() };
    let general = projects.iter().find(|project| project.general);
    let visible: Vec<&Project> = projects.iter().filter(|project| !project.general).collect();
    // En la planta baja caben dos despachos (o una sala de reuniones); si General tiene más chats despiertos, sube a una planta suya.
    let residents = general.map(of).unwrap_or_default();
    let mut ranked = residents.clone();
    ranked.sort_by_key(|chat| (!chat.awake(), Reverse(chat.updated_at)));
    let below: Vec<&Chat> = if ranked.first().is_some_and(|chat| chat.partner.is_some()) { ranked[..1].to_vec() } else { ranked.iter().copied().filter(|chat| chat.partner.is_none()).take(2).collect() };
    let above: Vec<&Chat> = residents.iter().copied().filter(|chat| chat.awake() && !below.iter().any(|other| other.id == chat.id)).collect();

    let styles = dress(&visible.iter().copied().chain(general.filter(|_| !above.is_empty())).collect::<Vec<_>>());
    let mut plans: Vec<Plan> = Vec::new();
    // Sus chats, por plantas: el estilo y los despachos de cada una.
    let share = |project: &Project, mine: &[&Chat], top: bool| -> Vec<(Style, Vec<Piece>)> {
        let style = styles[&project.id];
        let mut decorator = Decorator::new(mine, style);
        allot(mine, if top { ROOMY_ATTIC } else { ROOMY }).into_iter().map(|group| (style, group.into_iter().map(|chat| Piece::office(chat, decorator.name(chat))).collect())).collect()
    };
    let top = visible.len().saturating_sub(1);
    let own = visible.iter().enumerate().map(|(index, project)| (*project, share(project, &of(project), above.is_empty() && index > 0 && index == top)));
    for (project, floors) in own.chain(general.filter(|_| !above.is_empty()).map(|general| (general, share(general, &above, !visible.is_empty())))) {
        plans.extend(floors.into_iter().enumerate().map(|(nth, (style, offices))| Plan { project: Some(project), style, offices, nth }));
    }
    if plans.is_empty() { plans.push(Plan { project: None, style: Style(0), offices: Vec::new(), nth: 0 }); }

    let street = HOUSE_H.max(GROUND_H + SLAB + plans.len() as i32 * PITCH);
    let (mut rooms, mut floors) = (Vec::new(), Vec::new());
    // Los cuartitos de los estilos a la vista son de sus plantas: nadie se los pide prestados antes.
    let mut used: HashSet<String> = HashSet::new();
    let mut attic = false;
    let mut worn: HashMap<Style, usize> = HashMap::new();
    for (index, plan) in plans.iter().enumerate() {
        let (level, offices) = (index as i32 + 1, &plan.offices);
        let taken: HashSet<String> = used.iter().cloned().chain(plans.iter().filter(|other| other.style != plan.style).flat_map(|other| other.style.nooks_of()).map(|(name, _)| name.to_string())).collect();
        let round = *worn.entry(plan.style).and_modify(|round| *round += 1).or_insert(0);
        let (own, none) = (Fun::of(plan.style), HashSet::new());
        let fill = |width: i32, free: bool| furnish(width, offices, plan.style, free, &taken, &own)
            .or_else(|| (round > 0).then(|| furnish(width, offices, plan.style, free, &none, &Fun::medley(plan.style, round))).flatten());
        // En un ático con dos despachos no cabe además uno libre: el chat nuevo se abre desde la ficha de la planta.
        let small = (index > 0 && index == plans.len() - 1 && offices.len() <= 2).then(|| fill(ATTIC_W, plan.project.is_some() && offices.len() < 2)).flatten();
        let w = if small.is_some() { attic = true; ATTIC_W } else { INSIDE_W };
        let pieces = small.or_else(|| fill(INSIDE_W, plan.project.is_some())).or_else(|| furnish(INSIDE_W, offices, plan.style, plan.project.is_some(), &none, &own)).unwrap_or_else(|| offices.clone());
        used.extend(pieces.iter().filter(|piece| piece.kind == RoomKind::Nook).map(|piece| piece.art.clone()));
        // Los cuartitos empiezan por uno distinto en cada estilo: así los despachos libres no quedan en columna.
        let mut others = pieces[offices.len()..].to_vec();
        let turn = (plan.style.0 * 2 + round) % others.len().max(1);
        others.rotate_left(turn);
        let key = match (plan.project, plan.nth) { (None, _) => "floor-empty".into(), (Some(project), 0) => format!("floor-{}", project.id), (Some(project), nth) => format!("floor-{}-{nth}", project.id) };
        let area = Area { x: INSIDE_X, y: top_of(level, street), w, h: ROOM_H };
        let walls = lay(&mut rooms, &mingle(offices, &others), &key, level, plan.project.map(|project| project.id.as_str()), area);
        floors.insert(0, Floor { key, level, area, style: plan.style, project: plan.project.cloned(), sign: plan.project.filter(|_| plan.nth == 0).map(|project| project.name.clone()), walls });
    }

    // Planta baja: el vestíbulo y, al fondo, General con el correo.
    let (y, start) = (top_of(0, street), INSIDE_X + LOBBY_W + PARTITION);
    let plain = |key: &str, kind: RoomKind, art: Option<&str>, area: Area, level: i32| Room { key: key.into(), kind, art: art.map(String::from), area, level, agent: None, chat: None, project: None };
    rooms.push(plain("lobby", RoomKind::Lobby, Some("lobby"), Area { x: INSIDE_X, y, w: LOBBY_W, h: GROUND_H }, 0));
    let mut decorator = Decorator::new(&residents, GENERAL);
    let mut own: Vec<Piece> = below.iter().map(|chat| Piece::office(chat, decorator.name(chat))).collect();
    if own.len() < 2 {
        let mail = Piece::new(RoomKind::Mail, "mail", MAIL);
        // Con General oculto en la barra, su despacho es una sala de espera.
        let free = if general.is_some() { Piece::new(RoomKind::Free, "free-general", FREE) } else { Piece::new(RoomKind::Lounge, "lounge", LOUNGE) };
        own.push(if own.first().is_some_and(|piece| piece.kind == RoomKind::Office) { mail.clone() } else { free });
        if below.is_empty() { own.push(mail); }
    }
    let area = Area { x: start, y, w: INSIDE_X + INSIDE_W - start, h: GROUND_H };
    let mut walls = vec![start - PARTITION];
    walls.extend(lay(&mut rooms, &own, "floor-ground", 0, general.map(|project| project.id.as_str()), area));
    floors.push(Floor { key: "floor-ground".into(), level: 0, area, style: GENERAL, project: general.cloned(), sign: general.map(|project| project.name.clone()), walls });

    let under = top_of(-1, street);
    rooms.push(plain("servers", RoomKind::Servers, Some("servers"), Area { x: INSIDE_X, y: under, w: SERVERS_W, h: ROOM_H }, -1));
    rooms.push(plain("garage", RoomKind::Garage, None, Area { x: GARAGE_X, y: under, w: INSIDE_X + INSIDE_W - GARAGE_X, h: ROOM_H }, -1));

    // La casa viene dibujada entera: aquí solo se dice dónde está cada rincón.
    let den = |agent: Agent, level: i32, area: Option<Area>| Room { agent: Some(agent), ..plain(&den_of(agent), RoomKind::Den, None, area.unwrap_or(Area { x: WALL, y: top_of(level, street), w: 178, h: ROOM_H }), level) };
    rooms.extend([den(Agent::Agy, 3, Some(Area { x: 0, y: street - HOUSE_H, w: HOUSE_W, h: 92 })), den(Agent::Codex, 2, None), den(Agent::Claude, 1, None),
        plain("canteen", RoomKind::Canteen, None, Area { x: WALL, y, w: 178, h: GROUND_H }, 0), den(Agent::Trex, -1, None)]);
    Building { rooms, floors, street, attic }
}

// ------------------------------------------------------------------ dónde está cada uno

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pose { Work, Ask, Done, Coffee, Sleep, Talk, Walk }

impl Pose {
    pub fn id(self) -> &'static str {
        match self { Self::Work => "work", Self::Ask => "ask", Self::Done => "done", Self::Coffee => "coffee", Self::Sleep => "sleep", Self::Talk => "talk", Self::Walk => "walk" }
    }
}

/// Sitio de un dinosaurio: esquina de su celda de 60 × 48 y hacia dónde mira.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    pub agent: Agent,
    pub x: f32,
    pub y: f32,
    pub flip: bool,
    pub pose: Pose,
    pub room: String,
    pub level: i32,
    /// Cuál de los sitios de la sala ocupa.
    pub seat: usize,
    /// Corre de un lado a otro esta distancia, en vez de quedarse quieto.
    pub lap: Option<f32>,
}

/// Los sitios de todos, por chat y en el orden en que se dibujan.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spots(Vec<(String, Spot)>);

impl Spots {
    pub fn get(&self, id: &str) -> Option<&Spot> { self.0.iter().find(|(known, _)| known == id).map(|(_, spot)| spot) }
    pub fn has(&self, id: &str) -> bool { self.get(id).is_some() }
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Spot)> { self.0.iter().map(|(id, spot)| (id.as_str(), spot)) }
    fn set(&mut self, id: String, spot: Spot) { self.0.push((id, spot)); }
}

/// Altura del sitio y, según lo que hace, a qué distancia de la mesa.
fn desk(agent: Agent, mood: Mood) -> (i32, i32) {
    let (y, at) = match agent { Agent::Claude => (5, [7, -5, -3]), Agent::Codex => (1, [4, 4, 4]), Agent::Trex => (5, [4, 2, 2]), Agent::Agy => (3, [-5, -7, -5]) };
    (at[match mood { Mood::Ask => 1, Mood::Done => 2, _ => 0 }], y)
}

struct Seat { pose: Pose, x: i32, y: i32, lap: Option<f32> }
const fn seat(pose: Pose, x: i32, y: i32) -> Seat { Seat { pose, x, y, lap: None } }

/// Sitios de cada rincón de la casa, por orden de preferencia.
fn den_seats(agent: Agent) -> &'static [Seat] {
    const CLAUDE: [Seat; 2] = [seat(Pose::Coffee, 28, 5), seat(Pose::Coffee, 90, 5)];
    const CODEX: [Seat; 3] = [Seat { pose: Pose::Walk, x: -7, y: 5, lap: Some(42.) }, seat(Pose::Sleep, 79, 1), seat(Pose::Coffee, 111, 5)];
    const TREX: [Seat; 2] = [seat(Pose::Sleep, 2, -2), seat(Pose::Coffee, 64, 5)];
    const AGY: [Seat; 2] = [seat(Pose::Sleep, 42, 27), seat(Pose::Sleep, 100, 38)];
    match agent { Agent::Claude => &CLAUDE, Agent::Codex => &CODEX, Agent::Trex => &TREX, Agent::Agy => &AGY }
}
/// El comedor. De la barra del techo solo se cuelga quien vuela.
const TABLES: [Seat; 3] = [seat(Pose::Coffee, -1, 15), seat(Pose::Sleep, 56, 7), seat(Pose::Coffee, 112, 15)];
const RAIL: Seat = seat(Pose::Sleep, 17, 16);

/// El segundo asistente de un chat de dos se sienta enfrente mientras el chat está despierto.
pub fn partner_id(chat: &str) -> String { format!("{chat}+") }
pub fn den_of(agent: Agent) -> String { format!("den-{}", agent.id()) }

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Placement {
    pub spots: Spots,
    /// Chats que no caben a la vista en cada rincón de la casa.
    pub hidden: HashMap<String, usize>,
}

fn at(room: &Room, agent: Agent, place: &Seat, index: usize) -> Spot {
    Spot { agent, x: (room.area.x + place.x) as f32, y: (room.area.y + place.y) as f32, flip: false, pose: place.pose, room: room.key.clone(), level: room.level, seat: index, lap: place.lap }
}

/// Coloca a todos. Quien está despierto, en su despacho. Los demás, en casa: cada uno en la planta de su asistente, y en el comedor, el
/// último en responder y los que ya no caben en la suya. Quien sigue en la misma sala que `before` no cambia de asiento.
pub fn place_all(building: &Building, chats: &[Chat], before: &Spots) -> Placement {
    let (mut spots, mut hidden) = (Spots::default(), HashMap::new());
    let mut resting: Vec<&Chat> = Vec::new();
    for chat in chats {
        let Some(office) = building.room(&chat.id).filter(|_| chat.awake()) else { resting.push(chat); continue };
        let drop = office.area.h - ROOM_H;
        let pose = match chat.mood { Mood::Ask => Pose::Ask, Mood::Done => Pose::Done, _ => Pose::Work };
        let Some(partner) = chat.partner else {
            let (x, y) = desk(chat.agent, chat.mood);
            spots.set(chat.id.clone(), at(office, chat.agent, &seat(pose, x, y + drop), 0));
            continue;
        };
        let height = |who: Agent| if who == Agent::Agy { 3 } else { 5 } + drop;
        spots.set(chat.id.clone(), at(office, chat.agent, &seat(if pose == Pose::Work { Pose::Talk } else { pose }, if chat.agent == Agent::Agy { -4 } else { -6 }, height(chat.agent)), 0));
        spots.set(partner_id(&chat.id), Spot { flip: true, ..at(office, partner, &seat(Pose::Talk, 54, height(partner)), 0) });
    }

    resting.sort_by(|a, b| (a.mood == Mood::Off).cmp(&(b.mood == Mood::Off)).then(b.updated_at.cmp(&a.updated_at)).then_with(|| a.id.cmp(&b.id)));
    let hangs = |chat: &Chat| chat.agent == Agent::Agy;
    let mut guests: Vec<&Chat> = Vec::new();
    let among = |guests: &[&Chat], chat: &Chat| guests.iter().any(|guest| guest.id == chat.id);
    let invite = |guests: &mut Vec<_>, chat: &'_ _| {
        let chat: &Chat = chat;
        let room = if hangs(chat) { !guests.iter().any(|guest: &&Chat| hangs(guest)) } else { guests.iter().filter(|guest| !hangs(guest)).count() < TABLES.len() };
        chat.mood == Mood::Idle && !among(guests, chat) && room
    };
    if resting.len() > 2 && invite(&mut guests, resting[0]) { guests.push(resting[0]); }
    for chat in &resting {
        let crowd = resting.iter().filter(|other| other.agent == chat.agent && !among(&guests, other)).count();
        if crowd > den_seats(chat.agent).len() && invite(&mut guests, chat) { guests.push(chat); }
    }

    // Sienta a un grupo: primero quien ya tenía asiento ahí, luego el resto en los libres.
    let mut settle = |key: &str, group: Vec<&Chat>, seats: &[Seat], spots: &mut Spots| {
        let Some(room) = building.room(key) else { return };
        let mut free: BTreeSet<usize> = (0..seats.len()).collect();
        let kept: HashMap<&str, usize> = group.iter().filter_map(|chat| { let last = before.get(&chat.id)?; (last.room == room.key && free.remove(&last.seat)).then_some((chat.id.as_str(), last.seat)) }).collect();
        for chat in group {
            let Some(index) = kept.get(chat.id.as_str()).copied().or_else(|| free.pop_first()) else { *hidden.entry(room.key.clone()).or_insert(0) += 1; continue };
            spots.set(chat.id.clone(), at(room, chat.agent, &seats[index], index));
        }
    };
    settle("canteen", guests.iter().copied().filter(|chat| !hangs(chat)).collect(), &TABLES, &mut spots);
    if let Some(canteen) = building.room("canteen") { for chat in guests.iter().filter(|chat| hangs(chat)) { spots.set(chat.id.clone(), at(canteen, chat.agent, &RAIL, TABLES.len())); } }
    for agent in Agent::ALL {
        settle(&den_of(agent), resting.iter().copied().filter(|chat| chat.agent == agent && !among(&guests, chat)).collect(), den_seats(agent), &mut spots);
    }
    Placement { spots, hidden }
}

// ------------------------------------------------------------------ resumen y tareas

/// Una frase con lo que pasa; primero, lo que espera por ti. `chat` es a cuál lleva el botón.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary { pub text: String, pub chat: Option<String>, pub mood: Option<Mood> }

pub fn summarize(chats: &[Chat]) -> Summary {
    let by = |mood: Mood| -> Vec<&Chat> { let mut found: Vec<&Chat> = chats.iter().filter(|chat| chat.mood == mood).collect(); found.sort_by_key(|chat| Reverse(chat.updated_at)); found };
    let (ask, done, work) = (by(Mood::Ask), by(Mood::Done), by(Mood::Work));
    let to = |chat: &Chat, text: String| Summary { text, chat: Some(chat.id.clone()), mood: Some(chat.mood) };
    match ask[..] {
        [] => {}
        [chat] => return to(chat, match chat.need.as_ref().filter(|need| !need.label.is_empty()) { Some(need) => format!("«{}» te necesita: {}", chat.title, need.label), None => format!("«{}» espera tu respuesta.", chat.title) }),
        [first, ..] => return to(first, format!("{} chats esperan tu respuesta.", ask.len())),
    }
    let helpers = match work.iter().map(|chat| chat.babies.len()).sum::<usize>() { 0 => String::new(), 1 => " con un subagente".into(), count => format!(" con {count} subagentes") };
    let working = match work[..] { [] => None, [chat] => Some(format!("«{}» está trabajando{helpers}", chat.title)), _ => Some(format!("{} chats están trabajando{helpers}", work.len())) };
    if let Some(first) = done.first() {
        let ended = if done.len() == 1 { format!("«{}» ha terminado", first.title) } else { format!("{} chats han terminado", done.len()) };
        return to(first, match working { Some(working) => format!("{ended} y {working}."), None => format!("{ended}.") });
    }
    let text = match working { Some(working) => format!("{working}."), None if chats.is_empty() => "La oficina está vacía. Abre un chat para estrenarla.".into(), None => "Todo está en calma: tus asistentes descansan en casa.".into() };
    Summary { text, chat: None, mood: None }
}

/// Tareas hechas, en total y huesos a la vista: los ocho cuando no queda nada pendiente.
pub fn bones(chats: &[Chat]) -> (usize, usize, usize) {
    // Las tareas de un chat en reposo ya no cuentan si las terminó todas.
    let (done, total) = chats.iter().filter(|chat| chat.tasks.1 > 0 && (chat.awake() || chat.tasks.0 < chat.tasks.1)).fold((0, 0), |(done, total), chat| (done + chat.tasks.0, total + chat.tasks.1));
    (done, total, if done == total { 8 } else { (done * 8 / total).min(7) })
}

/// De dormido (0) a en erupción (4), según el plan más gastado.
pub fn lava(percent: Option<f64>) -> usize {
    match percent { None => 0, Some(percent) if percent < 10. => 0, Some(percent) if percent < 40. => 1, Some(percent) if percent < 70. => 2, Some(percent) if percent < 90. => 3, Some(_) => 4 }
}
