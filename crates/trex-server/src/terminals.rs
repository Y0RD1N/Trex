//! Las terminales: programas de este equipo que las ventanas ven y manejan, y que siguen sin ninguna delante.
//!
//! Cuáles hay, en qué orden y con qué nombre lo lleva el motor junto a los chats; aquí están su proceso (`trex_core::pty`),
//! lo último que escribieron y quién las mira. Cada ventana lee a su ritmo de lo guardado: la que va lenta no hace esperar
//! ni al programa ni a las demás, y si se queda demasiado atrás recibe la pantalla como está.
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex as Lock, MutexGuard};
use std::time::Duration;

use tokio::sync::{watch, Notify};
use tokio_util::sync::CancellationToken;
use trex_core::pty::SpawnRequest;
use trex_core::Core;
use trex_engine::chats::{Chats, Entry};
use trex_engine::config::PersistedTab;
use trex_protocol::server::Link;
use trex_protocol::{FollowTerminal, HomeChat, Output, SessionStatus, TerminalState, TERMINAL};

use crate::control::Answer;
use crate::history::{History, Size};
use crate::log::now_ms;

/// Envíos que puede tener una ventana sin dibujar. Con más, espera.
const IN_FLIGHT: u64 = 4;
/// Un programa puede cambiar su título muchas veces por segundo: se cuenta como mucho cada tanto.
const TITLES: Duration = Duration::from_millis(250);
/// Más de lo que cabe en cualquier pantalla.
const LARGEST: Size = (1_000, 500);
const LONGEST_TITLE: usize = 200;

pub struct Terminals {
    core: Core,
    chats: Arc<Chats>,
    all: Lock<HashMap<String, Arc<Terminal>>>,
    /// Cambió algo que sale en la lista.
    touched: Arc<Notify>,
}

struct Terminal { id: String, live: Lock<Live>, changes: watch::Sender<()>, touched: Arc<Notify> }

struct Live {
    /// Cuántas veces se ha abierto: distingue lo que llega de un proceso anterior.
    run: u64,
    state: TerminalState,
    since: u64,
    size: Size,
    history: History,
    title: Title,
    titles: vte::Parser,
    /// Por dónde le entra todo, en orden. Mientras está, hay proceso; al soltarlo se cierra.
    input: Option<Sender<Input>>,
    /// Quién la mira. La última es la que la está usando: decide el tamaño y contesta al programa.
    viewers: Vec<Viewer>,
    closed: bool,
}

enum Input { Keys(String), Size(Size) }

struct Viewer { link: u64, stream: u64, size: Size, seen: watch::Sender<u64>, stop: CancellationToken }

/// Hasta dónde llegó una ventana.
#[derive(Default)]
struct Shown {
    run: Option<u64>,
    at: u64,
    sent: u64,
    size: Size,
    state: Option<TerminalState>,
    /// Lo que ya había escrito cuando llegó: a lo que preguntara entonces ya contestó otra.
    past: Option<(u64, u64)>,
}

/// El título que se pone el programa.
#[derive(Default)]
struct Title { text: String, changed: bool }

impl vte::Perform for Title {
    fn osc_dispatch(&mut self, params: &[&[u8]], _: bool) {
        let [b"0" | b"2", title @ ..] = params else { return };
        let title: String = program(String::from_utf8_lossy(&title.join(&b';')).trim()).chars().take(LONGEST_TITLE).collect();
        if title != self.text { *self = Self { text: title, changed: true }; }
    }
}

/// Windows titula cada consola con la ruta del programa: de ella solo dice algo el nombre.
fn program(title: &str) -> &str {
    let name = title.rsplit(['\\', '/']).next().unwrap_or(title);
    if name.len() < title.len() && name.len() > 4 && name.is_char_boundary(name.len() - 4) && name[name.len() - 4..].eq_ignore_ascii_case(".exe") { &name[..name.len() - 4] } else { title }
}

fn guard<T>(lock: &Lock<T>) -> MutexGuard<'_, T> { lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

fn sized(cols: u16, rows: u16) -> Size { (cols.clamp(2, LARGEST.0), rows.clamp(2, LARGEST.1)) }

/// El nombre de su proceso en el núcleo.
fn process(terminal: &str, run: u64) -> String { format!("{terminal}-r{run}") }

impl Terminals {
    pub fn new(core: Core, chats: Arc<Chats>) -> Self {
        let touched = Arc::new(Notify::new());
        let (told, telling) = (touched.clone(), chats.clone());
        tokio::spawn(async move { loop { told.notified().await; telling.touched(); tokio::time::sleep(TITLES).await; } });
        Self { core, chats, all: Lock::default(), touched }
    }

    pub fn has(&self, id: &str) -> bool { self.chats.terminal(id).is_some() }

    /// Hay alguna con su proceso en marcha.
    pub fn busy(&self) -> bool { guard(&self.all).values().any(|terminal| terminal.live().input.is_some()) }

    fn get(&self, id: &str) -> Answer<Arc<Terminal>> {
        if !self.has(id) { return Err("Esa terminal ya no está abierta.".into()); }
        Ok(guard(&self.all).entry(id.into()).or_insert_with(|| Arc::new(Terminal::new(id, self.touched.clone()))).clone())
    }

    /// Cómo sale en la lista de una ventana.
    pub fn summary(&self, tab: &PersistedTab) -> HomeChat {
        let terminal = tab.id.as_ref().and_then(|id| guard(&self.all).get(id).cloned());
        let live = terminal.as_ref().map(|terminal| terminal.live());
        let title = live.as_ref().map(|live| &*live.title.text).filter(|title| !title.is_empty() && automatic(&tab.subtitle)).unwrap_or(&tab.subtitle).to_string();
        let (status, activity) = match live.as_ref().map(|live| &live.state) {
            Some(TerminalState::Exited { code }) => (SessionStatus::Exited, Some(format!("Proceso finalizado · código {code}"))),
            Some(TerminalState::Failed { error }) => (SessionStatus::Exited, Some(error.clone())),
            _ => (SessionStatus::Idle, None),
        };
        HomeChat { tab: serde_json::json!(tab), title, provider: "shell".into(), status, activity, waits: None, updated_at: live.map_or(0, |live| live.since), branches: Vec::new() }
    }

    pub fn follow(&self, link: Link, call: FollowTerminal) -> Answer<()> {
        let terminal = self.get(&call.terminal)?;
        let ((seen, seeing), stop) = (watch::channel(0), CancellationToken::new());
        let viewer = Viewer { link: link.id(), stream: call.stream, size: sized(call.cols, call.rows), seen, stop: stop.clone() };
        let (shown, asleep) = {
            let mut live = terminal.live();
            live.viewers.retain(|other| { if other.link == link.id() { other.stop.cancel(); } other.link != link.id() });
            live.viewers.push(viewer);
            live.fit();
            (Shown { past: Some((live.run, live.history.end())), ..Shown::default() }, live.run == 0)
        };
        terminal.tell();
        if asleep { self.start(&terminal); }
        tokio::spawn(show(terminal, link, call.stream, shown, seeing, stop));
        Ok(())
    }

    pub fn unfollow(&self, link: u64, id: &str, stream: u64) { if let Ok(terminal) = self.get(id) { terminal.leave(link, stream); } }

    pub fn seen(&self, link: u64, id: &str, stream: u64, seen: u64) {
        let Ok(terminal) = self.get(id) else { return };
        let live = terminal.live();
        if let Some(viewer) = live.viewers.iter().find(|viewer| (viewer.link, viewer.stream) == (link, stream)) { viewer.seen.send_replace(seen); }
    }

    pub fn write(&self, link: u64, id: &str, data: String) -> Answer<()> {
        let terminal = self.get(id)?;
        let resized = {
            let mut live = terminal.live();
            let resized = live.used_by(link, None);
            live.input.as_ref().and_then(|input| input.send(Input::Keys(data)).ok()).ok_or("Esta terminal no está en marcha.")?;
            resized
        };
        if resized { terminal.tell(); }
        Ok(())
    }

    pub fn resize(&self, link: u64, id: &str, cols: u16, rows: u16) -> Answer<()> {
        let terminal = self.get(id)?;
        let resized = terminal.live().used_by(link, Some(sized(cols, rows)));
        if resized { terminal.tell(); }
        Ok(())
    }

    pub fn restart(&self, id: &str) -> Answer<()> { self.start(&self.get(id)?); Ok(()) }

    /// Cierra las que ya no están en la lista.
    pub fn tidy(&self) {
        let open = self.chats.entries();
        let mut gone = Vec::new();
        guard(&self.all).retain(|id, terminal| {
            let stays = open.iter().any(|entry| matches!(entry, Entry::Terminal(_)) && entry.id() == id);
            if !stays { gone.push(terminal.clone()); }
            stays
        });
        for terminal in gone {
            let run = {
                let mut live = terminal.live();
                (live.closed, live.input) = (true, None);
                for viewer in live.viewers.drain(..) { viewer.stop.cancel(); }
                live.run
            };
            self.release(&terminal.id, run);
        }
    }

    /// Avisa el núcleo: un proceso terminó.
    pub fn exited(&self, process: &str, code: i64) {
        let Some((id, run)) = process.rsplit_once("-r").and_then(|(id, run)| Some((id, run.parse::<u64>().ok()?))) else { return };
        let Some(terminal) = guard(&self.all).get(id).cloned() else { return };
        if terminal.ended(run, TerminalState::Exited { code }) { self.release(id, run); }
    }

    /// Suelta el proceso. Cerrar una consola de Windows espera a que se lea lo que le quede.
    fn release(&self, id: &str, run: u64) {
        let (core, process) = (self.core.clone(), process(id, run));
        tokio::task::spawn_blocking(move || core.ptys().kill(&process));
    }

    /// Le abre un proceso, si no lo tiene.
    fn start(&self, terminal: &Arc<Terminal>) {
        let Some(tab) = self.chats.terminal(&terminal.id) else { return };
        let folder = tab.workspace.or_else(|| Some(self.chats.project(&tab.project_id)?.path)).unwrap_or_default();
        let launch = tab.launch.unwrap_or_default();
        let (input, waiting) = channel();
        let (run, (cols, rows)) = {
            let mut live = terminal.live();
            if live.closed || live.input.is_some() { return; }
            (live.run, live.state, live.since, live.input) = (live.run + 1, TerminalState::Starting, now_ms(), Some(input));
            (live.history, live.title, live.titles) = (History::default(), Title::default(), vte::Parser::new());
            (live.run, live.size)
        };
        terminal.tell();
        self.touched.notify_one();
        let request = SpawnRequest { id: process(&terminal.id, run), cwd: folder, command: None, args: None, shell: Some(launch.shell), env: launch.env.map(|env| env.into_iter().collect()),
            cols, rows, launch_mode: None, flow_control: false };
        let (core, terminal) = (self.core.clone(), terminal.clone());
        // Con hilo propio: abrirla y escribirle esperan a que el programa quiera leer.
        std::thread::spawn(move || {
            let (process, writes) = (request.id.clone(), terminal.clone());
            if let Err(error) = core.ptys().spawn(core.clone(), request, move |bytes| writes.wrote(run, &bytes)) { terminal.ended(run, TerminalState::Failed { error }); return; }
            terminal.running(run);
            for input in waiting {
                // Si ya terminó, su aviso está al llegar.
                let _ = match input { Input::Keys(data) => core.ptys().write(&process, &data), Input::Size((cols, rows)) => core.ptys().resize(&process, cols, rows) };
            }
            let _ = core.ptys().kill(&process);
        });
    }
}

impl Terminal {
    fn new(id: &str, touched: Arc<Notify>) -> Self {
        let live = Live { run: 0, state: TerminalState::Starting, since: now_ms(), size: (80, 24), history: History::default(), title: Title::default(), titles: vte::Parser::new(), input: None,
            viewers: Vec::new(), closed: false };
        Self { id: id.into(), live: Lock::new(live), changes: watch::Sender::new(()), touched }
    }

    fn live(&self) -> MutexGuard<'_, Live> { guard(&self.live) }

    fn tell(&self) { self.changes.send_replace(()); }

    /// Lo que salió del programa. `false` si ya no es el suyo.
    fn wrote(&self, run: u64, bytes: &[u8]) -> bool {
        let renamed = {
            let mut live = self.live();
            if live.run != run || live.input.is_none() { return false; }
            let Live { history, size, titles, title, .. } = &mut *live;
            history.add(*size, bytes);
            titles.advance(title, bytes);
            std::mem::take(&mut title.changed)
        };
        self.tell();
        if renamed { self.touched.notify_one(); }
        true
    }

    fn running(&self, run: u64) {
        { let mut live = self.live(); if live.run != run || live.state != TerminalState::Starting { return; } live.state = TerminalState::Running; }
        self.tell();
    }

    fn ended(&self, run: u64, state: TerminalState) -> bool {
        { let mut live = self.live(); if live.run != run || live.input.take().is_none() { return false; } (live.state, live.since) = (state, now_ms()); }
        self.tell();
        self.touched.notify_one();
        true
    }

    fn leave(&self, link: u64, stream: u64) {
        let resized = {
            let mut live = self.live();
            let Some(at) = live.viewers.iter().position(|viewer| (viewer.link, viewer.stream) == (link, stream)) else { return };
            live.viewers.remove(at).stop.cancel();
            live.fit()
        };
        if resized { self.tell(); }
    }

    /// Lo siguiente que le toca a una ventana, si hay algo.
    fn next(&self, link: u64, stream: u64, shown: &mut Shown) -> Option<Output> {
        let live = self.live();
        let fresh = shown.run != Some(live.run) || shown.at < live.history.start();
        if fresh { *shown = Shown { run: Some(live.run), at: live.history.start(), sent: shown.sent, past: shown.past, ..Shown::default() }; }
        let answers = live.viewers.last().is_some_and(|viewer| (viewer.link, viewer.stream) == (link, stream)) && shown.past.is_none_or(|(run, end)| run != live.run || shown.at >= end);
        let (size, data) = match live.history.before().filter(|_| fresh) {
            Some(before) => before,
            None => {
                let (size, data) = live.history.read(shown.at).unwrap_or((live.size, &[]));
                shown.at += data.len() as u64;
                (size, data.to_vec())
            }
        };
        let state = Some(&live.state).filter(|state| shown.at == live.history.end() && shown.state.as_ref() != Some(state)).cloned();
        if !fresh && data.is_empty() && state.is_none() && shown.size == size { return None; }
        (shown.sent, shown.size) = (shown.sent + 1, size);
        if state.is_some() { shown.state.clone_from(&state); }
        Some(Output { terminal: self.id.clone(), stream, seen: shown.sent, fresh, cols: size.0, rows: size.1, data, answers, state })
    }
}

impl Live {
    /// Le da el tamaño de quien la está usando. `true` si cambió.
    fn fit(&mut self) -> bool {
        let Some(size) = self.viewers.last().map(|viewer| viewer.size).filter(|size| *size != self.size) else { return false };
        self.size = size;
        if let Some(input) = &self.input { let _ = input.send(Input::Size(size)); }
        true
    }

    /// Esa ventana la está usando. `true` si con eso cambió de tamaño.
    fn used_by(&mut self, link: u64, size: Option<Size>) -> bool {
        let Some(at) = self.viewers.iter().position(|viewer| viewer.link == link) else { return false };
        let mut viewer = self.viewers.remove(at);
        viewer.size = size.unwrap_or(viewer.size);
        self.viewers.push(viewer);
        self.fit()
    }
}

/// Nadie le puso nombre: vale el título del programa.
fn automatic(title: &str) -> bool {
    let rest = title.get(..5).filter(|name| name.eq_ignore_ascii_case("shell")).map(|_| &title[5..]);
    rest.is_some_and(|rest| rest.is_empty() || rest.strip_prefix(' ').is_some_and(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())))
}

/// Le manda a una ventana lo que hay y lo que vaya saliendo, hasta que deja de mirar o se va.
async fn show(terminal: Arc<Terminal>, link: Link, stream: u64, mut shown: Shown, mut seen: watch::Receiver<u64>, stop: CancellationToken) {
    let mut changes = terminal.changes.subscribe();
    loop {
        changes.borrow_and_update();
        let room = shown.sent.saturating_sub(*seen.borrow_and_update()) < IN_FLIGHT;
        if let Some(output) = room.then(|| terminal.next(link.id(), stream, &mut shown)).flatten() {
            tokio::select! { () = stop.cancelled() => break, sent = link.push(TERMINAL, output) => if !sent { break } }
            continue;
        }
        tokio::select! {
            () = stop.cancelled() => break,
            () = link.closed() => break,
            Ok(()) = changes.changed() => {}
            Ok(()) = seen.changed() => {}
            else => break,
        }
    }
    terminal.leave(link.id(), stream);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminal() -> Terminal {
        let terminal = Terminal::new("t-1", Arc::default());
        { let mut live = terminal.live(); (live.run, live.input) = (1, Some(channel().0)); }
        terminal
    }

    fn look(terminal: &Terminal, link: u64, size: Size) -> Shown {
        let mut live = terminal.live();
        live.viewers.push(Viewer { link, stream: 1, size, seen: watch::Sender::new(0), stop: CancellationToken::new() });
        live.fit();
        Shown { past: Some((live.run, live.history.end())), ..Shown::default() }
    }

    fn all(terminal: &Terminal, link: u64, shown: &mut Shown) -> Vec<Output> { std::iter::from_fn(|| terminal.next(link, 1, shown)).collect() }

    #[test]
    fn a_window_gets_what_there_was_and_then_only_what_is_new() {
        let terminal = terminal();
        terminal.wrote(1, b"antes ");
        let mut shown = look(&terminal, 7, (100, 30));
        let first = all(&terminal, 7, &mut shown);
        assert_eq!(first.iter().map(|output| (output.fresh, &*output.data, output.cols, output.answers)).collect::<Vec<_>>(), [(true, &b"antes "[..], 80, false), (false, &b""[..], 100, true)]);
        assert_eq!(first[0].state, Some(TerminalState::Starting));
        terminal.wrote(1, b"\x1b[6n");
        terminal.running(1);
        assert!(terminal.ended(1, TerminalState::Exited { code: 3 }) && !terminal.wrote(1, b"tarde"));
        let [last] = &all(&terminal, 7, &mut shown)[..] else { panic!("un solo envío") };
        assert_eq!((&*last.data, last.answers, last.state.clone(), last.seen), (&b"\x1b[6n"[..], true, Some(TerminalState::Exited { code: 3 }), 3));
    }

    #[test]
    fn the_last_window_that_used_it_decides_its_size_and_answers() {
        let terminal = terminal();
        let (mut big, mut small) = (look(&terminal, 1, (200, 50)), look(&terminal, 2, (90, 20)));
        assert_eq!(terminal.live().size, (90, 20));
        terminal.wrote(1, b"x");
        assert_eq!((all(&terminal, 1, &mut big)[0].answers, all(&terminal, 2, &mut small)[0].answers), (false, true));
        assert!(terminal.live().used_by(1, None) && !terminal.live().used_by(3, Some((5, 5))));
        assert_eq!(terminal.live().size, (200, 50));
        let [told] = &all(&terminal, 2, &mut small)[..] else { panic!("solo el tamaño") };
        assert_eq!((told.cols, told.rows, told.data.len(), told.answers), (200, 50, 0, false));
        terminal.leave(1, 9);
        assert_eq!(terminal.live().size, (200, 50), "era otro seguimiento");
        terminal.leave(1, 1);
        assert_eq!(terminal.live().size, (90, 20));
    }

    #[test]
    fn a_window_left_behind_gets_the_screen_as_it_is() {
        let terminal = terminal();
        let mut shown = look(&terminal, 1, (80, 24));
        all(&terminal, 1, &mut shown);
        for line in 0..200_000 { terminal.wrote(1, format!("línea {line}\r\n").as_bytes()); }
        let outputs = all(&terminal, 1, &mut shown);
        assert!(outputs[0].fresh && outputs[1..].iter().all(|output| !output.fresh));
        assert!(outputs.iter().map(|output| output.data.len()).sum::<usize>() < 1_200_000);
        let last: Vec<u8> = outputs.into_iter().flat_map(|output| output.data).collect();
        assert!(last.ends_with("línea 199999\r\n".as_bytes()));
    }

    #[test]
    fn the_program_names_it_until_a_person_does() {
        let terminal = terminal();
        for part in [&b"\x1b]0;compilan"[..], &b"do; 1/2\x07listo"[..]] { terminal.wrote(1, part); }
        assert_eq!(terminal.live().title.text, "compilando; 1/2");
        assert_eq!([r"C:\Program Files\PowerShell\7\pwsh.exe", r"D:\tienda\notas.txt", "make.exe", "vim ~/ñ.exe"].map(program), ["pwsh", r"D:\tienda\notas.txt", "make.exe", "ñ"]);
        assert_eq!(["shell", "Shell 12", "shell x", "shells", "pruebas", "ñandú"].map(automatic), [true, true, false, false, false, false]);
    }
}
