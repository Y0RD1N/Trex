//! La Oficina: cada chat abierto es un dinosaurio en un edificio con una planta por proyecto de la barra lateral. Tapa el área de
//! trabajo; cualquier paso hacia un chat o un proyecto la cierra ([`crate::nav`]). De `src/office/OfficeView.tsx`.
mod building;
mod campus;
mod card;
mod data;
mod daylight;
mod lettering;
mod motion;
mod paint;
mod rooms;
mod stage;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{json, Value};

use building::{build, place_all, Building, Chat, Mood, Placement, Project, Room, RoomKind, Summary};
use campus::{Campus, Said, Show, NARROW};
use card::{is_brief, state_text, Content};
use data::{Data, Told, Watch};
use daylight::Light;
use paint::Extras;
use stage::Focus;

pub use data::hear;

use crate::clock::now;
use crate::home::{product, Home};
use crate::link::ask;
use crate::look::{icon, Look, MONO};
use crate::memo::Memo;
use crate::nav::{self, Place};
use crate::notices::Notices;
use crate::shelf::{is_general, own, sections, theirs, Mode, GENERAL_ID};
use crate::ui::{button, off, press, scratch, tip, u, Kind, Pressable};

/// La luz elegida a mano, en lo que recuerda la ventana.
const LIGHT: &str = "luz-oficina";
/// Lo que ocupan los controles en una sola fila; con menos sitio, el de cerrar se quedaría fuera.
const ROW: f32 = 610.;
const AREAS: [(Focus, &str); 3] = [(Focus::All, "Todo"), (Focus::Home, "Casa"), (Focus::Hq, "Trex")];

fn light_name(light: Light) -> &'static str { match light { Light::Morning => "Mañana", Light::Day => "Día", Light::Evening => "Tarde", Light::Night => "Noche" } }

/// Lo que se eligió. `at` es la sala donde se pulsó; sin ella, la cámara va adonde esté el dinosaurio.
#[derive(Debug, Clone, PartialEq)]
enum Choice { Chat { id: String, at: Option<String> }, Room(String), New { project: String, at: Option<String> }, Legend }

/// Una petición respondida desde aquí: cuál y, si no se pudo, por qué.
struct Answering { item: String, why: Option<SharedString> }

pub struct Office {
    home: Entity<Home>,
    place: Entity<Place>,
    watch: Entity<Watch>,
    campus: Entity<Campus>,
    /// Lo de los proyectos que se ven en la barra lateral: lo que pasa en los demás tampoco se ve aquí.
    data: Data,
    building: Building,
    placement: Placement,
    choice: Option<Choice>,
    content: Option<Content>,
    /// Desde dónde se abrió la ficha: al cerrarla, el foco vuelve ahí.
    origin: Option<String>,
    area: Focus,
    /// La luz elegida; sin ella, la de la hora.
    light: Option<Light>,
    hour: f64,
    answering: Option<Answering>,
    visits: usize,
    card: FocusHandle,
    card_scroll: ScrollHandle,
    request_scroll: ScrollHandle,
    /// Lo que tapa arriba la cabecera mientras asoma.
    covered: f32,
}

/// La hora de este equipo, con decimales.
fn hour_now() -> f64 {
    #[cfg(feature = "pruebas")]
    if let Some(hour) = std::env::var("TREX_HORA").ok().and_then(|hour| hour.parse().ok()) { return hour; }
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    f64::from(now.hour()) + f64::from(now.minute()) / 60.
}

/// Los proyectos con planta: los de la barra lateral, en su orden, con General delante y los de otros equipos detrás.
fn listed(home: &Home, place: &Place) -> Vec<Project> {
    let (filter, general) = (&place.filter, home.on("showGeneral", true) || place.project.as_deref() == Some(GENERAL_ID));
    let shown: Vec<_> = own(home).into_iter().filter(|project| filter.shows(project)).collect();
    let here = home.projects.iter().filter(|project| project.id == GENERAL_ID && general).chain(sections(&shown).into_iter().flat_map(|(_, projects)| projects))
        .map(|project| Project { id: project.id.clone(), name: project.name.clone(), general: project.id == GENERAL_ID });
    // La planta baja es para el General de este equipo; el de otro tiene una suya, con el nombre de su equipo.
    let afar = home.far.iter().flat_map(|far| theirs(home, &far.key).into_iter().filter(|project| if is_general(&project.id) { filter.mode == Mode::All } else { filter.shows(project) })
        .map(|project| Project { id: project.id.clone(), name: if is_general(&project.id) { format!("{} · {}", project.name, far.name) } else { project.name.clone() }, general: false }));
    here.chain(afar).collect()
}

fn seen(all: &Data, projects: &[Project]) -> Data {
    let shown: HashSet<&str> = projects.iter().map(|project| project.id.as_str()).collect();
    Data {
        chats: all.chats.iter().filter(|chat| shown.contains(chat.project.as_str())).cloned().collect(),
        terminals: all.terminals.iter().filter(|terminal| shown.contains(terminal.project.as_str())).cloned().collect(),
        changes: all.changes.as_ref().map(|changes| changes.iter().filter(|change| shown.contains(change.project.as_str())).cloned().collect()),
        usage: all.usage.clone(),
    }
}

fn many(count: usize, one: &str, more: &str) -> String { if count == 1 { one.into() } else { format!("{count} {more}") } }

impl Office {
    pub fn new(home: Entity<Home>, place: Entity<Place>, notices: Entity<Notices>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let watch = cx.new(|cx| Watch::new(home.clone(), notices, cx));
        cx.subscribe_in(&watch, window, |office, _, told, window, cx| match told {
            Told::Changed => office.refresh(window, cx),
            Told::Mail(mail) => if office.data.chats.iter().any(|chat| chat.id == mail.from || chat.id == mail.to) { office.campus.update(cx, |campus, _| campus.send(mail)); },
        }).detach();
        cx.observe_in(&place, window, |office, place, window, cx| { let visit = place.read(cx).visit.clone(); office.refresh(window, cx); office.visit(visit, window, cx); }).detach();
        cx.observe_in(&home, window, |office, _, window, cx| office.refresh(window, cx)).detach();
        cx.observe_window_visibility(window, |office, visible, window, cx| {
            let asleep = !visible.is_visible();
            office.watch.update(cx, |watch, cx| { watch.asleep = asleep; watch.soon(cx); });
            // Al volver de la suspensión, la hora se pone al día en el acto.
            if !asleep { office.tick(window, cx); }
        }).detach();
        cx.on_focus_lost(window, |office, window, cx| office.ground(window, cx)).detach();
        cx.on_release(|office: &mut Self, cx| office.watch.update(cx, |watch, cx| watch.leave(cx))).detach();
        cx.spawn_in(window, async move |office, cx| loop {
            cx.background_executor().timer(Duration::from_secs(60)).await;
            if office.update_in(cx, |office, window, cx| office.tick(window, cx)).is_err() { return; }
        }).detach();

        let (projects, hour, visits) = { let (home, place) = (home.read(cx), place.read(cx)); (listed(home, place), hour_now(), place.visit.0) };
        let light = Memo::get(LIGHT, cx).and_then(|light| Light::read(light.as_str()?));
        let data = seen(&watch.read(cx).data, &projects);
        let building = build(&projects, &data.chats);
        let placement = place_all(&building, &data.chats, &Default::default());
        let here = place.read(cx).project.clone();
        // A la vista queda quien te necesita o el proyecto abierto.
        let start = data.chats.iter().find(|chat| chat.mood == Mood::Ask).map(|chat| chat.id.clone()).or_else(|| building.rooms.iter().find(|room| room.project.is_some() && room.project == here).map(|room| room.key.clone()));
        let show = Show { building: building.clone(), chats: data.chats.clone(), placement: placement.clone(), extras: Extras::default(), light: light.unwrap_or_else(|| Light::at(hour)), hour, focus: None, area: Focus::All, names: HashMap::new() };
        let campus = cx.new(|cx| Campus::new(show, start, window, cx));
        cx.subscribe_in(&campus, window, |office, _, said, window, cx| match said {
            Said::Room(key) => { let chat = office.building.room(key).and_then(|room| room.chat.clone()); office.select(match chat { Some(id) => Choice::Chat { id, at: Some(key.clone()) }, None => Choice::Room(key.clone()) }, Some(key.clone()), window, cx); }
            Said::Floor(key) => office.select(Choice::Room(key.clone()), Some(key.clone()), window, cx),
            Said::Chat(id) => office.select(Choice::Chat { id: id.clone(), at: None }, Some(id.clone()), window, cx),
            Said::Ready | Said::Sized => cx.notify(),
        }).detach();
        let ground = campus.read(cx).ground.clone();
        window.focus(&ground, cx);
        let mut office = Self { home, place, watch, campus, data, building, placement, choice: None, content: None, origin: None, area: Focus::All, light, hour, answering: None, visits, card: cx.focus_handle(), card_scroll: ScrollHandle::new(), request_scroll: ScrollHandle::new(), covered: 0. };
        office.refresh(window, cx);
        office
    }

    /// Los controles se apartan de la cabecera mientras asoma: debajo no se verían, y un clic de accesibilidad daría en ella.
    pub fn cover(&mut self, by: f32, cx: &mut Context<Self>) { if self.covered != by { self.covered = by; cx.notify(); } }

    /// Volvió la conexión: lo que se seguía hay que pedirlo otra vez.
    pub fn back(&mut self, cx: &mut Context<Self>) { self.watch.update(cx, |watch, cx| { watch.leave(cx); watch.soon(cx); }); }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hour = hour_now();
        if hour != self.hour { self.hour = hour; self.refresh(window, cx); }
    }

    fn project(&self, id: &str, cx: &App) -> String { self.home.read(cx).projects.iter().find(|project| project.id == id).map_or_else(|| "trex".into(), |project| project.name.clone()) }

    fn chat(&self, id: &str) -> Option<&Chat> { self.data.chats.iter().find(|chat| chat.id == id) }

    /// Vuelve a mirar lo que hay y lo lleva al dibujo y a la ficha.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (projects, here) = { let (home, place) = (self.home.read(cx), self.place.read(cx)); (listed(home, place), place.project.clone()) };
        self.data = seen(&self.watch.read(cx).data, &projects);
        self.building = build(&projects, &self.data.chats);
        // Quien sigue en la misma sala conserva su asiento.
        self.placement = place_all(&self.building, &self.data.chats, &self.placement.spots);
        let before = self.content.as_ref().map(Content::key);
        self.content = self.look_up(cx);
        // Lo que se eligió puede haberse cerrado mientras tanto.
        if self.content.is_none() { self.choice = None; }
        let (bones, lava) = (building::bones(&self.data.chats).2, building::lava(self.data.usage.as_ref().map(|(_, percent)| *percent)));
        let extras = Extras { bones, lava, van: self.data.changes.as_ref().map(|changes| !changes.is_empty()), terminals: self.data.terminals.len(), active: here };
        let show = Show { building: self.building.clone(), chats: self.data.chats.clone(), placement: self.placement.clone(), extras, light: self.light.unwrap_or_else(|| Light::at(self.hour)), hour: self.hour, focus: self.focus(), area: self.area, names: self.names(cx) };
        self.campus.update(cx, |campus, cx| campus.set(show, cx));
        // La petición que se respondió ya no está: los botones vuelven a valer para la siguiente.
        if self.answering.as_ref().is_some_and(|answering| !self.data.chats.iter().any(|chat| chat.need.as_ref().and_then(|need| need.item.as_ref()) == Some(&answering.item))) { self.answering = None; }
        let after = self.content.as_ref().map(Content::key);
        if after != before { self.card_scroll.set_offset(Point::default()); self.request_scroll.set_offset(Point::default()); if after.is_some() { window.focus(&self.card, cx); } }
        cx.notify();
    }

    /// Lo que enseña la ficha.
    fn look_up(&self, cx: &App) -> Option<Content> {
        let named = |id: &str| Project { id: id.into(), name: self.project(id, cx), general: id == GENERAL_ID };
        Some(match self.choice.as_ref()? {
            Choice::Chat { id, .. } => Content::Chat(Box::new(self.chat(id)?.clone())),
            Choice::New { project, .. } => Content::Free(named(project)),
            Choice::Legend => Content::Legend,
            Choice::Room(key) => match self.building.floor(key) {
                Some(floor) => Content::Floor(floor.project.clone()?),
                None => { let room = self.building.room(key)?; match room.kind {
                    RoomKind::Free => Content::Free(named(room.project.as_deref()?)),
                    RoomKind::Den => Content::Den(room.agent?),
                    RoomKind::Canteen => Content::Canteen(self.data.chats.iter().filter(|chat| self.placement.spots.get(&chat.id).is_some_and(|spot| spot.room == *key)).cloned().collect()),
                    RoomKind::Servers => Content::Servers,
                    RoomKind::Lobby => Content::Lobby,
                    RoomKind::Garage => Content::Garage,
                    _ => return None,
                } }
            },
        })
    }

    /// La sala o la planta a la que se acerca la cámara.
    fn focus(&self) -> Option<String> {
        self.content.as_ref()?;
        match self.choice.as_ref()? {
            Choice::Chat { id, at } => at.clone().filter(|key| self.building.room(key).is_some()).or_else(|| self.placement.spots.get(id).map(|spot| spot.room.clone())).or_else(|| self.chat(id).map(|chat| building::den_of(chat.agent))),
            Choice::New { at, .. } => at.clone(),
            Choice::Room(key) => Some(key.clone()),
            Choice::Legend => None,
        }
    }

    fn select(&mut self, choice: Choice, from: Option<String>, window: &mut Window, cx: &mut Context<Self>) { self.origin = from; self.choose(Some(choice), window, cx); }

    fn choose(&mut self, choice: Option<Choice>, window: &mut Window, cx: &mut Context<Self>) { self.choice = choice; self.refresh(window, cx); }

    /// Cierra la ficha y devuelve el foco a la sala desde la que se abrió.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(None, window, cx);
        let campus = self.campus.read(cx);
        let handle = self.origin.take().and_then(|key| campus.handle(&key)).unwrap_or_else(|| campus.ground.clone());
        window.focus(&handle, cx);
    }

    /// Nadie tiene el foco: con él en el edificio, las flechas lo desplazan y Esc cierra la oficina.
    fn ground(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = if self.content.is_some() { self.card.clone() } else { self.campus.read(cx).ground.clone() };
        window.focus(&handle, cx);
    }

    /// Pulsar un proyecto en la barra lateral lleva a su planta; pulsarlo otra vez, también.
    fn visit(&mut self, (count, project): (usize, String), window: &mut Window, cx: &mut Context<Self>) {
        if self.visits == count { return; }
        self.visits = count;
        let key = self.building.floors.iter().find(|floor| floor.sign.is_some() && floor.project.as_ref().is_some_and(|known| known.id == project)).map(|floor| floor.key.clone());
        if let Some(key) = key { self.select(Choice::Room(key.clone()), Some(key), window, cx); }
    }

    fn escape(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() { return; }
        cx.stop_propagation();
        if self.content.is_some() { self.close(window, cx); } else { nav::office(false, cx); }
    }

    /// Contesta un permiso. Los botones quedan parados hasta que la petición desaparece: no se responde dos veces.
    fn answer(&mut self, chat: &str, item: &str, allowed: bool, cx: &mut Context<Self>) {
        self.answering = Some(Answering { item: item.into(), why: None });
        let (item, answer) = (item.to_string(), ask("chat.act", json!({ "chat": chat, "action": { "do": "answer", "item": item, "allowed": allowed, "remember": false, "choices": null } }), cx));
        cx.spawn(async move |office, cx| {
            let Ok(Err(why)) = answer.await else { return };
            let _ = office.update(cx, |office, cx| { office.answering = Some(Answering { item, why: Some(why.into()) }); cx.notify(); });
        }).detach();
        cx.notify();
    }

    // --- Cómo se llama cada sitio ----------------------------------------------------------------

    fn names(&self, cx: &App) -> HashMap<String, SharedString> {
        let floors = self.building.floors.iter().filter_map(|floor| { let project = floor.project.as_ref()?; Some((floor.key.clone(), format!("Planta de {}: {}", project.name, many(self.data.chats.iter().filter(|chat| chat.project == project.id).count(), "un chat", "chats")).into())) });
        self.building.rooms.iter().filter_map(|room| Some((room.key.clone(), self.name(room, cx)?.into()))).chain(floors).collect()
    }

    fn name(&self, room: &Room, cx: &App) -> Option<String> {
        if let Some(chat) = &room.chat { let chat = self.chat(chat)?; return Some(format!("{}. {} en {}. {}", chat.title, product(data::provider_of(chat.agent)), self.project(&chat.project, cx), state_text(chat, now()))); }
        let (done, total, _) = building::bones(&self.data.chats);
        Some(match room.kind {
            RoomKind::Free => format!("Despacho libre en {}", self.project(room.project.as_deref()?, cx)),
            RoomKind::Servers => format!("Servidores: {}", many(self.data.terminals.len(), "una terminal abierta", "terminales abiertas")),
            RoomKind::Den => { let agent = room.agent?; format!("Casa, planta de {}: {}", product(data::provider_of(agent)), many(self.data.chats.iter().filter(|chat| !chat.awake() && chat.agent == agent).count(), "un chat descansa", "chats descansan")) }
            RoomKind::Canteen => "Casa, comedor".into(),
            RoomKind::Lobby => if total > 0 { format!("Vestíbulo: {done} de {total} tareas hechas") } else { "Vestíbulo: sin tareas pendientes".into() },
            RoomKind::Garage => if self.data.changes.as_ref().is_some_and(|changes| !changes.is_empty()) { "Garaje: hay cambios sin confirmar o sin subir".into() } else { "Garaje: sin cambios pendientes".into() },
            _ => return None,
        })
    }

    /// Lo que dice el resumen. Si está vacía porque la barra lateral esconde proyectos, se dice.
    fn summary(&self, cx: &App) -> Summary {
        let mut summary = building::summarize(&self.data.chats);
        if self.data.chats.is_empty() {
            let home = self.home.read(cx);
            let shown = listed(home, self.place.read(cx)).iter().any(|project| !project.general);
            if !shown && home.projects.iter().any(|project| !is_general(&project.id)) { summary.text = "No hay proyectos a la vista. Elige en la barra lateral los que quieras ver aquí.".into(); }
            else if !self.watch.read(cx).data.chats.is_empty() { summary.text = "No hay chats abiertos en los proyectos que ves en la barra lateral.".into(); }
        }
        summary
    }

    // --- Lo que se ve ----------------------------------------------------------------------------

    /// Los controles que flotan arriba.
    fn bar(&self, width: f32, look: Look, cx: &mut Context<Self>) -> Div {
        let (narrow, tiny) = (width <= NARROW, width <= ROW);
        let pill = || div().occlude().flex_none().flex().items_center().h(u(36.)).border_1().border_color(look.border).rounded(u(12.)).bg(look.elevated).text_color(look.text).text_size(u(13.)).font_weight(FontWeight::MEDIUM).whitespace_nowrap();
        let act = |id: &'static str, label: &'static str| press(id, label, look).occlude().justify_center().gap(u(6.)).h(u(36.)).border_color(look.border).rounded(u(12.)).bg(look.elevated).text_color(look.text).text_size(u(13.)).font_weight(FontWeight::MEDIUM).whitespace_nowrap()
            .hover(move |button| button.bg(look.inset).border_color(look.strong));
        let pick = |id: SharedString, name: &'static str, on: bool, marked: bool| press(id, name, look).role(Role::RadioButton).aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).relative().h(u(28.)).px(u(if narrow { 7. } else { 9. })).rounded(u(9.))
            .text_color(if on || marked { look.text } else { look.muted }).when(on, |one| one.bg(look.selected)).hover(move |one| one.text_color(look.text)).child(name)
            // En automático, un punto señala la luz que toca a esta hora.
            .when(marked, |one| one.child(div().absolute().left_0().right_0().bottom(u(-3.)).flex().justify_center().child(div().size(u(4.)).rounded_full().bg(look.text))));
        let areas = pill().id("zona").role(Role::RadioGroup).aria_label("Qué se ve").px(u(3.)).children(AREAS.map(|(area, name)| {
            // Con una ficha abierta no hay ninguna marcada: elegir cualquiera la cierra y vuelve a esa vista.
            pick(format!("zona-{name}").into(), name, self.area == area && self.focus().is_none(), false).on_click(cx.listener(move |office, _, window, cx| { office.area = area; office.choose(None, window, cx); }))
        }));
        let hour = Light::at(self.hour);
        let auto = tip(pick("luz-auto".into(), "Auto", self.light.is_none(), false), format!("Sigue la hora del equipo. Ahora: {}", light_name(hour).to_lowercase())).on_click(cx.listener(|office, _, window, cx| office.wear(None, window, cx)));
        let lights = pill().id("luz").role(Role::RadioGroup).aria_label("Luz").px(u(3.)).child(auto).children(Light::ALL.map(|light| {
            pick(format!("luz-{}", light.id()).into(), light_name(light), self.light == Some(light), self.light.is_none() && light == hour).on_click(cx.listener(move |office, _, window, cx| office.wear(Some(light), window, cx)))
        }));
        let on = matches!(self.content, Some(Content::Legend));
        let help = act("que-significa", "Qué significa").aria_toggled(if on { accesskit::Toggled::True } else { accesskit::Toggled::False }).when(on, |help| help.bg(look.selected)).child(icon("question", 16.))
            .map(|help| if narrow { tip(help, "Qué significa").w(u(36.)) } else { help.px(u(12.)).child("Qué significa") })
            .on_click(cx.listener(move |office, _, window, cx| if on { office.close(window, cx) } else { office.select(Choice::Legend, None, window, cx) }));
        let close = tip(act("cerrar-oficina", "Cerrar la oficina"), "Cerrar la oficina").w(u(36.)).child(icon("close", 16.)).on_click(|_, _, cx| nav::office(false, cx));
        let row = || div().flex().items_center().gap(u(8.));
        let bar = div().absolute().top(u(12. + self.covered)).left(u(12.)).right(u(12.)).flex().flex_col().gap(u(8.));
        // Si no cabe todo en una fila, la vista elegida ya dice dónde estás: el título deja su sitio.
        if tiny { return bar.child(row().child(areas).child(div().flex_1()).child(help).child(close)).child(row().justify_center().child(lights)); }
        bar.child(row().child(pill().id("titulo").role(Role::Heading).aria_label("Oficina").px(u(12.)).text_size(u(14.)).font_weight(FontWeight::SEMIBOLD).child("Oficina")).child(areas).child(div().flex_1()).child(lights).child(help).child(close))
    }

    fn wear(&mut self, light: Option<Light>, window: &mut Window, cx: &mut Context<Self>) {
        self.light = light;
        Memo::set(LIGHT, light.map_or(Value::Null, |light| light.id().into()), cx);
        self.refresh(window, cx);
    }

    /// Los botones de un permiso.
    fn answers(&self, chat: &Chat, look: Look, cx: &mut Context<Self>) -> [Pressable; 2] {
        let item = chat.need.as_ref().and_then(|need| need.item.clone()).unwrap_or_default();
        let busy = self.answering.as_ref().is_some_and(|answering| answering.item == item && answering.why.is_none());
        [("rechazar", "Rechazar", Kind::Plain, false), ("permitir", "Permitir", Kind::Primary, true)].map(|(id, label, kind, allowed)| {
            let (chat, item) = (chat.id.clone(), item.clone());
            off(button(id, label, kind, look), busy).when(!busy, |button| button.on_click(cx.listener(move |office, _, _, cx| office.answer(&chat, &item, allowed, cx))))
        })
    }

    /// Por qué no se pudo responder a lo que pide un chat.
    fn trouble(&self, chat: &Chat, look: Look) -> Option<Stateful<Div>> {
        let why = self.answering.as_ref().filter(|answering| chat.need.as_ref().and_then(|need| need.item.as_ref()) == Some(&answering.item))?.why.clone()?;
        Some(div().id("no-se-respondio").role(Role::Alert).aria_label(why.clone()).text_size(u(13.)).line_height(relative(1.45)).text_color(look.danger).child(why))
    }

    /// El resumen, sobre la calle. Si solo hay una petición y es corta, se lee y se responde aquí mismo.
    fn foot(&self, look: Look, cx: &mut Context<Self>) -> Div {
        let summary = self.summary(cx);
        let asking = summary.mood == Some(Mood::Ask);
        let brief = summary.chat.as_deref().filter(|_| asking).and_then(|id| self.chat(id)).filter(|chat| is_brief(chat) && self.data.chats.iter().filter(|chat| chat.mood == Mood::Ask).count() == 1).cloned();
        let text = match brief.as_ref().and_then(|chat| Some((chat, chat.need.as_ref()?.full.as_ref()?))) {
            Some((chat, full)) => {
                let (before, code) = (format!("«{}» pide permiso para ejecutar ", chat.title), full.clone());
                let run = |len: usize, name: Option<&'static str>| TextRun { len, font: font(name.unwrap_or(crate::look::SANS)), color: look.text, background_color: name.map(|_| look.inset), ..Default::default() };
                let runs = vec![run(before.len(), None), run(code.len(), Some(MONO))];
                let whole = format!("{before}{code}");
                div().id("resumen").role(Role::Status).aria_label(whole.clone()).child(StyledText::new(whole).with_runs(runs))
            }
            None => div().id("resumen").role(Role::Status).aria_label(summary.text.clone()).child(summary.text.clone()),
        };
        let more: Vec<AnyElement> = match (&brief, summary.chat) {
            (Some(chat), _) => self.answers(chat, look, cx).into_iter().map(IntoElement::into_any_element).collect(),
            (None, Some(id)) => vec![button("ver-quien", if asking { "Ver qué pide" } else { "Ver quién" }, Kind::Primary, look).on_click(cx.listener(move |office, _, window, cx| office.select(Choice::Chat { id: id.clone(), at: None }, Some(id.clone()), window, cx))).into_any_element()],
            _ => Vec::new(),
        };
        let trouble = brief.as_ref().and_then(|chat| self.trouble(chat, look));
        div().absolute().left(u(12.)).right(u(12.)).bottom(u(12.)).flex().justify_center().child(div().occlude().min_w_0().max_w_full().min_h(u(40.)).pt(u(4.)).pb(u(4.)).pr(u(5.)).pl(u(13.)).flex().flex_col().justify_center().border_1().border_color(look.border).rounded(u(12.)).bg(look.elevated).text_color(look.text).text_size(u(13.))
            .child(div().flex().flex_wrap().items_center().justify_end().gap(u(8.)).child(text.flex_1().min_w_0().flex_basis(relative(0.)).min_w(u(180.)).pt(u(2.)).pb(u(3.)).pr(u(8.)).line_height(relative(1.4))).children(more)).children(trouble))
    }
}

impl Render for Office {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = Look::of(cx);
        let (size, ready, light) = { let campus = self.campus.read(cx); (campus.size(), campus.ready(), campus.lit()) };
        let width = if size.w > 0. { size.w } else { window.viewport_size().width / window.rem_size() * crate::ui::BASE };
        let loading = (!ready).then(|| {
            let ink: Hsla = rgb(if matches!(light, Light::Morning | Light::Day) { 0x1e1a13 } else { 0xf3ecd9 }).into();
            div().id("abriendo").role(Role::Status).aria_label("Abriendo la oficina…").absolute().inset_0().flex().items_center().justify_center().gap(u(8.)).text_size(u(14.)).text_color(ink).child(scratch("oficina-abre", 11., look.accent_strong, window, cx)).child("Abriendo la oficina…")
        });
        let card = self.content.clone().map(|content| self.card(&content, size, look, window, cx));
        let foot = self.content.is_none().then(|| self.foot(look, cx));
        div().id("oficina").role(Role::Region).aria_label("Oficina").relative().size_full().overflow_hidden().on_key_down(cx.listener(Self::escape))
            .child(self.campus.clone()).children(loading).child(self.bar(width, look, cx)).children(card).children(foot)
    }
}
