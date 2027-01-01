//! Qué hace la interfaz con cada tecla, cada respuesta y cada aviso.
mod common;

use common::{Desk, NOW, OFFSET};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use trex_protocol::client::Error;
use trex_protocol::{Device, Network, RemoteSettings, SessionStatus, Topic};
use trex_tui::app::{Action, App, Effect, Event, Link, Loaded, Page, Tab, Tone, What};
use trex_tui::look::Look;
use trex_tui::sample;

const ENTER: KeyCode = KeyCode::Enter;
const DOWN: KeyCode = KeyCode::Down;
const UP: KeyCode = KeyCode::Up;
const ESC: KeyCode = KeyCode::Esc;

fn note(desk: &Desk) -> (Tone, &str) { desk.app.note.as_ref().map(|note| (note.tone, note.text.as_str())).expect("falta un aviso") }

fn settings(enabled: bool, address: &str, port: u16) -> RemoteSettings { RemoteSettings { enabled, address: address.into(), port, tailscale_serve: false } }

fn off() -> Desk {
    let mut desk = Desk::new(Look::FULL);
    desk.remote = sample::configured(desk.remote, settings(false, "", 7340));
    desk
}

#[test]
fn every_tab_is_one_key_away() {
    let mut desk = Desk::on(Tab::Status);
    for tab in Tab::ALL {
        assert_eq!(desk.app.tab, tab);
        desk.press(&[KeyCode::Right]);
    }
    assert_eq!(desk.app.tab, Tab::Status, "tras la última vuelve la primera");
    desk.press(&[KeyCode::BackTab]);
    assert_eq!(desk.app.tab, Tab::Log);
    desk.press(&[KeyCode::Tab, KeyCode::Char('5')]);
    assert_eq!(desk.app.tab, Tab::Projects);
    desk.press(&[KeyCode::Char('9'), KeyCode::Char('0')]);
    assert_eq!(desk.app.tab, Tab::Projects);
}

#[test]
fn only_what_is_on_screen_is_asked_for() {
    let mut desk = Desk::on(Tab::Chats);
    desk.loads.clear();
    desk.send(Event::Changed(Topic::Projects));
    desk.send(Event::Changed(Topic::Log));
    assert_eq!(desk.loads, []);
    desk.send(Event::Changed(Topic::Sessions));
    assert_eq!(desk.loads, [What::Status, What::Chats]);
}

#[test]
fn a_change_that_arrives_while_asking_is_not_lost() {
    let mut app = App::new(Look::FULL, NOW, OFFSET);
    assert_eq!(app.handle(Event::Online), [Effect::Load(What::Status), Effect::Load(What::Remote)]);
    assert_eq!(app.handle(Event::Changed(Topic::Status)), [], "ya se está preguntando");
    assert_eq!(app.handle(Event::Changed(Topic::Status)), []);
    let answer = || Event::Loaded(What::Status, Ok(Loaded::Status(sample::status(NOW))));
    assert_eq!(app.handle(answer()), [Effect::Load(What::Status)], "lo que llegó puede ser de antes del cambio");
    assert_eq!(app.handle(answer()), []);
}

#[test]
fn memory_and_networks_are_checked_now_and_then() {
    let mut desk = Desk::on(Tab::Remote);
    desk.loads.clear();
    desk.app.now = NOW + 4_000;
    desk.send(Event::Tick);
    assert_eq!(desk.loads, []);
    desk.app.now = NOW + 5_000;
    desk.send(Event::Tick);
    desk.send(Event::Tick);
    assert_eq!(desk.loads, [What::Status, What::Remote]);
}

#[test]
fn a_network_is_chosen_with_enter() {
    let mut desk = Desk::on(Tab::Remote);
    desk.press(&[ENTER]);
    assert_eq!(desk.done, [], "esa ya es la elegida");
    desk.press(&[DOWN, DOWN, ENTER]);
    assert_eq!(desk.done, [Action::Configure(settings(true, "192.168.1.40", 7340))]);
    assert_eq!(note(&desk), (Tone::Good, "Guardado."));
}

#[test]
fn turning_connections_on_suggests_the_private_network_and_never_all() {
    let mut desk = off().open(Tab::Remote);
    desk.press(&[KeyCode::End, ENTER]);
    assert_eq!(desk.done, [Action::Configure(settings(true, "10.8.0.1", 7340))]);
    assert!(note(&desk).1.contains("vincular"), "dice cuál es el paso siguiente");
    desk.press(&[ENTER]);
    assert_eq!(desk.done[1], Action::Configure(settings(false, "10.8.0.1", 7340)));

    let mut desk = off();
    desk.remote.networks.retain(|network| network.kind == "lan");
    let mut desk = desk.open(Tab::Remote);
    desk.press(&[KeyCode::End, ENTER]);
    assert_eq!(desk.done, [], "la de casa no va cifrada: la elige la persona");
    assert_eq!(note(&desk), (Tone::Warn, "Elige primero por qué red entran."));
    desk.press(&[KeyCode::Home, ENTER, KeyCode::End, ENTER]);
    assert_eq!(desk.done, [Action::Configure(settings(false, "192.168.1.40", 7340)), Action::Configure(settings(true, "192.168.1.40", 7340))]);
}

#[test]
fn a_network_that_is_gone_still_shows() {
    let mut desk = Desk::new(Look::FULL);
    desk.remote.networks.remove(0);
    let mut desk = desk.open(Tab::Remote);
    assert!(desk.screen(80, 24).contains("● No conectada  10.8.0.1"), "{}", desk.screen(80, 24));
    desk.press(&[DOWN, DOWN, ENTER]);
    assert_eq!(desk.done, []);
}

#[test]
fn the_port_is_checked_before_it_is_sent() {
    let mut desk = Desk::on(Tab::Remote);
    desk.press(&[DOWN, DOWN, DOWN, ENTER]);
    for _ in 0..4 { desk.press(&[KeyCode::Backspace]); }
    desk.write("8x0");
    desk.press(&[ENTER]);
    assert_eq!(desk.done, []);
    assert!(desk.screen(80, 24).contains("Usa un puerto entre 1024 y 65535."));
    desk.write("80");
    assert!(!desk.screen(80, 24).contains("Usa un puerto"), "al corregirlo se quita el error");
    desk.refusal = Some("Ese puerto ya lo usa otro programa.");
    desk.press(&[ENTER]);
    assert!(desk.screen(80, 24).contains("Ese puerto ya lo usa otro programa."), "lo escrito sigue ahí para cambiarlo");
    desk.refusal = None;
    desk.press(&[ENTER]);
    assert_eq!(desk.done.last(), Some(&Action::Configure(settings(true, "10.8.0.1", 8080))));
    assert!(desk.app.page.is_none());
}

#[test]
fn publishing_with_tailscale_is_offered_only_where_it_works() {
    let mut desk = Desk::on(Tab::Remote);
    desk.press(&[KeyCode::End, UP, ENTER]);
    assert_eq!(desk.done, [Action::Configure(RemoteSettings { tailscale_serve: true, ..settings(true, "10.8.0.1", 7340) })]);
    let mut desk = Desk::new(Look::FULL);
    desk.remote.networks.retain(|network| network.kind != "tailscale");
    assert!(!desk.open(Tab::Remote).screen(80, 24).contains("HTTPS"));
}

#[test]
fn removing_a_project_asks_first_and_says_what_stays() {
    let mut desk = Desk::on(Tab::Projects);
    desk.press(&[DOWN, ENTER, ENTER]);
    assert_eq!((desk.done.len(), desk.app.page.is_none()), (0, true), "la primera opción no cambia nada");
    desk.press(&[ENTER, ESC]);
    assert_eq!((desk.done.len(), desk.app.page.is_none(), desk.closed), (0, true, false));
    desk.press(&[ENTER]);
    let screen = desk.screen(80, 24);
    assert!(screen.contains("¿Quitar «trex» de la lista?") && screen.contains("No se borra nada: la carpeta /home/pi/proyectos/trex"), "{screen}");
    desk.press(&[DOWN, ENTER]);
    assert!(matches!(&desk.done[..], [Action::RemoveProject { id, .. }] if id == "p-2"));
    assert!(!desk.screen(80, 24).contains("/home/pi/proyectos/trex"));
}

#[test]
fn a_new_project_ends_up_selected() {
    let mut desk = Desk::on(Tab::Projects);
    desk.press(&[KeyCode::End, ENTER]);
    desk.press(&[KeyCode::Backspace, KeyCode::Backspace, ENTER]);
    assert!(desk.screen(80, 24).contains("Escribe la ruta de una carpeta."));
    desk.write("/srv/web");
    desk.press(&[ENTER]);
    assert_eq!(desk.done, [Action::AddProject { path: "/srv/web".into() }]);
    assert_eq!((note(&desk), desk.app.cursor()), ((Tone::Good, "Añadido: web."), 4));
}

#[test]
fn unlinking_a_phone_asks_first_too() {
    let mut desk = Desk::on(Tab::Devices);
    desk.press(&[ENTER]);
    assert!(desk.screen(80, 24).contains("No se borra nada: tus chats y proyectos siguen aquí"));
    desk.press(&[DOWN, ENTER]);
    assert!(matches!(&desk.done[..], [Action::Revoke { id, .. }] if id == "d-7f3a"));
    assert_eq!(note(&desk), (Tone::Good, "Desvinculado: iPhone de Ana."));
    desk.press(&[KeyCode::End, ENTER]);
    assert_eq!(desk.app.tab, Tab::Pair, "la última fila lleva a vincular otro");
}

#[test]
fn a_code_goes_away_when_it_is_used() {
    let mut desk = Desk::on(Tab::Pair);
    desk.press(&[ENTER]);
    assert!(desk.app.code.is_some());
    desk.send(Event::Changed(Topic::Remote));
    assert!(desk.app.code.is_some(), "no ha entrado nadie nuevo");
    desk.remote.devices.push(Device { id: "d-3".into(), name: "Móvil \u{1b}[31mde Luis".into(), created_at: NOW, last_seen: NOW, connected: true });
    desk.send(Event::Changed(Topic::Remote));
    assert_eq!((desk.app.code.is_none(), note(&desk)), (true, (Tone::Good, "Vinculado: Móvil de Luis. Ya puede entrar.")));
}

#[test]
fn a_code_goes_away_when_nobody_is_looking() {
    let mut desk = Desk::on(Tab::Pair);
    desk.press(&[ENTER, ESC]);
    assert_eq!((&desk.done[1..], desk.closed), (&[Action::CancelPairing][..], false));
    desk.press(&[ENTER]);
    let quit = desk.app.handle(Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    assert_eq!(quit, [Effect::Do(Action::CancelPairing), Effect::Quit]);
}

#[test]
fn a_code_expires() {
    let mut desk = Desk::on(Tab::Pair);
    desk.press(&[ENTER]);
    desk.app.now = NOW + 299_000;
    desk.send(Event::Tick);
    assert!(desk.screen(80, 24).contains("Caduca en 0:01"));
    desk.app.now = NOW + 300_000;
    desk.send(Event::Tick);
    assert!(desk.app.code.is_none() && note(&desk).1.contains("caducado"));
}

#[test]
fn without_connections_there_is_nothing_to_link() {
    let mut desk = off().open(Tab::Pair);
    desk.press(&[ENTER]);
    assert_eq!((desk.app.tab, desk.done.len()), (Tab::Remote, 0));
}

#[test]
fn a_short_cut_keeps_everything_on_screen() {
    let mut desk = Desk::on(Tab::Projects);
    let offline = |desk: &mut Desk, after| {
        desk.app.now = NOW + after;
        desk.send(Event::Offline { error: if after == 0 { Error::Closed } else { Error::NotRunning }, installed: true });
    };
    offline(&mut desk, 0);
    offline(&mut desk, 7_000);
    let screen = desk.screen(80, 24);
    assert!(screen.contains("mangi") && screen.contains("Se ha cortado la conexión"), "{screen}");
    desk.press(&[ENTER]);
    assert!(desk.app.page.is_none() && note(&desk).1.contains("no hay conexión"));
    desk.loads.clear();
    desk.send(Event::Online);
    assert_eq!((note(&desk), &desk.loads[..]), ((Tone::Good, "El servidor ha vuelto."), &[What::Status, What::Projects][..]));

    offline(&mut desk, 10_000);
    offline(&mut desk, 18_000);
    assert_eq!(desk.app.link, Link::Absent { installed: true, before: true, reason: None });
    assert!(desk.screen(80, 24).contains("El servidor se ha parado."));
}

#[test]
fn a_code_from_a_server_that_is_gone_is_not_shown() {
    let mut desk = Desk::on(Tab::Pair);
    desk.press(&[ENTER]);
    desk.send(Event::Offline { error: Error::Closed, installed: false });
    assert!(desk.app.code.is_none());
}

#[test]
fn without_a_server_it_can_be_started_or_installed() {
    let absent = |installed| {
        let mut desk = Desk::new(Look::FULL);
        desk.send(Event::Offline { error: Error::NotRunning, installed });
        desk
    };
    let mut desk = absent(false);
    desk.press(&[ENTER]);
    assert_eq!((&desk.done[..], &desk.app.link), (&[Action::StartServer][..], &Link::Connecting));
    let mut desk = absent(false);
    desk.press(&[DOWN, ENTER]);
    assert_eq!(desk.done, [Action::InstallServer]);
    let mut desk = absent(true);
    assert!(!desk.screen(80, 24).contains("Instalarlo"), "ya lo está");
    desk.press(&[DOWN, ENTER]);
    assert!(desk.closed);
    let mut desk = absent(false);
    desk.refusal = Some("No se encuentra systemd.");
    desk.press(&[DOWN, ENTER]);
    assert_eq!((note(&desk), desk.app.busy), ((Tone::Bad, "No se encuentra systemd."), None));
}

#[test]
fn a_server_of_another_version_is_explained() {
    let mut desk = Desk::new(Look::FULL);
    desk.send(Event::Offline { error: Error::Version("0.9.0".into()), installed: true });
    let screen = desk.screen(80, 24);
    assert!(screen.contains("0.9.0") && screen.contains("trex-server stop") && !screen.contains("Arrancarlo"), "{screen}");
}

#[test]
fn the_cursor_stays_on_the_same_thing() {
    let mut desk = Desk::on(Tab::Chats);
    assert_eq!(desk.app.data.chats.as_ref().unwrap()[0].id, "s-1", "primero lo que te espera");
    desk.press(&[DOWN, DOWN]);
    let chosen = |desk: &Desk| desk.app.data.chats.as_ref().unwrap()[desk.app.cursor()].id.clone();
    let before = chosen(&desk);
    desk.chats.iter_mut().find(|chat| chat.id == before).unwrap().status = SessionStatus::Idle;
    desk.send(Event::Changed(Topic::Sessions));
    assert_eq!(chosen(&desk), before, "aunque cambie de sitio");
    desk.chats.retain(|chat| chat.id != before);
    desk.send(Event::Changed(Topic::Sessions));
    assert!(desk.app.cursor() < desk.chats.len());
    desk.chats.clear();
    desk.send(Event::Changed(Topic::Sessions));
    assert!(desk.screen(80, 24).contains("No hay chats abiertos."));
}

#[test]
fn the_log_follows_the_end_until_you_look_back() {
    let mut desk = Desk::on(Tab::Log);
    let add = |desk: &mut Desk, text: &str| {
        let line = trex_protocol::LogLine { at: NOW, level: trex_protocol::LogLevel::Info, text: text.into() };
        desk.log.push(line);
        desk.send(Event::Changed(Topic::Log));
    };
    add(&mut desk, "una");
    assert_eq!(desk.app.cursor(), desk.log.len() - 1);
    desk.press(&[UP]);
    let at = desk.app.cursor();
    add(&mut desk, "dos");
    assert_eq!(desk.app.cursor(), at);
    desk.log.remove(0);
    add(&mut desk, "tres");
    assert_eq!(desk.app.cursor(), at - 1, "la misma línea, aunque se hayan borrado las más antiguas");
    desk.press(&[KeyCode::End]);
    add(&mut desk, "cuatro");
    assert_eq!(desk.app.cursor(), desk.log.len() - 1);
}

#[test]
fn one_change_at_a_time() {
    let mut app = App::new(Look::FULL, NOW, OFFSET);
    app.handle(Event::Online);
    app.handle(Event::Loaded(What::Remote, Ok(Loaded::Remote(sample::remote(NOW)))));
    let mut press = |code| app.handle(Event::Key(KeyEvent::from(code)));
    press(KeyCode::Char('2'));
    press(DOWN);
    assert!(matches!(press(ENTER)[..], [Effect::Do(Action::Configure(_))]));
    assert_eq!(press(ENTER), [], "mientras se hace, otra pulsación no lo repite");
}

#[test]
fn an_answer_that_fails_is_told_once() {
    let mut desk = Desk::on(Tab::Status);
    desk.send(Event::Loaded(What::Status, Err(Error::TimedOut)));
    assert_eq!(note(&desk), (Tone::Bad, "El servidor no ha contestado a tiempo."));
    desk.press(&[UP]);
    assert!(desk.app.note.is_none(), "cualquier tecla lo quita");
    desk.send(Event::Loaded(What::Status, Err(Error::Closed)));
    assert!(desk.app.note.is_none(), "de los cortes avisa la conexión");
}

#[test]
fn leaving_never_stops_the_server() {
    for key in [ESC, KeyCode::Char('q')] {
        let mut desk = Desk::on(Tab::Status);
        desk.press(&[key]);
        assert_eq!((desk.closed, desk.done.len()), (true, 0));
    }
}

#[test]
fn a_question_does_not_outlive_its_server() {
    let mut desk = Desk::on(Tab::Projects);
    desk.press(&[ENTER]);
    assert!(matches!(desk.app.page, Some(Page::Choice(_))));
    desk.send(Event::Offline { error: Error::Closed, installed: false });
    desk.app.now = NOW + 60_000;
    desk.send(Event::Offline { error: Error::NotRunning, installed: false });
    assert!(desk.app.page.is_none());
}

#[test]
fn a_network_with_an_unknown_kind_comes_with_a_warning() {
    let mut desk = Desk::new(Look::FULL);
    desk.remote.networks = vec![Network { name: "ppp0".into(), address: "10.8.0.1".into(), kind: "raro".into() }];
    assert!(desk.open(Tab::Remote).screen(80, 24).contains("Podría ser accesible desde internet."));
}
