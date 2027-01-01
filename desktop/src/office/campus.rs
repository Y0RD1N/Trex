//! El campus en la ventana: el dibujo ampliado, un botón por sala y por planta, y una etiqueta por chat. De
//! `src/office/OfficeStage.tsx`. Lo quieto es una imagen; lo que se mueve, dibujos sueltos encima. Solo se repinta si algo cambió de
//! sitio o de fotograma, a catorce imágenes por segundo como mucho (siete si todo está en calma), y nada mientras la ventana no se ve.
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::building::{Building, Chat, Mood, Placement, Spots};
use super::daylight::{sky_at, sky_hour, Light, Sky};
use super::data::Mail;
use super::motion::{pacing, Baby, Traffic};
use super::paint::{deep_color, enlarge, head_of, lit_rooms, moving, on_screen, sky_color, walker_height, Drawn, Extras, Mark, Pixels as Dots, Quarters, Scene, Sheet};
use super::stage::{area_box, fit_stage, zoom_on, Area, Fit, Focus, Taken, View};
use crate::look::Look;
use crate::ui::{press, u, BASE};

/// Catorce imágenes por segundo: el ritmo de los dibujos, y muy poco gasto.
const FRAME: Duration = Duration::from_millis(70);
/// Mientras la ventana no se ve, o sin movimiento, solo se mira si ha cambiado.
const REST: Duration = Duration::from_millis(500);
/// El compás de la calma, en segundos: el fuego, el vapor y quien duerme cambian a la vez. Cada cambio repinta la ventana entera, y por
/// separado la repintarían en casi todos los pasos. Es lo que dura un fotograma del fuego, el más vivo de todos.
const CALM: f64 = 0.15;
/// Lo que tarda en pasar de una luz a otra.
const DUSK: f32 = 1.1;
/// Lo que tarda en acercarse la cámara.
const FLY: f32 = 0.56;
/// Lo que brilla una planta recién levantada.
const FRESH: f32 = 1.8;
/// Sitio de la ficha abierta: a la derecha, o abajo si la vista es estrecha.
const CARD_W: f32 = 344.;
pub const NARROW: f32 = 720.;
/// Alto de los controles de arriba.
const BAR: f32 = 56.;
/// Alto de la etiqueta más grande, la de quien pregunta.
const TAG_H: f32 = 28.;
/// Lo que se desplaza con una muesca de la rueda y con una flecha.
const NOTCH: f32 = 100.;
const STEP: f32 = 40.;

/// Lo que se enseña. Lo prepara [`super::Office`].
#[derive(Clone)]
pub struct Show {
    pub building: Building,
    pub chats: Vec<Chat>,
    pub placement: Placement,
    pub extras: Extras,
    pub light: Light,
    pub hour: f64,
    /// Sala o planta a la que se acerca la cámara.
    pub focus: Option<String>,
    /// Qué se mira cuando no hay nada elegido.
    pub area: Focus,
    /// Cómo se llama cada sala y cada planta que se puede pulsar.
    pub names: HashMap<String, SharedString>,
}

pub enum Said { /// Una sala, por su clave.
    Room(String), Floor(String), Chat(String), /// Ya hay dibujos.
    Ready, /// La vista cambió de tamaño.
    Sized }

/// Dónde está el campus: cuánto mide en la ventana un píxel del dibujo y dónde cae la acera, en píxeles de diseño.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Frame { k: f32, x: f32, y: f32 }

struct Flight { from: Frame, start: Instant, curve: [f32; 4] }

/// Una imagen ya ampliada. `at` es su esquina respecto a la del dibujo, en píxeles de la pantalla.
#[derive(Clone)]
struct Layer { image: Arc<RenderImage>, scale: Quarters, at: (i32, i32), size: (i32, i32), corner: (i32, i32), version: u64 }

/// El fondo sin ampliar y de qué está hecho.
struct Flat { dots: Dots, light: Light, sky: Sky, world: Area, building: Building, extras: Extras, lit: BTreeSet<String>, version: u64 }

pub struct Campus {
    show: Show,
    /// Sala que se ve al entrar si el edificio no cabe.
    start: Option<String>,
    sheet: Option<Arc<Sheet>>,
    loading: Option<Light>,
    traffic: Traffic,
    still: bool,
    /// Nadie anda ni trabaja: los dibujos van al compás.
    calm: bool,
    view: View,
    ratio: f32,
    fit: Fit,
    scroll: (f32, f32),
    flight: Option<Flight>,
    flat: Option<Flat>,
    base: Option<Layer>,
    close: Option<Layer>,
    /// La imagen anterior, que se desvanece: la luz cambia sin saltos.
    veil: Option<(Layer, Instant)>,
    born: Option<Instant>,
    sprites: HashMap<(Quarters, Mark), Arc<RenderImage>>,
    old: Vec<Arc<RenderImage>>,
    drawn: Vec<Drawn>,
    /// La hora del cielo: se queda como estaba mientras se lee la luz nueva.
    sky_hour: f64,
    clock: Instant,
    last: Instant,
    fresh: HashMap<String, Instant>,
    handles: HashMap<String, FocusHandle>,
    focused: Option<String>,
    pub ground: FocusHandle,
    version: u64,
    _beat: Task<()>,
}

impl EventEmitter<Said> for Campus {}

/// La curva de una transición: `cubic-bezier(x1, y1, x2, y2)`.
fn curve([x1, y1, x2, y2]: [f32; 4], at: f32) -> f32 {
    let along = |a: f32, b: f32, t: f32| 3. * a * t * (1. - t).powi(2) + 3. * b * t * t * (1. - t) + t.powi(3);
    let (mut low, mut high) = (0., 1.);
    for _ in 0..20 { let middle = (low + high) / 2.; if along(x1, x2, middle) < at { low = middle; } else { high = middle; } }
    along(y1, y2, (low + high) / 2.)
}

/// La hora del compás en que se está. A mitad del paso, para que un redondeo no se coma ni repita un fotograma.
fn on_beat(time: f64) -> f64 { ((time / CALM).floor() + 0.5) * CALM }

/// Los proyectos con planta.
fn tenants(building: &Building) -> BTreeSet<&str> { building.floors.iter().filter_map(|floor| floor.project.as_ref().map(|project| project.id.as_str())).collect() }
/// Lo que se mueve de sitio al cambiar un edificio.
fn same_plan(a: &Building, b: &Building) -> bool { a.street == b.street && a.rooms.len() == b.rooms.len() && a.rooms.iter().zip(&b.rooms).all(|(a, b)| (&a.key, &a.art, a.area) == (&b.key, &b.art, b.area)) }

impl Campus {
    pub fn new(show: Show, start: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let beat = cx.spawn_in(window, async move |campus, cx| loop {
            let Ok(wait) = campus.update_in(cx, |campus, window, cx| campus.tick(window, cx)) else { return };
            cx.background_executor().timer(wait).await;
        });
        cx.on_release(|campus: &mut Self, cx| for image in campus.images() { cx.drop_image(image, None); }).detach();
        let (now, ground) = (Instant::now(), cx.focus_handle());
        let mut campus = Self { traffic: Traffic::new(show.building.clone()), sky_hour: sky_hour(show.light, show.hour), show, start, sheet: None, loading: None, still: cx.reduce_motion(), calm: false, view: View::default(), ratio: 1., fit: Fit::default(), scroll: (0., 0.), flight: None,
            flat: None, base: None, close: None, veil: None, born: None, sprites: HashMap::new(), old: Vec::new(), drawn: Vec::new(), clock: now, last: now, fresh: HashMap::new(), handles: HashMap::new(), focused: None, ground, version: 0, _beat: beat };
        campus.people(None);
        campus.read(cx);
        campus
    }

    pub fn size(&self) -> View { self.view }
    pub fn lit(&self) -> Light { self.show.light }
    pub fn ready(&self) -> bool { self.sheet.is_some() }
    /// El botón de una sala, para devolverle el foco.
    pub fn handle(&self, key: &str) -> Option<FocusHandle> { self.handles.get(key).cloned() }
    pub fn send(&mut self, mail: &Mail) { if !self.still { self.traffic.send(&mail.id, &mail.from, &mail.to); } }

    /// Cambió lo que pasa, adónde se mira o con qué luz.
    pub fn set(&mut self, show: Show, cx: &mut Context<Self>) {
        let (from, aim, before) = (self.now(), self.aim(), std::mem::replace(&mut self.show, show));
        self.people(Some(&before));
        self.read(cx);
        if self.view != View::default() { self.turn(&before, from, aim); }
        self.draw();
        cx.notify();
    }

    /// Quién se mueve: quien cambia de sala va andando, aunque a la vez se añada un despacho.
    fn people(&mut self, before: Option<&Show>) {
        let (show, traffic) = (&self.show, &mut self.traffic);
        let spots = &show.placement.spots;
        if before.is_some_and(|before| !same_plan(&before.building, &show.building)) { traffic.rebuild(show.building.clone()); }
        traffic.keep(|id| spots.has(id));
        if let Some(before) = before.filter(|_| !self.still) {
            for (id, spot) in spots.iter() {
                let Some(last) = before.placement.spots.get(id) else {
                    // Descansaba sin sitio a la vista, o es la pareja de quien vuelve al trabajo: sale de su rincón de la casa.
                    let owner = id.strip_suffix('+').unwrap_or(id);
                    if before.chats.iter().any(|chat| chat.id == owner) { traffic.summon(id, spot); }
                    continue;
                };
                if last.room == spot.room && !(traffic.walks(id) && (last.x != spot.x || last.level != spot.level)) { continue; }
                // Su sala anterior puede haberse corrido al llegar o irse otro chat.
                let mut last = last.clone();
                if let (Some(old), Some(now)) = (before.building.room(&last.room), show.building.room(&last.room)) { last.x += (now.area.x - old.area.x) as f32; last.level = now.level; }
                traffic.travel(id, &last, spot);
            }
        }
        // Si lo que cambia es qué proyectos se ven, la furgoneta no va ni viene: nadie ha subido nada.
        let same = before.is_none_or(|before| tenants(&before.building) == tenants(&show.building));
        traffic.park(show.extras.van, self.still || !same);
        let babies: Vec<Baby> = if self.still { Vec::new() } else { show.chats.iter().flat_map(|chat| chat.babies.iter().take(2).map(|id| Baby { id: id.clone(), agent: chat.agent, room: chat.id.clone() })).collect() };
        traffic.set_babies(&babies);
    }

    /// Lee los dibujos de la luz que toca, fuera del hilo que pinta.
    fn read(&mut self, cx: &mut Context<Self>) {
        let light = self.show.light;
        if self.sheet.as_ref().is_some_and(|sheet| sheet.light == light) { self.sky_hour = sky_hour(light, self.show.hour); self.loading = None; return; }
        if self.sheet.is_none() { self.sky_hour = sky_hour(light, self.show.hour); }
        if self.loading == Some(light) { return; }
        self.loading = Some(light);
        let read = cx.background_executor().spawn(async move { Arc::new(Sheet::read(light)) });
        cx.spawn(async move |campus, cx| {
            let sheet = read.await;
            let _ = campus.update(cx, |campus, cx| {
                if campus.show.light != sheet.light { return; }
                campus.fade();
                let first = campus.sheet.replace(sheet).is_none();
                campus.old.extend(campus.sprites.drain().map(|(_, image)| image));
                (campus.loading, campus.sky_hour) = (None, sky_hour(light, campus.show.hour));
                campus.draw();
                if first { campus.born = Some(Instant::now()); cx.emit(Said::Ready); }
                cx.notify();
            });
        }).detach();
    }

    /// Deja encima la imagen de ahora, con quien estuviera en ella.
    fn fade(&mut self) {
        let (Some(sheet), Some(flat), false) = (&self.sheet, &self.flat, self.still) else { return };
        let Some(now) = self.close.as_ref().filter(|_| self.show.focus.is_some()).or(self.base.as_ref()).filter(|layer| layer.version == flat.version) else { return };
        let mut dots = flat.dots.clone();
        for one in &self.drawn { sheet.stamp(&mut dots, one, (flat.world.x, flat.world.y)); }
        let image = enlarge(&dots, now.scale, now.at, now.size.0, now.size.1);
        let layer = Layer { image, ..now.clone() };
        if let Some((old, _)) = self.veil.replace((layer, Instant::now())) { self.old.push(old.image); }
    }

    // --- La cámara -----------------------------------------------------------------------------

    /// El lienzo es algo más ancho que la vista: lo que hay a la derecha del campus asoma junto a la ficha.
    fn world(&self) -> Area { Area { w: self.fit.world.w + (CARD_W / self.fit.px).ceil() as i32, ..self.fit.world } }

    fn most(&self) -> (f32, f32) {
        let (fit, view) = (&self.fit, self.view);
        (if fit.scroll_x { fit.world.w as f32 * fit.px - view.w } else { 0. }, if fit.scroll_y { fit.world.h as f32 * fit.px - view.h } else { 0. })
    }

    fn scroll_to(&mut self, left: f32, top: f32) { let (x, y) = self.most(); self.scroll = (left.clamp(0., x.max(0.)), top.clamp(0., y.max(0.))); }

    /// Adónde mira la cámara, sin contar el camino.
    fn aim(&self) -> Frame {
        let (fit, street) = (&self.fit, self.show.building.street);
        let taken = if self.view.w < NARROW { Taken { top: BAR, right: 0., bottom: self.view.h * 0.46 } } else { Taken { top: BAR, right: CARD_W, bottom: 0. } };
        let (k, left, top) = match self.near() { Some(area) => { let camera = zoom_on(area, fit, self.view, taken, self.ratio); (fit.px * camera.scale, camera.x, camera.y) } None => (fit.px, -self.scroll.0, -self.scroll.1) };
        Frame { k, x: left + fit.world.x as f32 * k, y: top + (fit.world.y + street) as f32 * k }
    }

    fn near(&self) -> Option<Area> { self.show.building.place(self.show.focus.as_deref()?) }

    fn now(&self) -> Frame {
        let to = self.aim();
        let Some(flight) = &self.flight else { return to };
        let done = (flight.start.elapsed().as_secs_f32() / FLY).min(1.);
        let at = curve(flight.curve, done);
        let mix = |from: f32, to: f32| from + (to - from) * at;
        Frame { k: mix(flight.from.k, to.k), x: mix(flight.from.x, to.x), y: mix(flight.from.y, to.y) }
    }

    /// La vista mide otra cosa. La primera vez, a la vista queda quien te necesita o el proyecto abierto.
    fn measure(&mut self, view: View, ratio: f32) -> bool {
        if (self.view, self.ratio) == (view, ratio) { return false; }
        let first = self.view == View::default();
        (self.view, self.ratio, self.flight) = (view, ratio, None);
        self.fit = fit_stage(view, self.show.building.street, ratio, self.show.area);
        if first { self.enter(); } else { self.scroll_to(self.scroll.0, self.scroll.1); }
        true
    }

    /// Lleva la vista al edificio elegido.
    fn enter(&mut self) {
        let (building, area) = (&self.show.building, self.show.area);
        let start = self.start.as_deref().filter(|_| area == Focus::All).and_then(|key| building.room(key)).map(|room| room.area);
        let place = start.unwrap_or_else(|| area_box(area, building.street, building.floors.first().map_or(0, |floor| floor.area.y)));
        self.center(place.x as f32 + place.w as f32 / 2., place.y as f32 + place.h as f32 / 2.);
    }

    fn center(&mut self, x: f32, y: f32) {
        let (px, world) = (self.fit.px, self.fit.world);
        self.scroll_to((world.x as f32 + x) * px - self.view.w / 2., (world.y as f32 + y) * px - self.view.h / 2.);
    }

    /// Al cambiar de vista se va al edificio elegido; al enseñar un proyecto en la barra lateral, a su planta. Si solo cambia la altura, la
    /// calle no se mueve del sitio. Con una ficha abierta manda la cámara, que ya sigue a su sala.
    fn turn(&mut self, before: &Show, from: Frame, aim: Frame) {
        let street = self.show.building.street;
        let (old, entering) = (self.fit, before.area != self.show.area);
        self.fit = fit_stage(self.view, street, self.ratio, self.show.area);
        let known = tenants(&before.building);
        let raised: Vec<(String, Area)> = self.show.building.floors.iter().filter(|floor| floor.sign.is_some() && floor.level > 0 && floor.project.as_ref().is_some_and(|project| !known.contains(project.id.as_str()))).map(|floor| (floor.key.clone(), floor.area)).collect();
        if !self.still { for (key, _) in &raised { self.fresh.insert(key.clone(), Instant::now()); } }
        if entering { self.enter(); }
        else if (!raised.is_empty() || before.building.street != street) && self.near().is_none() {
            // El centro de la vista, medido desde la acera.
            let (x, y) = ((self.scroll.0 + self.view.w / 2.) / old.px - old.world.x as f32, (self.scroll.1 + self.view.h / 2.) / old.px - (old.world.y + before.building.street) as f32);
            let y = raised.last().map_or(street as f32 + y, |(_, area)| area.y as f32 + area.h as f32 / 2.);
            self.center(x, y);
        } else { self.scroll_to(self.scroll.0, self.scroll.1); }
        let to = self.aim();
        // Si ya iba de camino y el destino es el mismo, sigue.
        let moves = (aim.k - to.k).abs() > 1e-3 || (aim.x - to.x).abs() >= 1. || (aim.y - to.y).abs() >= 1.;
        if self.still { self.flight = None; }
        else if moves { self.flight = Some(Flight { from, start: Instant::now(), curve: if before.focus == self.show.focus { [0.3, 0.7, 0.2, 1.] } else { [0.22, 1., 0.36, 1.] } }); }
    }

    fn slide(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        if self.near().is_some() { return; }
        let before = self.scroll;
        self.scroll_to(before.0 + x, before.1 + y);
        if before != self.scroll { self.draw(); cx.notify(); }
    }

    // --- El dibujo -----------------------------------------------------------------------------

    fn time(&self) -> Option<f64> { (!self.still).then(|| { let time = self.clock.elapsed().as_secs_f64(); if self.calm { on_beat(time) } else { time } }) }

    /// Nadie va a ningún sitio ni trabaja. Quien corre por la casa cuenta mientras se mira la ventana; si la persona está en otra, le basta
    /// el compás.
    fn at_ease(&self, active: bool) -> bool {
        let show = &self.show;
        self.traffic.still() && !show.chats.iter().any(|chat| chat.mood == Mood::Work) && !(active && show.placement.spots.iter().any(|(_, spot)| spot.lap.is_some()))
    }

    fn scene(&self) -> Scene<'_> {
        let show = &self.show;
        Scene { building: &show.building, chats: &show.chats, spots: &show.placement.spots, extras: &show.extras, world: self.world(), sky: sky_at(self.sky_hour, self.fit.world, show.building.street) }
    }

    /// Qué se mueve ahora. Contesta si se ve distinto: lo que queda fuera de la vista no cuenta.
    fn draw(&mut self) -> bool {
        if self.sheet.is_none() || self.view == View::default() { return false; }
        let frame = self.aim();
        let (street, view) = (self.show.building.street as f32, self.view);
        let inside = |one: &Drawn| {
            let ((w, h), left, top) = (one.size(), frame.x + one.x as f32 * frame.k, frame.y + (one.y as f32 - street) * frame.k);
            left < view.w && top < view.h && left + w as f32 * frame.k > 0. && top + h as f32 * frame.k > 0.
        };
        let mut drawn = moving(&self.scene(), (!self.still).then_some(&self.traffic), self.time());
        if self.flight.is_none() { drawn.retain(inside); }
        let other = drawn != self.drawn;
        self.drawn = drawn;
        other
    }

    /// Un paso. Contesta cuánto falta para el siguiente.
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Duration {
        let now = Instant::now();
        let gone = now - std::mem::replace(&mut self.last, now);
        if !window.is_visible() { return REST; }
        let still = cx.reduce_motion();
        if still != self.still { self.still = still; self.people(None); cx.notify(); }
        if self.still { return REST; }
        self.traffic.step(gone.as_secs_f32().min(0.2));
        let fresh = !self.fresh.is_empty();
        self.fresh.retain(|_, since| since.elapsed().as_secs_f32() < FRESH);
        self.calm = !fresh && self.at_ease(window.is_window_active());
        if self.draw() || fresh { cx.notify(); }
        if self.calm { Duration::from_secs_f64(CALM - self.clock.elapsed().as_secs_f64() % CALM) } else { FRAME }
    }

    fn images(&mut self) -> Vec<Arc<RenderImage>> {
        self.sprites.drain().map(|(_, image)| image).chain([self.base.take(), self.close.take(), self.veil.take().map(|(layer, _)| layer)].into_iter().flatten().map(|layer| layer.image)).chain(self.old.drain(..)).collect()
    }

    /// Rehace el fondo si cambió algo que se ve en él.
    fn backdrop(&mut self) {
        let Some(sheet) = self.sheet.clone() else { return };
        let scene = self.scene();
        let lit: BTreeSet<String> = lit_rooms(&scene).into_iter().map(String::from).collect();
        // La furgoneta se mueve: no es del fondo.
        let extras = Extras { van: None, active: None, ..self.show.extras.clone() };
        if self.flat.as_ref().is_some_and(|flat| (flat.light, flat.sky, flat.world) == (sheet.light, scene.sky, scene.world) && flat.extras == extras && flat.lit == lit && flat.building == self.show.building) { return; }
        let (sky, world, dots) = (scene.sky, scene.world, sheet.still(&scene));
        self.version += 1;
        self.flat = Some(Flat { dots, light: sheet.light, sky, world, building: self.show.building.clone(), extras, lit, version: self.version });
    }

    /// Amplía el fondo entero o, de cerca, solo lo que se ve.
    fn layer(&self, scale: Quarters, part: Option<((i32, i32), (i32, i32))>) -> Option<Layer> {
        let flat = self.flat.as_ref()?;
        let whole = (on_screen(flat.world.w, scale), on_screen(flat.world.h, scale));
        let (at, size) = match part { Some(((x, y), (w, h))) => { let at = (x.clamp(0, whole.0 - 1), y.clamp(0, whole.1 - 1)); (at, ((x + w).min(whole.0) - at.0, (y + h).min(whole.1) - at.1)) } None => ((0, 0), whole) };
        if size.0 <= 0 || size.1 <= 0 { return None; }
        let corner = (on_screen(flat.world.x, scale), on_screen(flat.world.y + flat.building.street, scale));
        Some(Layer { image: enlarge(&flat.dots, scale, at, size.0, size.1), scale, at, size, corner, version: flat.version })
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (dense, flying) = (window.scale_factor(), self.flight.is_some());
        self.backdrop();
        let (frame, aim) = (self.now(), self.aim());
        let origin = (f32::from(bounds.origin.x) * dense, f32::from(bounds.origin.y) * dense);
        let fine = |k: f32| (k * self.ratio * 4.).round() as Quarters;
        let (near, scale) = (self.show.focus.is_some() && self.near().is_some(), fine(aim.k));
        let version = self.flat.as_ref().map_or(0, |flat| flat.version);
        if flying || !near {
            let scale = fine(self.fit.px);
            if self.base.as_ref().is_none_or(|base| (base.version, base.scale) != (version, scale)) { let new = self.layer(scale, None); self.old.extend(std::mem::replace(&mut self.base, new).map(|old| old.image)); }
        }
        if near {
            let anchor = ((origin.0 + aim.x * self.ratio).round() as i32 - origin.0.round() as i32, (origin.1 + aim.y * self.ratio).round() as i32 - origin.1.round() as i32);
            let part = self.flat.as_ref().map(|flat| ((on_screen(flat.world.x, scale) - anchor.0, on_screen(flat.world.y + flat.building.street, scale) - anchor.1), ((self.view.w * self.ratio).ceil() as i32 + 1, (self.view.h * self.ratio).ceil() as i32 + 1)));
            let same = |close: &Layer| part.is_some_and(|(at, _)| (close.version, close.scale, close.at) == (version, scale, (at.0.max(0), at.1.max(0))));
            if !self.close.as_ref().is_some_and(same) { let new = self.layer(scale, part); self.old.extend(std::mem::replace(&mut self.close, new).map(|old| old.image)); }
        } else if !flying { self.old.extend(self.close.take().map(|old| old.image)); }

        let layers: Vec<Layer> = [self.base.as_ref().filter(|_| flying || !near), self.close.as_ref().filter(|_| near)].into_iter().flatten().cloned().collect();
        for layer in &layers { put(&layer.image, place(layer, frame, self.ratio, origin), layer.size, dense, window); }
        // Los dibujos sueltos, ampliados para el sitio exacto donde caen.
        let (Some(sheet), Some(flat)) = (self.sheet.clone(), &self.flat) else { return };
        let (world, street) = (flat.world, flat.building.street);
        let corner = (on_screen(world.x, scale), on_screen(world.y + street, scale));
        let (x, y, grow) = settle(frame, scale, self.ratio, origin);
        let mut used = Vec::with_capacity(self.drawn.len());
        for one in &self.drawn {
            let (left, top) = (world.x + one.x, world.y + one.y);
            let phase = ((left * scale).rem_euclid(4), (top * scale).rem_euclid(4));
            used.push((scale, one.mark(phase)));
            let image = self.sprites.entry((scale, one.mark(phase))).or_insert_with(|| sheet.enlarged(one, scale, phase)).clone();
            let size = image.size(0);
            put(&image, (x + (on_screen(left, scale) - corner.0 - 1) as f32 * grow, y + (on_screen(top, scale) - corner.1 - 1) as f32 * grow, grow), (size.width.0, size.height.0), dense, window);
        }
        // Al andar y al cambiar de tamaño se juntan muchos: de vez en cuando se queda solo con los de ahora.
        if !flying && self.sprites.len() > 800 { let stale: Vec<_> = self.sprites.keys().filter(|key| !used.contains(key)).copied().collect(); for key in stale { self.old.extend(self.sprites.remove(&key)); } }
        for image in std::mem::take(&mut self.old) { cx.drop_image(image, Some(window)); }
    }

    // --- Lo que se pulsa -----------------------------------------------------------------------

    fn rect(&self, area: Area, frame: Frame) -> (f32, f32, f32, f32) {
        (frame.x + area.x as f32 * frame.k, frame.y + (area.y - self.show.building.street) as f32 * frame.k, area.w as f32 * frame.k, area.h as f32 * frame.k)
    }

    /// Una sala o una planta. El hueco al que se acerca la cámara no lleva marca: ya se ve cuál es.
    /// `frame`, ya con el tamaño de la interfaz.
    fn spot(&mut self, key: &str, area: Area, floor: bool, frame: Frame, look: Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        let name = self.show.names.get(key)?.clone();
        let handle = self.handles.entry(key.into()).or_insert_with(|| cx.focus_handle().tab_stop(true)).clone();
        let ((x, y, w, h), on) = (self.rect(area, frame), self.show.focus.as_deref() == Some(key));
        let glow = self.fresh.get(key).map(|since| since.elapsed().as_secs_f32() / FRESH);
        let light: Hsla = rgb(0xfff3d4).into();
        let id = key.to_string();
        Some(press(SharedString::from(format!("oficina-{key}")), name, look).track_focus(&handle).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False })
            .absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).rounded(u(6.)).border_2().block_mouse_except_scroll().when(!on, |spot| spot.hover(move |spot| spot.border_color(light)))
            .focus_visible(|spot| spot.border_3().border_color(rgb(0xfff7e2)).shadow(vec![BoxShadow { color: rgb(0x16130e).into(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(2.), inset: true }]))
            .when_some(glow, |spot, done| { let (back, edge) = if done < 0.45 { (0.7 - 0.5 * done / 0.45, 1.) } else { let left = 1. - (done - 0.45) / 0.55; (0.2 * left, left) }; spot.border_3().border_color(light.opacity(edge)).bg(light.opacity(back)) })
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(if floor { Said::Floor(id.clone()) } else { Said::Room(id.clone()) }))).into_any_element())
    }

    /// Dónde está la cabeza de quien atiende un chat, medida en el dibujo.
    fn head(&self, id: &str, spots: &Spots, unit: f32) -> Option<(f32, f32)> {
        let spot = spots.get(id)?;
        if let Some(walker) = self.traffic.walkers.iter().find(|walker| walker.id == id).filter(|_| !self.still) { return Some((walker.x, walker.feet - walker_height(walker.agent) - 1.)); }
        let (x, flip) = pacing(spot, self.time());
        let (x, y) = head_of(&super::building::Spot { x, flip, ..spot.clone() });
        // Bajo el canto de la planta: así no tapa el nombre del proyecto.
        let beam = self.show.building.room(&spot.room).filter(|room| room.chat.is_some()).map(|room| (room.area.y + 2) as f32 + TAG_H / unit);
        Some((x, beam.map_or(y - 1., |beam| beam.max(y - 1.))))
    }

    /// Las etiquetas siguen a cada dinosaurio y no crecen al acercarse. La sala ya lo dice todo a quien usa teclado o lector de pantalla.
    fn tags(&self, frame: Frame, zoom: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (show, spots) = (&self.show, &self.show.placement.spots);
        let (street, unit) = (show.building.street as f32, self.aim().k);
        // `x` e `y` son el centro de abajo de la etiqueta.
        let hang = |x: f32, y: f32, wide: f32, tag: AnyElement| div().absolute().left(px((x - wide / 2.) * zoom)).top(px((y - 60.) * zoom)).w(px(wide * zoom)).h(px(60. * zoom)).flex().justify_center().items_end().child(tag).into_any_element();
        // El arañazo va con el reloj de los dibujos: uno solo mueve la ventana.
        let scratch = self.time().map_or(0, |time| (time * 10.) as usize % 9);
        // Donde se juntan más de dos se acortan, para no taparse.
        let mut company: HashMap<&str, usize> = HashMap::new();
        for (_, spot) in spots.iter() { *company.entry(spot.room.as_str()).or_default() += 1; }
        let mut chats: Vec<&Chat> = show.chats.iter().collect();
        // Quien pregunta, encima de los demás.
        chats.sort_by_key(|chat| chat.mood == Mood::Ask);
        let mut tags: Vec<AnyElement> = chats.into_iter().filter_map(|chat| {
            let (x, y) = self.head(&chat.id, spots, unit)?;
            let room = &spots.get(&chat.id)?.room;
            let wide = unit * if *room == chat.id { 88. } else if company[room.as_str()] > 2 { 44. } else { 60. };
            let (back, ink, over) = match chat.mood { Mood::Ask => (0xf2c14eff, 0x2f2005, 0xffd673ff), Mood::Done => (0xdff0d8ff, 0x1d3319, 0x000000ff), Mood::Work => (0x16130ee6, 0xf3ecd9, 0x000000ff), Mood::Idle | Mood::Off => (0x16130eb8, 0xd8cfb8, 0x000000ff) };
            let (id, ask) = (chat.id.clone(), chat.mood == Mood::Ask);
            let tag = div().id(SharedString::from(format!("etiqueta-{}", chat.id))).max_w_full().flex().items_center().gap(u(5.)).px(u(if ask { 10. } else { 8. })).pt(u(if ask { 3. } else { 2. })).pb(u(if ask { 4. } else { 3. })).rounded(u(8.)).block_mouse_except_scroll().bg(rgba(back)).text_color(rgb(ink)).text_size(u(12.)).line_height(relative(1.35)).cursor_pointer()
                .font_weight(match chat.mood { Mood::Ask => FontWeight::SEMIBOLD, Mood::Idle | Mood::Off => FontWeight::NORMAL, _ => FontWeight::MEDIUM }).hover(move |tag| tag.bg(rgba(over)))
                .when(chat.mood == Mood::Work, |tag| tag.child(svg().path(format!("trex/scratch-{scratch}.svg")).size(u(11.)).flex_none().text_color(rgb(0x7fd8c5)))).child(div().min_w_0().truncate().child(chat.title.clone()))
                .on_click(cx.listener(move |_, _, _, cx| { cx.stop_propagation(); cx.emit(Said::Chat(id.clone())); })).into_any_element();
            Some(hang(frame.x + x * frame.k, frame.y + (y - street) * frame.k, wide, tag))
        }).collect();
        for (key, more) in &show.placement.hidden {
            let Some(area) = show.building.place(key) else { continue };
            let (x, y) = (frame.x + (area.x + area.w - 24) as f32 * frame.k, frame.y + ((area.y + area.h - 4) as f32 - street) * frame.k);
            let id = key.clone();
            tags.push(hang(x, y, 120., div().id(SharedString::from(format!("mas-{key}"))).flex().px(u(8.)).pt(u(2.)).pb(u(3.)).rounded(u(8.)).block_mouse_except_scroll().bg(rgba(0x16130ee6)).text_color(rgb(0xf3ecd9)).text_size(u(12.)).font_weight(FontWeight::MEDIUM).line_height(relative(1.35)).cursor_pointer().hover(|tag| tag.bg(black()))
                .child(format!("{more} más")).on_click(cx.listener(move |_, _, _, cx| { cx.stop_propagation(); cx.emit(Said::Room(id.clone())); })).into_any_element()));
        }
        tags
    }

    /// Al llegar con el tabulador a una sala que no se ve, la vista va hasta ella.
    fn reach(&mut self, window: &Window) {
        let here = self.handles.iter().find(|(_, handle)| handle.is_focused(window)).map(|(key, _)| key.clone());
        if here == self.focused { return; }
        self.focused.clone_from(&here);
        let Some(area) = here.filter(|_| window.last_input_was_keyboard() && self.near().is_none()).and_then(|key| self.show.building.place(&key)) else { return };
        let ((x, y, w, h), view) = (self.rect(area, self.aim()), self.view);
        let by = |from: f32, size: f32, room: f32| if from < 0. { from } else if from + size > room { (from + size - room).min(from) } else { 0. };
        self.scroll_to(self.scroll.0 + by(x, w, view.w), self.scroll.1 + by(y, h, view.h));
    }

    fn keys(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let far = self.view.h * 0.875;
        let (x, y) = match event.keystroke.key.as_str() { "left" => (-STEP, 0.), "right" => (STEP, 0.), "up" => (0., -STEP), "down" => (0., STEP), "pageup" => (0., -far), "pagedown" => (0., far), "home" => (0., -1e5), "end" => (0., 1e5), _ => return };
        if event.keystroke.modifiers.modified() || self.near().is_some() { return; }
        self.slide(x, y, cx);
        cx.stop_propagation();
    }
}

/// Dónde cae la acera en la pantalla y cuánto hay que estirar lo que se amplió a `scale`. Quieto, en píxeles enteros: así es nítido.
fn settle(frame: Frame, scale: Quarters, ratio: f32, origin: (f32, f32)) -> (f32, f32, f32) {
    let grow = frame.k * ratio * 4. / scale as f32;
    let (x, y) = (origin.0 + frame.x * ratio, origin.1 + frame.y * ratio);
    if (grow - 1.).abs() < 1e-3 { (x.round(), y.round(), 1.) } else { (x, y, grow) }
}

fn place(layer: &Layer, frame: Frame, ratio: f32, origin: (f32, f32)) -> (f32, f32, f32) {
    let (x, y, grow) = settle(frame, layer.scale, ratio, origin);
    (x + (layer.at.0 - layer.corner.0) as f32 * grow, y + (layer.at.1 - layer.corner.1) as f32 * grow, grow)
}

/// Pinta una imagen en píxeles de la pantalla.
fn put(image: &Arc<RenderImage>, (x, y, grow): (f32, f32, f32), (w, h): (i32, i32), dense: f32, window: &mut Window) {
    let bounds = Bounds::new(point(px(x / dense), px(y / dense)), size(px(w as f32 * grow / dense), px(h as f32 * grow / dense)));
    // Si no cabe en la memoria de la tarjeta, esta vez no se ve; a la siguiente se vuelve a probar.
    let _ = window.paint_image(bounds, bounds, Corners::default(), image.clone(), 0, false);
}

impl Render for Campus {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let zoom = f32::from(window.rem_size()) / BASE;
        if self.flight.as_ref().is_some_and(|flight| flight.start.elapsed().as_secs_f32() >= FLY) { self.flight = None; self.draw(); }
        if self.veil.as_ref().is_some_and(|(_, since)| since.elapsed().as_secs_f32() >= DUSK) { self.old.extend(self.veil.take().map(|(layer, _)| layer.image)); }
        self.reach(window);
        let veil = self.veil.as_ref().map(|(layer, since)| (layer.clone(), 1. - curve([0.42, 0., 0.58, 1.], since.elapsed().as_secs_f32() / DUSK)));
        let shown = self.born.map_or(0., |born| if self.still { 1. } else { (born.elapsed().as_secs_f32() / 0.22).min(1.) });
        if self.flight.is_some() || veil.is_some() || self.born.is_some() && shown < 1. { window.request_animation_frame(); }
        let (frame, measured) = (self.now(), self.view != View::default());
        let (mut spots, mut tags) = (Vec::new(), Vec::new());
        if measured {
            let places: Vec<(String, Area, bool)> = self.show.building.floors.iter().map(|floor| (floor.key.clone(), floor.area, true)).chain(self.show.building.rooms.iter().map(|room| (room.key.clone(), room.area, false))).collect();
            let grown = Frame { k: frame.k * zoom, x: frame.x * zoom, y: frame.y * zoom };
            // Las plantas, detrás: se eligen por sus cuartitos y tabiques, que no son de nadie.
            spots = places.iter().filter_map(|(key, area, floor)| self.spot(key, *area, *floor, grown, look, cx)).collect();
            self.handles.retain(|key, _| places.iter().any(|(known, ..)| known == key));
            if self.sheet.is_some() { tags = self.tags(frame, zoom, cx); }
        }
        let (me, it) = (cx.entity(), cx.entity());
        let ratio = self.ratio;
        let drawing = canvas(move |bounds, window, cx| {
            let zoom = f32::from(window.rem_size()) / BASE;
            let view = View { w: f32::from(bounds.size.width) / zoom, h: f32::from(bounds.size.height) / zoom };
            // Los botones y las etiquetas se colocan al repintar.
            let changed = me.update(cx, |campus, _| { let changed = campus.measure(view, window.scale_factor() * zoom); if changed { campus.draw(); } changed });
            if changed { let me = me.clone(); window.defer(cx, move |_, cx| me.update(cx, |_, cx| { cx.emit(Said::Sized); cx.notify(); })); }
        }, move |bounds, _, window, cx| window.with_content_mask(Some(ContentMask { bounds }), |window| it.update(cx, |campus, cx| campus.paint(bounds, window, cx)))).size_full();
        div().id("oficina-campus").track_focus(&self.ground).absolute().inset_0().overflow_hidden()
            .on_scroll(cx.listener(move |campus, event: &ScrollEvent, _, cx| { let by = event.delta.pixel_delta(px(NOTCH / 3. * zoom)); campus.slide(-f32::from(by.x) / zoom, -f32::from(by.y) / zoom, cx); }))
            .on_key_down(cx.listener(Self::keys))
            .child(div().absolute().inset_0().flex().flex_col().child(div().flex_1().bg(rgb(sky_color(self.show.light)))).child(div().flex_1().bg(rgb(deep_color(self.show.light)))))
            .child(div().absolute().inset_0().opacity(shown).child(drawing))
            .children(veil.map(|(layer, left)| div().absolute().inset_0().opacity(left).child(canvas(|_, _, _| {}, move |bounds, _, window, _| {
                let dense = window.scale_factor();
                let origin = (f32::from(bounds.origin.x) * dense, f32::from(bounds.origin.y) * dense);
                window.with_content_mask(Some(ContentMask { bounds }), |window| put(&layer.image, place(&layer, frame, ratio, origin), layer.size, dense, window));
            }).size_full())))
            .children(spots).children(tags)
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn the_camera_starts_and_ends_where_it_should() {
        let soft = [0.22, 1., 0.36, 1.];
        assert!(curve(soft, 0.).abs() < 1e-3 && (curve(soft, 1.) - 1.).abs() < 1e-3);
        let steps: Vec<f32> = (0..=20).map(|step| curve(soft, step as f32 / 20.)).collect();
        assert!(steps.windows(2).all(|two| two[0] <= two[1] + 1e-4), "no va hacia atrás");
        assert!(steps[5] > 0.6, "sale deprisa y frena al final");
    }

    #[test]
    fn in_calm_the_fire_shows_every_frame_once() {
        // Un fotograma del fuego dura un paso: ni se salta uno ni se queda dos.
        let frames: Vec<i64> = (0..400).map(|step| (on_beat(f64::from(step) * CALM + 0.01) / 0.6 * 4.).floor() as i64).collect();
        assert!(frames.windows(2).all(|two| two[1] == two[0] + 1));
        assert_eq!(on_beat(1.06), on_beat(1.19), "dentro de un paso no cambia nada");
    }

    #[test]
    fn what_stays_still_falls_on_whole_pixels() {
        // Con la pantalla al 125 % y la interfaz al 110 %.
        let ratio = 1.25 * 1.1;
        let frame = Frame { k: 2.5 / ratio, x: 33.37, y: 410.61 };
        let (x, y, grow) = settle(frame, 10, ratio, (241.25, 50.));
        assert_eq!((x.fract(), y.fract(), grow), (0., 0., 1.));
        // De camino no hace falta: se estira lo ya ampliado.
        assert!((settle(Frame { k: 3. / ratio, ..frame }, 10, ratio, (0., 0.)).2 - 1.2).abs() < 1e-4);
    }
}
