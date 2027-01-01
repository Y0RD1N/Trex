//! Lo que se mueve por el campus: dinosaurios que van de casa al despacho y vuelven, crías con encargos, un ascensor para todos y
//! cápsulas entre despachos. No dibuja nada ni conoce el reloj: `step` avanza los segundos que le digan. De `src/office/motion.ts`.
use std::collections::{HashMap, VecDeque};

use super::building::{den_of, feet_of, Building, Room, Spot, HOUSE_W, HQ_X, SHAFT_W, SHAFT_X, SLAB, WIDTH};
use super::rooms::Agent;

/// Un paso del recorrido: andar hasta una x, subir por la escalera de la casa o ir en ascensor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Leg { Walk(f32), Climb(i32), Lift(i32) }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place { pub x: f32, pub level: i32 }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Riding { No, Waiting, Inside }

#[derive(Debug, Clone, PartialEq)]
pub struct Walker {
    pub id: String,
    pub agent: Agent,
    pub baby: bool,
    /// Las crías llevan el encargo a la ida y vuelven con las manos vacías.
    pub loaded: bool,
    /// Centro del cuerpo y fila de los pies.
    pub x: f32,
    pub feet: f32,
    pub level: i32,
    pub flip: bool,
    legs: VecDeque<Leg>,
    pub riding: Riding,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Capsule { id: String, pub points: Vec<(f32, f32)>, done: f32 }

pub struct Lift { pub y: f32, level: i32, pub passenger: Option<String> }

/// `away` es lo que se ha alejado la furgoneta de su plaza; `None` si no está.
#[derive(Default)]
pub struct Van { parked: Option<bool>, pub away: Option<f32> }

const ADULT_SPEED: f32 = 46.;
const BABY_SPEED: f32 = 28.;
const CLIMB_SPEED: f32 = 38.;
const LIFT_SPEED: f32 = 64.;
const CAPSULE_SPEED: f32 = 110.;
const RUN_SPEED: f64 = 24.;
/// La furgoneta arranca despacio y se pierde de vista al fondo del túnel; al volver, frena al llegar.
const VAN_START: f32 = 18.;
const VAN_TOP: f32 = 110.;
const VAN_PICKUP: f32 = 0.8;
const VAN_GONE: f32 = 900.;
const VAN_BACK: f32 = 400.;
const DOOR: f32 = (SHAFT_X + SHAFT_W / 2) as f32;
/// Escalera y barra de bomberos de la casa: se sube por una y se baja por la otra.
const LADDER: f32 = 171.;
const POLE: f32 = 179.;
/// Por dónde se pasa de un edificio a otro: el puente, o la galería de la cueva.
const BRIDGE: i32 = 1;
const TUNNEL: i32 = -1;
/// Las cápsulas bajan pegadas al hueco del ascensor.
const TUBE: f32 = (SHAFT_X + SHAFT_W - 2) as f32;
/// Más gente que esta moviéndose a la vez sería un atasco: el resto aparece ya en su sitio.
const MAX_WALKERS: usize = 8;
const MAX_BABIES: usize = 6;
const MAX_CAPSULES: usize = 8;
/// Centro del cuerpo dentro de la celda de 60 de un adulto y de una cría.
pub const ADULT_CENTER: f32 = 25.;
pub const BABY_CENTER: f32 = 27.;

fn approach(from: f32, to: f32, by: f32) -> f32 { if (to - from).abs() <= by { to } else { from + (to - from).signum() * by } }
fn center_of(spot: &Spot) -> Place { Place { x: spot.x + if spot.flip { 60. - ADULT_CENTER } else { ADULT_CENTER }, level: spot.level } }
/// Está en la casa y no en Trex.
fn home(x: f32) -> bool { x < (HOUSE_W + HQ_X) as f32 / 2. }

/// Camino entre dos puntos del campus.
pub fn route(from: Place, to: Place) -> VecDeque<Leg> {
    let (mut legs, mut level) = (VecDeque::new(), from.level);
    let (start, end) = (home(from.x), home(to.x));
    let mut change = |inside: bool, next: i32| {
        if level == next { return; }
        // A la cueva no llega la barra: solo la escalera.
        legs.push_back(Leg::Walk(if !inside { DOOR } else if next < level && next >= 0 { POLE } else { LADDER }));
        legs.push_back(if inside { Leg::Climb(next) } else { Leg::Lift(next) });
        level = next;
    };
    if start != end { change(start, if from.level == TUNNEL || to.level == TUNNEL { TUNNEL } else { BRIDGE }); }
    change(end, to.level);
    legs.push_back(Leg::Walk(to.x));
    legs
}

/// La sala de la que salió una cría y cuántos encargos lleva.
struct Nest { room: String, turn: usize }

#[derive(Debug, Clone, PartialEq)]
pub struct Baby { pub id: String, pub agent: Agent, pub room: String }

pub struct Traffic {
    pub walkers: Vec<Walker>,
    pub capsules: Vec<Capsule>,
    pub lift: Lift,
    pub van: Van,
    building: Building,
    queue: VecDeque<String>,
    nests: HashMap<String, Nest>,
}

fn doorstep(room: &Room) -> Place { Place { x: middle(room) - 14., level: room.level } }
fn middle(room: &Room) -> f32 { room.area.x as f32 + room.area.w as f32 / 2. }

impl Traffic {
    pub fn new(building: Building) -> Self {
        let y = feet_of(0, building.street) as f32;
        Self { walkers: Vec::new(), capsules: Vec::new(), lift: Lift { y, level: 0, passenger: None }, van: Van::default(), building, queue: VecDeque::new(), nests: HashMap::new() }
    }

    fn feet(&self, level: i32) -> f32 { feet_of(level, self.building.street) as f32 }
    fn walker(&self, id: &str) -> Option<&Walker> { self.walkers.iter().find(|walker| walker.id == id) }
    pub fn walks(&self, id: &str) -> bool { self.walker(id).is_some() }

    /// No se mueve nadie ni nada.
    pub fn still(&self) -> bool {
        self.walkers.is_empty() && self.capsules.is_empty() && self.van.away.is_none_or(|away| away == if self.van.parked == Some(true) { 0. } else { VAN_GONE })
    }

    /// Cambian las plantas o los despachos: cada uno sigue su camino, salvo quien iba o venía de una planta que ahora es otra.
    pub fn rebuild(&mut self, building: Building) {
        let drop = (building.street - self.building.street) as f32;
        let owners = |building: &Building| -> HashMap<i32, Option<String>> { building.floors.iter().map(|floor| (floor.level, floor.project.as_ref().map(|project| project.id.clone()))).collect() };
        let (now, was) = (owners(&building), owners(&self.building));
        let moved = |level: i32| level > 0 && now.get(&level) != was.get(&level);
        self.building = building;
        self.capsules.clear();
        let lost = |walker: &Walker| !home(walker.x) && moved(walker.level) || walker.legs.iter().any(|leg| matches!(leg, Leg::Lift(level) if moved(*level)));
        for id in self.walkers.iter().filter(|walker| lost(walker)).map(|walker| walker.id.clone()).collect::<Vec<_>>() { self.leave_queue(&id); }
        self.walkers.retain(|walker| !lost(walker));
        for walker in &mut self.walkers { walker.feet += drop; }
        self.nests.retain(|id, _| self.walkers.iter().any(|walker| walker.id == *id));
        self.lift.y += drop;
        if moved(self.lift.level) { self.lift = Lift { y: self.feet(0), level: 0, passenger: None }; }
    }

    /// Un dinosaurio cambia de sala andando. Devuelve `false` si hay demasiada gente y debe aparecer ya allí.
    pub fn travel(&mut self, id: &str, from: &Spot, to: &Spot) -> bool {
        let target = center_of(to);
        if let Some(index) = self.walkers.iter().position(|walker| walker.id == id) {
            // A media escalera o dentro del ascensor, termina ese tramo y desde ahí sigue hacia el sitio nuevo.
            let current = &self.walkers[index];
            let busy = current.legs.front().copied().filter(|_| current.riding != Riding::Waiting);
            if let Some(leg @ (Leg::Climb(level) | Leg::Lift(level))) = busy {
                let mut legs = route(Place { x: current.x, level }, target);
                legs.push_front(leg);
                self.walkers[index].legs = legs;
            } else {
                self.leave_queue(id);
                let current = &mut self.walkers[index];
                current.riding = Riding::No;
                current.legs = route(Place { x: current.x, level: current.level }, target);
            }
            return true;
        }
        if self.walkers.iter().filter(|walker| !walker.baby).count() >= MAX_WALKERS { return false; }
        let start = center_of(from);
        self.walkers.push(Walker { id: id.into(), agent: to.agent, baby: false, loaded: false, x: start.x, level: start.level, feet: self.feet(start.level), flip: from.flip, legs: route(start, target), riding: Riding::No });
        true
    }

    /// El segundo asistente de un chat de dos sale de su rincón de la casa.
    pub fn summon(&mut self, id: &str, to: &Spot) -> bool {
        let Some((x, level)) = self.building.room(&den_of(to.agent)).map(|den| (middle(den), den.level)) else { return false };
        self.travel(id, &Spot { x, level, flip: false, ..to.clone() }, to)
    }

    /// Quien ya no tiene sitio (se cerró su chat o ya no cabe a la vista) deja de andar.
    pub fn keep(&mut self, stays: impl Fn(&str) -> bool) {
        for id in self.walkers.iter().filter(|walker| !walker.baby && !stays(&walker.id)).map(|walker| walker.id.clone()).collect::<Vec<_>>() { self.leave_queue(&id); }
        self.walkers.retain(|walker| walker.baby || stays(&walker.id));
    }

    /// Hay cambios por subir (la furgoneta espera en el garaje) o ya no los hay (se los lleva). La primera vez, y con `now`, ya está en su sitio.
    pub fn park(&mut self, parked: Option<bool>, now: bool) {
        let (Some(parked), van) = (parked, &mut self.van) else { return };
        if now || van.parked.is_none() { van.away = parked.then_some(0.); }
        else if parked && van.parked == Some(false) { van.away = Some(van.away.unwrap_or(VAN_BACK).min(VAN_BACK)); }
        van.parked = Some(parked);
    }

    fn move_van(&mut self, seconds: f32) {
        let Some(away) = self.van.away else { return };
        let away = approach(away, if self.van.parked == Some(true) { 0. } else { VAN_GONE }, (VAN_START + away * VAN_PICKUP).min(VAN_TOP) * seconds);
        self.van.away = (away != VAN_GONE).then_some(away);
    }

    /// Las crías de cada despacho. Las que ya no están terminan el paseo y desaparecen.
    pub fn set_babies(&mut self, babies: &[Baby]) {
        let wanted = &babies[..babies.len().min(MAX_BABIES)];
        self.nests.retain(|id, _| wanted.iter().any(|baby| baby.id == *id));
        for baby in wanted {
            let Some(room) = self.building.room(&baby.room).filter(|_| !self.nests.contains_key(&baby.id)) else { continue };
            let Place { x, level } = doorstep(room);
            self.nests.insert(baby.id.clone(), Nest { room: baby.room.clone(), turn: self.nests.len() });
            self.walkers.retain(|walker| walker.id != baby.id);
            self.walkers.push(Walker { id: baby.id.clone(), agent: baby.agent, baby: true, loaded: true, x, level, feet: self.feet(level), flip: false, legs: VecDeque::new(), riding: Riding::No });
        }
    }

    /// Siguiente encargo de una cría: a la ida lleva algo al garaje, a los servidores, al vestíbulo o a la guardería de su planta; a la
    /// vuelta, a casa.
    fn errand(&mut self, index: usize) {
        let walker = &mut self.walkers[index];
        let Some(nest) = self.nests.get_mut(&walker.id) else { return };
        let Some(room) = self.building.room(&nest.room) else { return };
        let (door, here) = (doorstep(room), Place { x: walker.x, level: walker.level });
        if walker.loaded && walker.level == door.level && (walker.x - door.x).abs() < 1. {
            let nursery = self.building.rooms.iter().find(|other| other.level == room.level && other.art.as_deref() == Some("nursery"));
            let stops: Vec<Place> = [(nursery, 0.), (self.building.room("garage"), 0.), (self.building.room("servers"), 18.), (self.building.room("lobby"), 0.)].into_iter()
                .filter_map(|(stop, shift)| stop.map(|stop| Place { x: middle(stop) + shift, level: stop.level })).collect();
            walker.legs = route(here, stops[nest.turn % stops.len()]);
            nest.turn += 1;
            return;
        }
        walker.loaded = !walker.loaded;
        if !walker.loaded { walker.legs = route(here, door); }
    }

    fn leave_queue(&mut self, id: &str) {
        self.queue.retain(|waiting| waiting != id);
        if self.lift.passenger.as_deref() == Some(id) { self.lift.passenger = None; }
    }

    /// Cápsula de un chat a otro, por los forjados y el hueco del ascensor. Quien no tiene despacho la recibe en el correo.
    pub fn send(&mut self, id: &str, from: &str, to: &str) -> bool {
        let find = |key: &str| self.building.room(key).or_else(|| self.building.room("mail"));
        let (Some(a), Some(b)) = (find(from), find(to)) else { return false };
        if a.key == b.key || self.capsules.len() >= MAX_CAPSULES || self.capsules.iter().any(|capsule| capsule.id == id) { return false; }
        let mouth = |room: &Room| (middle(room).round(), (room.area.y + 6) as f32);
        let tube = |room: &Room| (room.area.y - SLAB / 2) as f32;
        let ((ax, ay), (bx, by)) = (mouth(a), mouth(b));
        let mut points = vec![(ax, ay), (ax, tube(a))];
        if a.area.y != b.area.y { points.extend([(TUBE, tube(a)), (TUBE, tube(b))]); }
        points.extend([(bx, tube(b)), (bx, by)]);
        self.capsules.push(Capsule { id: id.into(), points, done: 0. });
        true
    }

    pub fn step(&mut self, seconds: f32) {
        for capsule in &mut self.capsules { capsule.done += CAPSULE_SPEED * seconds; }
        self.capsules.retain(|capsule| capsule.done < capsule.length());
        for index in 0..self.walkers.len() { self.walk(index, seconds); }
        self.walkers.retain(|walker| !walker.legs.is_empty() || walker.baby && self.nests.contains_key(&walker.id));
        self.move_lift(seconds);
        self.move_van(seconds);
    }

    fn walk(&mut self, index: usize, seconds: f32) {
        if self.walkers[index].legs.is_empty() && self.walkers[index].baby { self.errand(index); }
        let street = self.building.street;
        let walker = &mut self.walkers[index];
        match walker.legs.front().copied() {
            None => {}
            Some(Leg::Climb(level)) => {
                let feet = feet_of(level, street) as f32;
                walker.feet = approach(walker.feet, feet, CLIMB_SPEED * seconds);
                if walker.feet == feet { walker.level = level; walker.legs.pop_front(); }
            }
            Some(Leg::Lift(level)) => {
                if level == walker.level && walker.riding != Riding::Inside { walker.legs.pop_front(); }
                else if walker.riding == Riding::No { walker.riding = Riding::Waiting; self.queue.push_back(walker.id.clone()); }
            }
            Some(Leg::Walk(to)) => {
                let x = to.clamp(0., WIDTH as f32);
                if x != walker.x { walker.flip = x < walker.x; }
                walker.x = approach(walker.x, x, if walker.baby { BABY_SPEED } else { ADULT_SPEED } * seconds);
                if walker.x == x { walker.legs.pop_front(); }
            }
        }
    }

    fn move_lift(&mut self, seconds: f32) {
        if self.lift.passenger.is_none() {
            while self.queue.front().is_some_and(|first| !self.walks(first)) { self.queue.pop_front(); }
            self.lift.passenger = self.queue.front().cloned();
        }
        let Some(passenger) = self.lift.passenger.clone() else { return };
        let Some(index) = self.walkers.iter().position(|walker| walker.id == passenger) else { self.lift.passenger = None; return };
        let Some(Leg::Lift(level)) = self.walkers[index].legs.front().copied() else { self.leave_queue(&passenger); self.walkers[index].riding = Riding::No; return };
        let inside = self.walkers[index].riding == Riding::Inside;
        let target = if inside { level } else { self.walkers[index].level };
        let feet = self.feet(target);
        self.lift.y = approach(self.lift.y, feet, LIFT_SPEED * seconds);
        let rider = &mut self.walkers[index];
        if inside { rider.feet = self.lift.y; }
        if self.lift.y != feet { return; }
        self.lift.level = target;
        if !inside { rider.riding = Riding::Inside; return; }
        rider.level = target;
        rider.riding = Riding::No;
        rider.legs.pop_front();
        self.leave_queue(&passenger);
    }
}

/// Dónde está ahora quien corre de un lado a otro: su x y si mira atrás. Sin `time`, en la salida.
pub fn pacing(spot: &Spot, time: Option<f64>) -> (f32, bool) {
    let (Some(lap), Some(time)) = (spot.lap, time) else { return (spot.x, spot.flip) };
    let way = (time * RUN_SPEED % f64::from(lap * 2.)) as f32;
    // En espejo, el cuerpo cae al otro lado de la celda: se corrige para que no dé un salto al girar.
    if way > lap { (spot.x + lap * 2. - way + 2. * ADULT_CENTER - 60., true) } else { (spot.x + way, false) }
}

impl Capsule {
    fn legs(&self) -> impl Iterator<Item = ((f32, f32), (f32, f32), f32)> + '_ { self.points.windows(2).map(|pair| (pair[0], pair[1], (pair[1].0 - pair[0].0).abs() + (pair[1].1 - pair[0].1).abs())) }
    fn length(&self) -> f32 { self.legs().map(|(_, _, size)| size).sum() }

    /// Por dónde va y si el tramo es vertical.
    pub fn at(&self) -> (f32, f32, bool) {
        let mut left = self.done;
        for ((x0, y0), (x1, y1), size) in self.legs() {
            if left <= size && size > 0. { return (x0 + (x1 - x0) * left / size, y0 + (y1 - y0) * left / size, x0 == x1); }
            left -= size;
        }
        self.points.last().map_or((0., 0., true), |(x, y)| (*x, *y, true))
    }
}
