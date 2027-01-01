//! La vista de una terminal del servidor. El programa corre allí y sigue aunque se cierre la ventana; aquí llega lo que escribe,
//! `alacritty_terminal` lo convierte en una pantalla, se dibuja y se le manda lo que se teclea. De `src/components/TerminalView.tsx`.
//!
//! La vista llena el sitio que se le dé y de ahí sale cuántas casillas caben: lo que la rodea (el margen, el borde y las esquinas)
//! lo pone quien la coloca.
mod boxes;
mod draw;
mod keys;

use std::cell::RefCell;
use std::ops::{Range, RangeInclusive};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Boundary, Column, Direction, Line, Point as Place, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{viewport_to_point, Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle as Shape, Processor};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarHandle};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use regex::Regex;
use serde_json::{json, Value};
use trex_protocol::{Output, TerminalState};

use crate::console::{Caret, Console};
use crate::link::{ask, screen, turns};
use crate::look::{self, icon, Look, MONO};
use crate::nav;
use crate::over;
use crate::settings::draft::whole;
use crate::shortcuts::{label, pressed, Shortcuts};
use crate::ui::{button, icon_button, press, scratch, shadow, tip, u, Kind};
use draw::{Sheet, Strip};
use keys::Mouse;

/// Cuánto se espera a que el sitio deje de cambiar antes de decírselo al programa, que redibuja entero.
const SETTLE: Duration = Duration::from_millis(120);
const BLINK: Duration = Duration::from_millis(600);
/// Cada cuánto avanza una fila al seleccionar más allá del borde.
const PULL: Duration = Duration::from_millis(40);
/// Lo que recorre una muesca de la rueda, que llega como tres líneas: lo mismo que en la app web.
const NOTCH: f32 = 100. / 3.;

/// Los números de los seguimientos: uno por cada vez que se sigue una terminal, sin repetir en toda la ventana.
static STREAMS: AtomicU64 = AtomicU64::new(1);

/// Lo que cuenta `alacritty_terminal` mientras lee: sobre todo, lo que hay que contestar al programa.
#[derive(Clone, Default)]
struct Ear(Rc<RefCell<Vec<Event>>>);
impl EventListener for Ear { fn send_event(&self, event: Event) { self.0.borrow_mut().push(event); } }

#[derive(Clone, Copy, PartialEq, Debug)]
struct Grid { columns: usize, lines: usize }

impl Dimensions for Grid {
    fn total_lines(&self) -> usize { self.lines }
    fn screen_lines(&self) -> usize { self.lines }
    fn columns(&self) -> usize { self.columns }
}

/// Lo que sabe de la terminal su barra de desplazamiento. Se mueve por filas enteras: el sitio exacto se le pone al dibujar.
#[derive(Clone, Default)]
struct Rail(Rc<RefCell<Track>>);
#[derive(Default)]
struct Track { area: Bounds<Pixels>, content: Pixels, offset: Pixels, wanted: bool }

impl ScrollbarHandle for Rail {
    fn viewport_bounds(&self) -> Bounds<Pixels> { self.0.borrow().area }
    fn offset(&self) -> Point<Pixels> { point(px(0.), self.0.borrow().offset) }
    fn set_offset(&self, offset: Point<Pixels>) { let mut track = self.0.borrow_mut(); (track.offset, track.wanted) = (offset.y, true); }
    fn content_size(&self) -> Size<Pixels> { let track = self.0.borrow(); size(track.area.size.width, track.content) }
}

/// Qué se está haciendo con el botón del ratón apretado.
#[derive(Clone, Copy, PartialEq)]
enum Held { Selecting, Telling(MouseButton) }

struct Search { input: Entity<InputState>, finder: Option<RegexSearch>, /** Lo seleccionado es lo encontrado. */ found: bool, _typed: Subscription }

/// Lo que se calcula al colocar la vista y hace falta para pintarla.
struct Painting { sheet: Sheet, picture: draw::Picture, marks: Vec<Strip>, edges: Vec<Strip>, caret: Option<(usize, usize, usize, CursorShape, f32)>, composing: String, hitbox: Hitbox }

pub struct Terminal {
    id: String,
    focus: FocusHandle,
    term: Term<Ear>,
    parser: Processor,
    ear: Ear,
    console: Console,
    cell: Size<Pixels>,
    /// Lo que cabe en la vista; la pantalla mide lo que diga el servidor, que puede atender a varias ventanas.
    fits: Option<Grid>,
    /// Dónde empieza la primera fila a la vista.
    origin: Point<Pixels>,
    state: TerminalState,
    /// Por qué no se pudo seguir.
    trouble: Option<SharedString>,
    /// Ya se vio que terminó y se quiere ver lo que dejó.
    aside: bool,
    turn: u64,
    stream: u64,
    reading: Option<Task<()>>,
    sizing: Option<Task<()>>,
    syncing: Option<Task<()>>,
    blinking: Option<Task<()>>,
    pulling: Option<Task<()>>,
    lit: bool,
    /// Lo que se está componiendo en el teclado.
    composing: String,
    wheel: f32,
    held: Option<Held>,
    /// La última casilla que se le contó al programa.
    told: Option<(usize, usize)>,
    /// El enlace bajo el puntero y dónde está.
    link: Option<(Match, String)>,
    search: Option<Search>,
    rail: Rail,
    _watching: Vec<Subscription>,
}

impl Terminal {
    /// La vista de la terminal `id` de [`crate::home::Home::chats`]. Empieza a seguirla en cuanto sabe cuánto sitio tiene.
    pub fn new(id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        bind(cx);
        let (focus, ear, console) = (cx.focus_handle(), Ear::default(), Console::of(cx));
        let mut turn = turns(&id, cx);
        cx.spawn(async move |terminal, cx| loop {
            let now = *turn.borrow_and_update();
            if terminal.update(cx, |terminal, cx| if terminal.turn != now { terminal.turn = now; terminal.follow(cx); }).is_err() || turn.changed().await.is_err() { return; }
        }).detach();
        let watching = vec![
            cx.on_focus_in(&focus, window, |terminal, _, cx| terminal.focused(true, cx)),
            cx.on_focus_out(&focus, window, |terminal, _, _, cx| terminal.focused(false, cx)),
            cx.on_release(|terminal, cx| terminal.leave(cx)),
        ];
        Self {
            id, focus, term: Term::new(config(&console), &Grid { columns: 80, lines: 24 }, ear.clone()), parser: Processor::new(), ear, cell: console.cell(cx), console, fits: None, origin: Point::default(),
            state: TerminalState::Starting, trouble: None, aside: false, turn: 0, stream: 0, reading: None, sizing: None, syncing: None, blinking: None, pulling: None, lit: true, composing: String::new(), wheel: 0.,
            held: None, told: None, link: None, search: None, rail: Rail::default(), _watching: watching,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) { window.focus(&self.focus, cx); }

    // --- Con el servidor -------------------------------------------------------------------------

    fn follow(&mut self, cx: &mut Context<Self>) {
        let (Some(grid), 1..) = (self.fits, self.turn) else { return };
        self.leave(cx);
        self.stream = STREAMS.fetch_add(1, Ordering::Relaxed);
        self.trouble = None;
        let mut written = screen(self.stream, cx);
        let answer = ask("terminal.follow", json!({ "terminal": self.id, "stream": self.stream, "cols": grid.columns, "rows": grid.lines }), cx);
        self.reading = Some(cx.spawn(async move |terminal, cx| {
            if let Ok(Err(error)) = answer.await {
                // Si se cortó la conexión, se vuelve a pedir en cuanto la haya.
                let _ = terminal.update(cx, |terminal, cx| if terminal.turn > 0 { terminal.trouble = Some(error.into()); cx.notify(); });
                return;
            }
            while let Some(first) = written.recv().await {
                // Lo que llega junto se pinta junto.
                let mut batch = vec![first];
                while let Ok(more) = written.try_recv() { batch.push(more); }
                if terminal.update(cx, |terminal, cx| terminal.hear(batch, cx)).is_err() { return; }
            }
        }));
    }

    fn leave(&mut self, cx: &App) { let stream = std::mem::take(&mut self.stream); if stream > 0 { self.tell_server("terminal.unfollow", json!({ "stream": stream }), cx); } }

    /// Lo que se le dice sin esperar respuesta: si la terminal ya no está o se cortó la conexión, se sabrá por otro lado.
    fn tell_server(&self, method: &'static str, mut params: Value, cx: &App) {
        params["terminal"] = json!(self.id);
        drop(ask(method, params, cx));
    }

    fn hear(&mut self, batch: Vec<Output>, cx: &mut Context<Self>) {
        let (mut seen, stream) = (0, self.stream);
        for output in batch.into_iter().filter(|output| output.stream == stream) {
            let grid = Grid { columns: output.cols.max(2) as usize, lines: output.rows.max(1) as usize };
            if output.fresh {
                (self.term, self.parser) = (Term::new(config(&self.console), &grid, self.ear.clone()), Processor::new());
                (self.syncing, self.held) = (None, None);
            } else if (self.term.columns(), self.term.screen_lines()) != (grid.columns, grid.lines) { self.term.resize(grid); }
            self.parser.advance(&mut self.term, &output.data);
            self.answer(output.answers, cx);
            if let Some(state) = output.state { if state != self.state { self.aside = false; } self.state = state; }
            seen = output.seen;
        }
        if seen > 0 { self.tell_server("terminal.seen", json!({ "stream": self.stream, "seen": seen }), cx); }
        self.link = None;
        self.wait_for_the_rest(cx);
        cx.notify();
    }

    /// Un programa puede pedir que no se pinte hasta que termine una pantalla. Si no termina, se pinta lo que haya.
    fn wait_for_the_rest(&mut self, cx: &mut Context<Self>) {
        self.syncing = self.parser.sync_timeout().sync_timeout().map(|end| cx.spawn(async move |terminal, cx| {
            cx.background_executor().timer(end.saturating_duration_since(std::time::Instant::now())).await;
            let _ = terminal.update(cx, |terminal, cx| { terminal.parser.stop_sync(&mut terminal.term); terminal.answer(true, cx); cx.notify(); });
        }));
    }

    /// Contesta a lo que pregunta el programa, si esta ventana es la que lo atiende.
    fn answer(&mut self, mine: bool, cx: &App) {
        for event in self.ear.0.take() {
            let text = match event {
                Event::PtyWrite(text) => text,
                Event::ColorRequest(at, write) => write(draw::told(at, self.term.colors(), Look::of(cx))),
                Event::TextAreaSizeRequest(write) => write(WindowSize { num_lines: self.term.screen_lines() as u16, num_cols: self.term.columns() as u16, cell_width: f32::from(self.cell.width) as u16, cell_height: f32::from(self.cell.height) as u16 }),
                _ => continue,
            };
            // Puede preguntar nada más arrancar, antes de que se sepa que ya está en marcha.
            if mine { self.send(text, cx); }
        }
    }

    fn send(&self, data: String, cx: &App) { if self.turn > 0 && !data.is_empty() { self.tell_server("terminal.write", json!({ "data": data }), cx); } }

    fn write(&self, data: String, cx: &App) { if self.state == TerminalState::Running { self.send(data, cx); } }

    /// Lo que teclea la persona: además, vuelve a lo último si estaba mirando más arriba.
    fn typed(&mut self, data: String, cx: &mut Context<Self>) {
        self.term.scroll_display(Scroll::Bottom);
        (self.term.selection, self.link) = (None, None);
        self.write(data, cx);
        self.glow(cx);
        cx.notify();
    }

    fn restart(&mut self, cx: &mut Context<Self>) {
        if self.trouble.take().is_some() { self.follow(cx); } else { over::report(ask("terminal.restart", json!({ "terminal": self.id }), cx), cx); }
        cx.notify();
    }

    // --- El sitio y el foco ----------------------------------------------------------------------

    /// Coloca la pantalla en su sitio y, si cabe otra cosa, se lo dice al servidor.
    fn fit(&mut self, area: Bounds<Pixels>, look: Look, window: &Window, cx: &mut Context<Self>) {
        let (scale, radius) = (window.scale_factor(), look.frame.radius as f32);
        let snap = |length: Pixels| px((f32::from(length) * scale + 0.01).floor() / scale);
        let around = point(px((radius * 0.9).max(14.)), px((radius * 0.8).max(12.)));
        let console = { let mut console = Console::of(cx); console.size *= look::zoom(cx) as f32 / 100.; console };
        if console != self.console { self.term.set_options(config(&console)); self.console = console; self.glow(cx); }
        let cell = self.console.cell(cx);
        self.cell = size(snap(cell.width), snap(cell.height));
        let room = area.size - size(around.x * 2., around.y * 2.);
        if room.width < px(16.) || room.height < px(16.) { return; }
        let grid = Grid { columns: ((room.width / self.cell.width) as usize).max(2), lines: ((room.height / self.cell.height) as usize).max(2) };
        let (screen, all) = (self.term.grid(), self.term.screen_lines());
        // Si la pantalla es más alta que el sitio, porque la usa otra ventana o aún no se ha ajustado, se ve lo último que hay escrito.
        let empty = if screen.display_offset() > 0 { 0 } else { (screen.cursor.point.line.0 + 1..all as i32).rev().take_while(|line| screen[Line(*line)].is_clear()).count() };
        let lift = self.cell.height * all.saturating_sub(grid.lines + empty) as f32;
        self.origin = point(snap(area.left() + around.x), snap(area.top() + around.y) - lift);
        let (above, history) = (screen.history_size() - screen.display_offset(), screen.history_size());
        *self.rail.0.borrow_mut() = Track { area, content: area.size.height + self.cell.height * history as f32, offset: -self.cell.height * above as f32, wanted: false };
        match self.fits.replace(grid) { None => self.follow(cx), Some(before) if before != grid => self.resize_soon(cx), _ => {} }
    }

    fn resize_soon(&mut self, cx: &mut Context<Self>) {
        self.sizing = Some(cx.spawn(async move |terminal, cx| { cx.background_executor().timer(SETTLE).await; let _ = terminal.update(cx, |terminal, cx| terminal.resize(cx)); }));
    }

    fn resize(&self, cx: &App) { if let (Some(grid), 1..) = (self.fits, self.stream) { self.tell_server("terminal.resize", json!({ "cols": grid.columns, "rows": grid.lines }), cx); } }

    /// La terminal mide lo que la ventana desde la que se usa: al volver a esta, se ajusta a ella.
    fn claim(&self, cx: &App) { if self.fits.is_some_and(|grid| (grid.columns, grid.lines) != (self.term.columns(), self.term.screen_lines())) { self.resize(cx); } }

    fn focused(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.term.mode().contains(TermMode::FOCUS_IN_OUT) { self.write(if on { "\x1b[I" } else { "\x1b[O" }.into(), cx); }
        if on { self.claim(cx); self.glow(cx); } else { (self.blinking, self.lit) = (None, true); self.composing.clear(); }
        cx.notify();
    }

    /// El cursor se ve entero al usar la terminal y luego parpadea.
    fn glow(&mut self, cx: &mut Context<Self>) {
        self.lit = true;
        let blinks = if self.console.caret.is_some() { self.console.blink } else { self.term.cursor_style().blinking };
        self.blinking = (blinks && !cx.reduce_motion()).then(|| cx.spawn(async move |terminal, cx| loop {
            cx.background_executor().timer(BLINK).await;
            if terminal.update(cx, |terminal, cx| { terminal.lit = !terminal.lit; cx.notify(); }).is_err() { return; }
        }));
    }

    // --- Teclado y portapapeles ------------------------------------------------------------------

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (stroke, held) = (&event.keystroke, event.keystroke.modifiers);
        let shortcuts = nav::home(cx).map(|home| Shortcuts::read(&home.settings.rest)).unwrap_or_default();
        let only_shift = held.shift && !held.control && !held.alt;
        if pressed(stroke).is_some_and(|key| key == shortcuts.paste) || (stroke.key == "v" && held.control && held.shift && !held.alt) || (stroke.key == "insert" && only_shift) {
            if !event.is_held { self.paste(cx); }
        } else {
            match (shortcuts.action(stroke), stroke.key.as_str()) {
                (Some("terminalSearch"), _) => self.open_search(window, cx),
                (Some("copySelection"), _) => self.copy(cx),
                (_, "insert") if held.control && !held.shift && !held.alt => self.copy(cx),
                (_, "pageup") if only_shift => self.scroll(Scroll::PageUp, cx),
                (_, "pagedown") if only_shift => self.scroll(Scroll::PageDown, cx),
                // Lo demás (letras, tildes, AltGr) llega como texto por `EntityInputHandler`.
                _ => match keys::special(stroke, *self.term.mode()) { Some(data) if self.composing.is_empty() => self.typed(data, cx), _ => return },
            }
        }
        cx.stop_propagation();
    }

    fn paste(&mut self, cx: &mut Context<Self>) { if let Some(item) = cx.read_from_clipboard() { self.insert(item, cx); } }

    fn insert(&mut self, item: ClipboardItem, cx: &mut Context<Self>) {
        match item.text().filter(|text| !text.is_empty()) {
            Some(text) => self.typed(keys::pasted(&text, *self.term.mode()), cx),
            None if item.entries().iter().any(|entry| matches!(entry, ClipboardEntry::Image(_))) => over::say("Las imágenes se pueden pegar en sesiones de Claude Code o Codex.", cx),
            None => {}
        }
    }

    fn copy(&self, cx: &mut App) { if let Some(text) = self.term.selection_to_string().filter(|text| !text.is_empty()) { cx.write_to_clipboard(ClipboardItem::new_string(text)); } }

    // --- Ratón -----------------------------------------------------------------------------------

    /// La casilla que hay en un punto de la ventana, contando desde la primera a la vista, y en qué mitad cae.
    fn spot(&self, at: Point<Pixels>) -> (usize, usize, Side) {
        let at = at - self.origin;
        let within = |at: f32, count: usize| (at.max(0.) as usize).min(count - 1);
        let across = at.x / self.cell.width;
        let column = within(across, self.term.columns());
        (within(at.y / self.cell.height, self.term.screen_lines()), column, if across - column as f32 > 0.5 { Side::Right } else { Side::Left })
    }

    fn place(&self, line: usize, column: usize) -> Place { viewport_to_point(self.term.grid().display_offset(), Place::new(line, Column(column))) }

    /// Se lo cuenta al programa si lo pidió. Con mayúsculas el ratón es de la terminal.
    fn told(&mut self, event: Mouse, at: Point<Pixels>, held: Modifiers, cx: &App) -> bool {
        let (line, column, _) = self.spot(at);
        let Some(report) = keys::mouse(event, column, line, held, *self.term.mode()).filter(|_| !held.shift) else { return false };
        if !matches!(event, Mouse::Move(_)) || self.told != Some((line, column)) { self.write(report, cx); }
        self.told = Some((line, column));
        true
    }

    fn down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
        self.claim(cx);
        if self.told(Mouse::Down(event.button), event.position, event.modifiers, cx) { self.held = Some(Held::Telling(event.button)); return; }
        if event.button != MouseButton::Left { return; }
        let (line, column, side) = self.spot(event.position);
        let place = self.place(line, column);
        match &mut self.term.selection {
            Some(selection) if event.modifiers.shift && event.click_count == 1 => selection.update(place, side),
            selection => {
                let kind = match event.click_count { 0 | 1 if event.modifiers.alt => SelectionType::Block, 0 | 1 => SelectionType::Simple, 2 => SelectionType::Semantic, _ => SelectionType::Lines };
                *selection = Some(Selection::new(kind, place, side));
            }
        }
        if let Some(search) = &mut self.search { search.found = false; }
        self.held = Some(Held::Selecting);
        cx.notify();
    }

    fn moved(&mut self, event: &MouseMoveEvent, over: bool, cx: &mut Context<Self>) {
        match self.held {
            Some(Held::Telling(button)) => { self.told(Mouse::Move(Some(button)), event.position, event.modifiers, cx); }
            Some(Held::Selecting) => {
                self.stretch(event.position, cx);
                let (top, bottom) = (self.origin.y, self.origin.y + self.cell.height * self.term.screen_lines() as f32);
                let by = if event.position.y < top { 1 } else if event.position.y > bottom { -1 } else { 0 };
                let at = event.position;
                self.pulling = (by != 0).then(|| cx.spawn(async move |terminal, cx| loop {
                    cx.background_executor().timer(PULL).await;
                    if terminal.update(cx, |terminal, cx| { terminal.scroll(Scroll::Delta(by), cx); terminal.stretch(at, cx); }).is_err() { return; }
                }));
            }
            None => {
                if over { self.told(Mouse::Move(None), event.position, event.modifiers, cx); }
                let link = over.then(|| self.link_at(event.position)).flatten();
                if link != self.link { self.link = link; cx.notify(); }
            }
        }
    }

    /// Lleva la selección hasta el puntero.
    fn stretch(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (line, column, side) = self.spot(at);
        let place = self.place(line, column);
        if let Some(selection) = &mut self.term.selection { selection.update(place, side); cx.notify(); }
    }

    fn up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        self.pulling = None;
        match self.held.take() {
            Some(Held::Telling(button)) => { self.told(Mouse::Up(button), event.position, event.modifiers, cx); }
            Some(Held::Selecting) => {
                if self.term.selection.as_ref().is_some_and(Selection::is_empty) { self.term.selection = None; }
                if nav::home(cx).is_some_and(|home| whole(home).get("copyOnSelect") == Some(&Value::Bool(true))) { self.copy(cx); }
                cx.notify();
            }
            None => return,
        }
        // Un enlace se abre al pulsarlo, no al acabar de seleccionar encima.
        if event.button == MouseButton::Left && event.click_count == 1 && self.term.selection.is_none() { if let Some((_, address)) = self.link_at(event.position) { cx.open_url(&address); } }
    }

    fn rolled(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        self.wheel += event.delta.pixel_delta(px(NOTCH)).y / self.cell.height;
        let lines = self.wheel.trunc();
        self.wheel -= lines;
        if lines == 0. { return; }
        let mode = *self.term.mode();
        if self.told(Mouse::Wheel(lines > 0.), event.position, event.modifiers, cx) { return; }
        // Un programa a pantalla completa no deja historial: la rueda mueve lo que él enseña.
        if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) && !event.modifiers.shift {
            let key = format!("\x1b{}{}", if mode.contains(TermMode::APP_CURSOR) { 'O' } else { '[' }, if lines > 0. { 'A' } else { 'B' });
            return self.write(key.repeat(lines.abs() as usize), cx);
        }
        self.scroll(Scroll::Delta(lines as i32), cx);
    }

    fn scroll(&mut self, by: Scroll, cx: &mut Context<Self>) { self.term.scroll_display(by); self.link = None; cx.notify(); }

    /// El enlace que hay en un punto: el que marcó el programa o una dirección escrita, aunque siga en la fila de abajo.
    fn link_at(&self, at: Point<Pixels>) -> Option<(Match, String)> {
        let inside = Bounds::new(self.origin, size(self.cell.width * self.term.columns() as f32, self.cell.height * self.term.screen_lines() as f32));
        if !inside.contains(&at) { return None; }
        let (line, column, _) = self.spot(at);
        link(&self.term, self.place(line, column))
    }

    // --- Buscar ----------------------------------------------------------------------------------

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Buscar…"));
            let typed = cx.subscribe_in(&input, window, |terminal, input, event, _, cx| match event {
                InputEvent::Change => {
                    let text = input.read(cx).value();
                    if let Some(search) = &mut terminal.search { search.finder = finder(&text); }
                    terminal.term.selection = None;
                    terminal.find(true, cx);
                }
                InputEvent::PressEnter { shift, .. } => terminal.find(!shift, cx),
                _ => {}
            });
            self.search = Some(Search { input, finder: None, found: false, _typed: typed });
        }
        if let Some(search) = &self.search { search.input.update(cx, |input, cx| input.focus(window, cx)); }
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.take().is_some_and(|search| search.found) { self.term.selection = None; }
        self.focus(window, cx);
        cx.notify();
    }

    /// Va al siguiente o al anterior, y al llegar al final sigue por el principio.
    fn find(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(search) = &mut self.search else { return };
        let found = search.finder.as_mut().and_then(|finder| next(&self.term, finder, forward));
        search.found = found.is_some();
        if let Some(found) = found {
            let mut selection = Selection::new(SelectionType::Simple, *found.start(), Side::Left);
            selection.update(*found.end(), Side::Right);
            self.term.selection = Some(selection);
            self.term.scroll_to_point(*found.start());
        }
        cx.notify();
    }

    // --- Lo que se ve ----------------------------------------------------------------------------

    fn paint(&mut self, area: Bounds<Pixels>, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Painting {
        self.fit(area, look, window, cx);
        let active = self.focus.is_focused(window);
        let content = self.term.renderable_content();
        let (offset, cursor, selection) = (content.display_offset as i32, content.cursor, content.selection);
        let shape = match (cursor.shape, self.console.caret) {
            (CursorShape::Hidden, _) => CursorShape::Hidden,
            _ if !active => CursorShape::HollowBlock,
            (_, Some(Caret::Block)) => CursorShape::Block,
            (_, Some(Caret::Bar(_))) => CursorShape::Beam,
            (_, Some(Caret::Underline)) => CursorShape::Underline,
            (shape, None) => shape,
        };
        let shown = shape != CursorShape::Hidden && self.lit;
        let picture = draw::picture(&self.term, (shown && shape == CursorShape::Block && self.composing.is_empty()).then_some(cursor.point), look);
        let (columns, lines) = (self.term.columns(), self.term.screen_lines());
        let (mut marks, mut edges) = (Vec::new(), Vec::new());
        let ink = match (&self.search, look.dark) { (Some(search), _) if search.found => draw::caret(look).opacity(0.45), (_, true) => white().opacity(if active { 0.19 } else { 0.1 }), (_, false) => black().opacity(if active { 0.14 } else { 0.07 }) };
        let mark = |range: RangeInclusive<Place>, block: bool, ink: Hsla, strips: &mut Vec<Strip>| for line in 0..lines {
            let at = Line(line as i32 - offset);
            if !(range.start().line..=range.end().line).contains(&at) { continue; }
            let from = if block || at == range.start().line { range.start().column.0 } else { 0 };
            let to = if block || at == range.end().line { range.end().column.0 } else { columns - 1 };
            if from <= to { strips.push((line, from..to + 1, ink)); }
        };
        if let Some(search) = &mut self.search { if let Some(finder) = &mut search.finder { for found in visible(&self.term, finder) { mark(found, false, draw::caret(look), &mut edges); } } }
        if let Some(range) = selection { mark(range.start..=range.end, range.is_block, ink, &mut marks); }
        if let Some((range, _)) = &self.link { mark(range.clone(), false, transparent_black(), &mut marks); }
        let caret = usize::try_from(cursor.point.line.0 + offset).ok().filter(|line| shown && *line < lines).map(|line| {
            let wide = 1 + usize::from(self.term.grid()[cursor.point].flags.contains(Flags::WIDE_CHAR));
            (line, cursor.point.column.0, wide, shape, if let Some(Caret::Bar(thick)) = self.console.caret { thick as f32 } else { 1. })
        });
        let sheet = Sheet { origin: self.origin, cell: self.cell, font: Font { features: FontFeatures::disable_ligatures(), ..font(self.console.font.clone()) }, size: self.console.size };
        Painting { sheet, picture, marks, edges, caret, composing: self.composing.clone(), hitbox: window.insert_hitbox(area, HitboxBehavior::Normal) }
    }

    /// Dónde está el cursor, para lo que ponga encima el teclado del sistema.
    fn caret_bounds(&self) -> Bounds<Pixels> {
        let at = self.term.grid().cursor.point;
        Bounds::new(self.origin + point(self.cell.width * at.column.0 as f32, self.cell.height * at.line.0.max(0) as f32), self.cell)
    }

    fn search_bar(&self, search: &Search, look: Look, cx: &mut Context<Self>) -> impl IntoElement {
        let step = |id: &'static str, mark: &'static str, name: &'static str, help: &'static str| {
            tip(press(id, name, look), help).justify_center().size(u(28.)).rounded(u(8.)).text_color(look.muted).hover(move |step| step.bg(look.hover).text_color(look.text)).child(icon(mark, 14.))
        };
        div().absolute().top(u(14.)).right(u(16.)).occlude().flex().items_center().gap(u(2.)).p(u(4.)).rounded(u(16.)).border_1().border_color(look.border).bg(look.elevated).shadow(shadow(look))
            .on_key_down(cx.listener(|terminal, event: &KeyDownEvent, window, cx| if event.keystroke.key == "escape" { terminal.close_search(window, cx); cx.stop_propagation(); }))
            .child(div().w(u(190.)).h(u(28.)).px(u(8.)).flex().items_center().rounded(u(12.)).bg(look.inset).child(Input::new(&search.input).appearance(false).bordered(false).p_0().h(u(26.)).font_family(MONO).text_size(u(12.)).text_color(look.text).aria_label("Buscar en el terminal")))
            .child(step("terminal-anterior", "arrow-up", "Resultado anterior", "Anterior (Shift+Enter)").on_click(cx.listener(|terminal, _, _, cx| terminal.find(false, cx))))
            .child(step("terminal-siguiente", "arrow-down", "Resultado siguiente", "Siguiente (Enter)").on_click(cx.listener(|terminal, _, _, cx| terminal.find(true, cx))))
            .child(step("terminal-cerrar-busqueda", "close", "Cerrar búsqueda", "Cerrar (Esc)").on_click(cx.listener(|terminal, _, window, cx| terminal.close_search(window, cx))))
    }

    /// Lo que tapa la pantalla: que está arrancando o cómo acabó. Quitado de en medio, queda una etiqueta abajo.
    fn cover(&self, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let failed = |why: &str| (SharedString::from("No se pudo iniciar el proceso"), Some(SharedString::from(why.to_string())), "Reintentar", SharedString::from("error al iniciar · ver detalle"));
        let (title, why, again, chip) = match (&self.trouble, &self.state) {
            (Some(why), _) => failed(why),
            (_, TerminalState::Failed { error }) => failed(error),
            (_, TerminalState::Exited { code }) => {
                let known = (*code >= 0).then(|| format!("código {code}"));
                (format!("Proceso finalizado · {}", known.as_deref().unwrap_or("sin código de salida")).into(), None, "Reiniciar", format!("proceso terminado ({})", known.as_deref().unwrap_or("sin código")).into())
            }
            (_, TerminalState::Running) => return None,
            (_, TerminalState::Starting) => (SharedString::from("Iniciando terminal…"), None, "", SharedString::default()),
        };
        if self.aside {
            return Some(press("terminal-estado", chip.clone(), look).absolute().bottom(u(20.)).right(u(20.)).occlude().px(u(10.)).py(u(4.)).rounded_full().border_color(look.border).bg(look.elevated).text_size(u(12.)).text_color(look.muted).hover(move |chip| chip.text_color(look.text))
                .child(chip).on_click(cx.listener(|terminal, _, _, cx| { terminal.aside = false; cx.notify(); })).into_any_element());
        }
        let card = div().max_w(u(460.)).p(u(24.)).flex().flex_col().items_center().gap(u(12.)).rounded(u(18.)).border_1().border_color(if why.is_some() { look.danger_tint.edge } else { look.border }).bg(look.elevated).shadow(shadow(look));
        let card = if again.is_empty() { card.flex_row().child(scratch("terminal-arranca", 18., look.accent_strong, window, cx)).child(title) } else {
            card.child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .children(why.map(|why| div().font_family(MONO).text_size(u(12.)).text_color(look.danger).text_center().child(why)))
                .child(div().flex().gap(u(8.))
                    .child(button("terminal-reiniciar", again, Kind::Primary, look).on_click(cx.listener(|terminal, _, window, cx| { terminal.restart(cx); terminal.focus(window, cx); })))
                    .child(button("terminal-ver", "Ver salida", Kind::Ghost, look).on_click(cx.listener(|terminal, _, window, cx| { terminal.aside = true; terminal.focus(window, cx); cx.notify(); }))))
        };
        Some(div().id("terminal-aviso").role(Role::Status).absolute().inset_0().occlude().p(u(16.)).flex().items_center().justify_center().bg(look.app.opacity(0.7)).text_size(u(13.)).child(card).into_any_element())
    }
}

impl Focusable for Terminal { fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() } }

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, terminal, focus) = (Look::of(cx), cx.entity(), self.focus.clone());
        // La barra pide un sitio en píxeles; la pantalla va por filas enteras.
        let wanted = { let mut track = self.rail.0.borrow_mut(); std::mem::take(&mut track.wanted).then_some(-track.offset / self.cell.height) };
        if let Some(above) = wanted { let grid = self.term.grid(); let to = grid.history_size() as i32 - above.round() as i32 - grid.display_offset() as i32; self.scroll(Scroll::Delta(to), cx); }
        let keys = nav::home(cx).map(|home| Shortcuts::read(&home.settings.rest)).unwrap_or_default();
        let find = format!("Buscar en el terminal ({})", label(keys.get("terminalSearch")));
        let cover = self.cover(look, window, cx);
        div().relative().size_full().overflow_hidden().bg(look.app).text_color(look.text).group("terminal")
            .child(div().id("terminal").key_context("Terminal").role(Role::Terminal).aria_label("Terminal").track_focus(&self.focus).size_full()
                .on_key_down(cx.listener(|terminal, event, window, cx| terminal.key(event, window, cx)))
                .child(canvas(
                    { let terminal = terminal.clone(); move |area, window, cx| terminal.update(cx, |terminal, cx| terminal.paint(area, look, window, cx)) },
                    move |area, painting, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(area, terminal.clone()), cx);
                        listen(&terminal, painting.hitbox.clone(), window);
                        let (linked, telling) = { let terminal = terminal.read(cx); (terminal.link.is_some(), terminal.term.mode().intersects(TermMode::MOUSE_MODE)) };
                        window.set_cursor_style(if linked { CursorStyle::PointingHand } else if telling { CursorStyle::Arrow } else { CursorStyle::IBeam }, &painting.hitbox);
                        draw_all(painting, look, window, cx);
                    }).size_full()))
            .child(Scrollbar::vertical(&self.rail))
            .when(self.search.is_none(), |view| view.child(icon_button("terminal-buscar", "search", find, 28., look).absolute().top(u(14.)).right(u(16.)).occlude().border_color(look.border).bg(look.surface).text_color(look.dim)
                .opacity(0.).group_hover("terminal", |button| button.opacity(1.)).focus_visible(move |button| button.opacity(1.).border_color(look.accent_strong)).on_click(cx.listener(|terminal, _, window, cx| terminal.open_search(window, cx)))))
            .children(cover)
            .when_some(self.search.as_ref(), |view, search| view.child(self.search_bar(search, look, cx)))
    }
}

/// El ratón se escucha en toda la ventana: una selección sigue aunque el puntero se salga.
fn listen(terminal: &Entity<Terminal>, hitbox: Hitbox, window: &mut Window) {
    let (view, over) = (terminal.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| if phase.bubble() && over.is_hovered(window) { view.update(cx, |terminal, cx| terminal.down(event, window, cx)); });
    let (view, over) = (terminal.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| if phase.bubble() { let over = over.is_hovered(window); view.update(cx, |terminal, cx| terminal.moved(event, over, cx)); });
    let view = terminal.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| if phase.bubble() { view.update(cx, |terminal, cx| terminal.up(event, cx)); });
    let view = terminal.clone();
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| if phase.bubble() && hitbox.should_handle_scroll(window) { view.update(cx, |terminal, cx| terminal.rolled(event, cx)); cx.stop_propagation(); });
}

fn draw_all(painting: Painting, look: Look, window: &mut Window, cx: &mut App) {
    let Painting { sheet, mut picture, marks, edges, caret, composing, .. } = painting;
    sheet.fill(std::mem::take(&mut picture.backs), window);
    // La única tira sin color es la del enlace, que se subraya.
    let (links, marks): (Vec<Strip>, Vec<Strip>) = marks.into_iter().partition(|(.., color)| color.a == 0.);
    sheet.fill(marks, window);
    for (line, columns, color) in edges { window.paint_quad(outline(sheet.cells(line, columns), color, BorderStyle::Solid)); }
    let ink = draw::caret(look);
    let part = |from: Point<Pixels>, wide: Pixels, high: Pixels| fill(Bounds::new(from, size(wide, high)), ink);
    let place = caret.map(|(line, column, wide, shape, thick)| (sheet.cells(line, column..column + wide), shape, thick));
    if let Some((bounds, CursorShape::Block, _)) = place { window.paint_quad(fill(bounds, ink)); }
    sheet.draw(picture, window, cx);
    match place {
        Some((bounds, CursorShape::Beam, thick)) => window.paint_quad(part(bounds.origin, px(thick), bounds.size.height)),
        Some((bounds, CursorShape::Underline, _)) => window.paint_quad(part(bounds.bottom_left() - point(px(0.), px(2.)), bounds.size.width, px(2.))),
        Some((bounds, CursorShape::HollowBlock, _)) => window.paint_quad(outline(bounds, ink, BorderStyle::Solid)),
        _ => {}
    }
    for (line, columns, _) in links { let bounds = sheet.cells(line, columns); window.paint_quad(fill(Bounds::new(bounds.bottom_left() - point(px(0.), px(1.)), size(bounds.size.width, px(1.))), look.text)); }
    if let (Some((line, column, ..)), false) = (caret, composing.is_empty()) {
        let piece = draw::composing(&composing, line, column, look);
        let wide = composing.chars().count();
        window.paint_quad(fill(sheet.cells(line, column..column + wide), look.inset));
        sheet.write(&piece, window, cx);
    }
}

/// Lo que escribe el teclado del sistema, con sus composiciones. La terminal no deja editar lo ya enviado.
impl EntityInputHandler for Terminal {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> { None }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> { Some(UTF16Selection { range: 0..0, reversed: false }) }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> { (!self.composing.is_empty()).then(|| 0..self.composing.encode_utf16().count()) }
    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) { self.insert(item, cx); }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) { self.composing.clear(); cx.notify(); }
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) { self.composing.clear(); self.typed(text.into(), cx); }
    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) { self.composing = text.into(); self.term.scroll_display(Scroll::Bottom); cx.notify(); }
    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> { Some(self.caret_bounds()) }
    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { None }
}

/// La biblioteca usa el tabulador para pasar de un control a otro y Ctrl+C para copiar: en una terminal son del programa.
fn bind(cx: &mut App) {
    struct Bound;
    impl Global for Bound {}
    if cx.has_global::<Bound>() { return; }
    cx.set_global(Bound);
    cx.bind_keys(["tab", "shift-tab", "ctrl-c"].map(|keys| KeyBinding::new(keys, NoAction, Some("Terminal"))));
}

fn config(console: &Console) -> Config {
    Config { scrolling_history: console.history, default_cursor_style: Shape { shape: CursorShape::Block, blinking: console.blink }, semantic_escape_chars: " \t()[]{}',\"`│".into(), osc52: Osc52::Disabled, ..Config::default() }
}

/// Busca el texto tal cual, sin distinguir mayúsculas.
fn finder(text: &str) -> Option<RegexSearch> { if text.is_empty() { None } else { RegexSearch::new(&format!("(?i){}", regex::escape(text))).ok() } }

/// Lo encontrado a partir de lo seleccionado o, si no hay nada, desde el principio del historial.
fn next<T>(term: &Term<T>, finder: &mut RegexSearch, forward: bool) -> Option<Match> {
    let range = term.selection.as_ref().and_then(|selection| selection.to_range(term));
    let (from, direction, side) = match (range, forward) {
        (Some(range), true) => (range.end.add(term, Boundary::None, 1), Direction::Right, Side::Left),
        (Some(range), false) => (range.start.sub(term, Boundary::None, 1), Direction::Left, Side::Right),
        (None, true) => (Place::new(term.topmost_line(), Column(0)), Direction::Right, Side::Left),
        (None, false) => (Place::new(term.bottommost_line(), term.last_column()), Direction::Left, Side::Right),
    };
    term.search_next(finder, from, direction, side, None)
}

/// Todo lo encontrado que está a la vista.
fn visible<T>(term: &Term<T>, finder: &mut RegexSearch) -> Vec<Match> {
    let top = Line(-(term.grid().display_offset() as i32));
    let (start, end) = (term.line_search_left(Place::new(top, Column(0))), term.line_search_right(Place::new(top + term.screen_lines() - 1, term.last_column())));
    RegexIter::new(start, end, Direction::Right, term, finder).collect()
}

fn link<T>(term: &Term<T>, at: Place) -> Option<(Match, String)> {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(https?|HTTPS?):[/]{2}[^\s"'!*(){}|\\\^<>`]*[^\s"':,.!?{}|\\\^~\[\]`()<>]"#).expect("la expresión es correcta"));
    let grid = term.grid();
    let (start, end) = (term.line_search_left(at), term.line_search_right(at));
    if let Some(own) = grid[at].hyperlink() {
        if !["http://", "https://"].iter().any(|scheme| own.uri().to_ascii_lowercase().starts_with(scheme)) { return None; }
        let same = |place: &Place| grid[*place].hyperlink().as_ref() == Some(&own);
        let (mut from, mut to) = (at, at);
        while from > start { let before = from.sub(term, Boundary::Grid, 1); if !same(&before) { break; } from = before; }
        while to < end { let after = to.add(term, Boundary::Grid, 1); if !same(&after) { break; } to = after; }
        return Some((from..=to, own.uri().into()));
    }
    // Las casillas de la línea entera, con dónde empieza cada letra en el texto.
    let (mut text, mut places) = (String::new(), Vec::new());
    let mut place = start;
    loop {
        if !grid[place].flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { places.push((text.len(), place)); text.push(grid[place].c); }
        if place >= end { break; }
        place = place.add(term, Boundary::Grid, 1);
    }
    let whose = |byte: usize| places[places.partition_point(|(start, _)| *start <= byte) - 1].1;
    ADDRESS.find_iter(&text).map(|found| (whose(found.start())..=whose(found.end() - 1), found.as_str().to_string())).find(|(range, _)| range.contains(&at))
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;
    use crate::link::Fake;

    /// Lo que se ha escrito en la terminal, seguido.
    fn written(server: &mut Fake) -> String { server.asked().into_iter().filter(|(method, _)| *method == "terminal.write").map(|(_, params)| params["data"].as_str().unwrap_or_default().to_string()).collect() }

    #[gpui_kit::test]
    fn what_is_typed_goes_to_the_server(cx: &mut TestAppContext) {
        let mut server = cx.update(|cx| { gpui_kit::init(cx); look::install(cx); Fake::install(cx) });
        let (terminal, cx) = cx.add_window_view(|window, cx| Terminal::new("t".into(), window, cx));
        cx.run_until_parked();
        let first = server.asked();
        assert_eq!((first.len(), first[0].0, &first[0].1["terminal"]), (1, "terminal.follow", &json!("t")));
        let (stream, cols, rows) = (first[0].1["stream"].as_u64().unwrap(), first[0].1["cols"].as_u64().unwrap() as u16, first[0].1["rows"].as_u64().unwrap() as u16);
        assert!(cols > 20 && rows > 5);
        cx.run_until_parked();
        terminal.update_in(cx, |terminal, window, cx| terminal.focus(window, cx));
        let output = |seen: u64, data: &str, state: Option<TerminalState>| Output { terminal: "t".into(), stream, seen, fresh: seen == 1, cols, rows, data: data.into(), answers: true, state };
        // El programa pregunta dónde está el cursor y pide distinguir lo pegado.
        server.write(output(1, "hola\x1b[6n\x1b[?2004h", Some(TerminalState::Running)));
        cx.run_until_parked();
        assert_eq!(server.asked().into_iter().map(|(method, params)| (method, params["data"].clone(), params["seen"].clone())).collect::<Vec<_>>(), [("terminal.write", json!("\x1b[1;5R"), Value::Null), ("terminal.seen", Value::Null, json!(1))]);
        cx.simulate_keystrokes("ctrl-c tab up");
        cx.simulate_input("ñu");
        assert_eq!(written(&mut server), "\x03\t\x1b[Añu");
        cx.write_to_clipboard(ClipboardItem::new_string("uno\ndos".into()));
        cx.simulate_keystrokes("ctrl-v");
        assert_eq!(written(&mut server), "\x1b[200~uno\rdos\x1b[201~");
        // Lo seleccionado se copia con su atajo; Ctrl+C es del programa.
        terminal.update(cx, |terminal, _| { let mut all = Selection::new(SelectionType::Simple, Place::new(Line(0), Column(1)), Side::Left); all.update(Place::new(Line(0), Column(3)), Side::Right); terminal.term.selection = Some(all); });
        cx.simulate_keystrokes("ctrl-shift-c");
        assert_eq!((cx.read_from_clipboard().and_then(|item| item.text()), written(&mut server)), (Some("ola".into()), String::new()));
        // Al terminar ya no hay a quién escribir.
        server.write(output(2, "adiós", Some(TerminalState::Exited { code: 1 })));
        cx.run_until_parked();
        cx.simulate_input("x");
        assert_eq!(written(&mut server), "");
    }

    /// Una pantalla con ese texto ya escrito.
    pub fn term(columns: usize, lines: usize, text: &str) -> Term<Ear> {
        let mut term = Term::new(Config { scrolling_history: 100, ..Config::default() }, &Grid { columns, lines }, Ear::default());
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new().advance(&mut term, text.as_bytes());
        term
    }

    #[gpui_kit::test]
    fn an_address_opens_when_clicked_and_not_when_selected(cx: &mut TestAppContext) {
        let mut server = cx.update(|cx| { gpui_kit::init(cx); look::install(cx); Fake::install(cx) });
        let (terminal, cx) = cx.add_window_view(|window, cx| Terminal::new("t".into(), window, cx));
        cx.run_until_parked();
        let stream = server.asked()[0].1["stream"].as_u64().unwrap();
        cx.run_until_parked();
        server.write(Output { stream, seen: 1, fresh: true, cols: 60, rows: 9, data: b"ve a https://trex.dev ya".into(), state: Some(TerminalState::Running), ..Default::default() });
        cx.run_until_parked();
        let at = |column: f32, cx: &mut VisualTestContext| terminal.read_with(cx, |terminal, _| terminal.origin + point(terminal.cell.width * (column + 0.2), terminal.cell.height * 0.5));
        let (from, to) = (at(5., cx), at(10., cx));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        assert_eq!((terminal.read_with(cx, |terminal, _| terminal.term.selection_to_string()), cx.opened_url()), (Some("https".into()), None));
        cx.simulate_click(from, Modifiers::none());
        assert_eq!((terminal.read_with(cx, |terminal, _| terminal.term.selection_to_string()), cx.opened_url()), (None, Some("https://trex.dev".into())));
    }

    fn found(term: &mut Term<Ear>, finder: &mut RegexSearch, forward: bool) -> Option<(i32, usize, usize)> {
        let found = next(term, finder, forward)?;
        let mut selection = Selection::new(SelectionType::Simple, *found.start(), Side::Left);
        selection.update(*found.end(), Side::Right);
        term.selection = Some(selection);
        Some((found.start().line.0, found.start().column.0, found.end().column.0))
    }

    #[test]
    fn searching_goes_round_and_ignores_case() {
        let mut term = term(20, 2, "Error uno\r\nnada\r\nun error (2)");
        let mut finder = finder("ERROR").unwrap();
        assert_eq!([(); 3].map(|_| found(&mut term, &mut finder, true)), [Some((-1, 0, 4)), Some((1, 3, 7)), Some((-1, 0, 4))]);
        assert_eq!([(); 2].map(|_| found(&mut term, &mut finder, false)), [Some((1, 3, 7)), Some((-1, 0, 4))]);
        assert_eq!(visible(&term, &mut finder).len(), 1);
        // Lo que se busca es el texto, no una expresión.
        assert_eq!(found(&mut term, &mut super::finder("(2)").unwrap(), true), Some((1, 9, 11)));
        assert!(super::finder("").is_none());
    }

    #[test]
    fn an_address_is_found_even_when_it_wraps() {
        let term = term(20, 4, "mira https://trex.dev/docs/guia.\r\n\x1b]8;;https://a.b/c\x1b\\aquí\x1b]8;;\x1b\\ y ya");
        let at = |line: i32, column: usize| link(&term, Place::new(Line(line), Column(column))).map(|(range, address)| (range.start().column.0, range.end().line.0, range.end().column.0, address));
        assert_eq!(at(0, 8), Some((5, 1, 10, "https://trex.dev/docs/guia".into())));
        assert_eq!(at(1, 3), at(0, 8));
        assert_eq!((at(0, 2), at(1, 11)), (None, None));
        assert_eq!((at(2, 1), at(2, 5)), (Some((0, 2, 3, "https://a.b/c".into())), None));
    }
}
