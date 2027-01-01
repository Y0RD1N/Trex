//! Lo que se ve en cada pantalla, letra a letra.
//!
//! Cada una se compara con su archivo de `tests/screens`. Tras un cambio a propósito se rehacen con
//! `TREX_UPDATE_SCREENS=1 cargo test -p trex-tui --test screens`, y se revisa la diferencia.
mod common;

use common::{Desk, NOW};
use ratatui::crossterm::event::KeyCode;
use trex_protocol::client::Error;
use trex_tui::app::{Event, Tab};
use trex_tui::look::Look;

fn check(name: &str, screen: &str) {
    // La versión cambia en cada publicación y no es lo que se prueba.
    let screen = screen.replace(env!("CARGO_PKG_VERSION"), "X.Y.Z");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/screens").join(format!("{name}.txt"));
    if std::env::var_os("TREX_UPDATE_SCREENS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, screen).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(screen == expected, "«{name}» ha cambiado.\n\nAntes:\n{expected}\nAhora:\n{screen}");
}

#[test]
fn status() { check("estado", &Desk::on(Tab::Status).screen(80, 24)); }

#[test]
fn remote() { check("conexiones", &Desk::on(Tab::Remote).screen(80, 24)); }

#[test]
fn pairing() {
    let mut desk = Desk::on(Tab::Pair);
    check("vincular", &desk.screen(80, 24));
    desk.press(&[KeyCode::Enter]);
    desk.app.now = NOW + 28_000;
    check("vincular-codigo", &desk.screen(80, 24));
}

#[test]
fn devices() { check("dispositivos", &Desk::on(Tab::Devices).screen(80, 24)); }

#[test]
fn projects() {
    let mut desk = Desk::on(Tab::Projects);
    check("proyectos", &desk.screen(80, 24));
    desk.press(&[KeyCode::Enter]);
    check("proyectos-quitar", &desk.screen(80, 24));
    desk.press(&[KeyCode::Esc, KeyCode::End, KeyCode::Enter]);
    desk.write("proyectos/notas");
    check("proyectos-anadir", &desk.screen(80, 24));
}

#[test]
fn chats() { check("chats", &Desk::on(Tab::Chats).screen(80, 24)); }

#[test]
fn assistants() { check("asistentes", &Desk::on(Tab::Assistants).screen(80, 24)); }

#[test]
fn log() { check("registro", &Desk::on(Tab::Log).screen(80, 24)); }

#[test]
fn without_a_server() {
    let mut desk = Desk::new(Look::FULL);
    desk.send(Event::Offline { error: Error::NotRunning, installed: false });
    check("sin-servidor", &desk.screen(80, 24));
}

/// Todo lo que se puede llegar a ver: cada pestaña con datos y sin ellos, las preguntas y los cortes.
fn everything(look: Look) -> Vec<Desk> {
    let with = |tab, keys: &[KeyCode]| { let mut desk = Desk::new(look).open(tab); desk.press(keys); desk };
    let empty = |tab| {
        let mut desk = Desk::new(look);
        (desk.projects, desk.chats, desk.log, desk.remote) = Default::default();
        desk.open(tab)
    };
    let without = |tab: Option<Tab>, error, installed| {
        let mut desk = tab.map_or_else(|| Desk::new(look), |tab| Desk::new(look).open(tab));
        desk.send(Event::Offline { error, installed });
        desk
    };
    const ENTER: KeyCode = KeyCode::Enter;
    let mut desks = vec![
        Desk::new(look),
        with(Tab::Pair, &[ENTER]),
        with(Tab::Projects, &[ENTER]),
        with(Tab::Projects, &[KeyCode::End, ENTER, ENTER]),
        with(Tab::Devices, &[ENTER]),
        with(Tab::Remote, &[KeyCode::Down, KeyCode::Down, KeyCode::Down, ENTER, KeyCode::Backspace, ENTER]),
        with(Tab::Remote, &[KeyCode::End, ENTER]),
        without(None, Error::NotRunning, true),
        without(None, Error::NotRunning, false),
        without(None, Error::Version("9.9.9".into()), false),
        without(Some(Tab::Chats), Error::Closed, true),
    ];
    for tab in Tab::ALL { desks.extend([with(tab, &[]), empty(tab)]); }
    desks
}

#[test]
fn no_size_is_too_small_or_too_big() {
    let desks = everything(Look::FULL);
    let sizes = [1, 2, 3, 5, 8, 13, 14, 15, 16, 17, 20, 31].into_iter().flat_map(|width| [1, 2, 3, 4, 5, 7, 11, 12, 13].map(|height| (width, height)));
    for (width, height) in sizes.chain([(40, 10), (45, 30), (80, 5), (300, 90), (1, 200), (400, 1)]) {
        for desk in &desks { desk.screen(width, height); }
    }
}

/// Las letras que Trex escribe además de las de sus textos las tiene la fuente de cualquier terminal:
/// son las que ya traía MS-DOS y las de la lista común de Windows (WGL4).
#[test]
fn every_letter_can_be_painted_by_any_terminal() {
    for desk in [Look::FULL, Look::PLAIN].into_iter().flat_map(everything) {
        for (width, height) in [(80, 24), (45, 30), (140, 40)] {
            let screen = desk.screen(width, height);
            let strange = screen.chars().find(|letter| !letter.is_ascii() && !"áéíóúüñÁÉÍÓÚÑ¿¡«»…›●○─▀▄█▓▒░↑↓←→".contains(*letter));
            assert_eq!(strange, None, "{screen}");
        }
    }
}

#[test]
fn the_cursor_is_visible_even_on_a_phone() {
    let mut desk = Desk::on(Tab::Remote);
    for _ in 0..6 {
        let screen = desk.screen(42, 12);
        assert!(screen.contains('›'), "{screen}");
        desk.press(&[KeyCode::Down]);
    }
    let mut desk = Desk::on(Tab::Pair);
    desk.press(&[KeyCode::Enter]);
    let screen = desk.screen(42, 24);
    assert!(screen.contains("http://10.8.0.1:7340/") && screen.contains("█  ▄▀") && screen.contains("Caduca en 5:00"), "sin sitio para el QR queda lo que se escribe:\n{screen}");
}

/// La raya de debajo es tenue y la marca de la pestaña, no: lo de debajo no se mezcla con lo de encima.
#[test]
fn the_active_tab_stands_out() {
    use ratatui::style::Modifier;
    let desk = Desk::on(Tab::Status);
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 24)).unwrap();
    terminal.draw(|frame| trex_tui::view::draw(&desk.app, frame)).unwrap();
    let cell = |x| terminal.backend().buffer()[(x, 2)].clone();
    assert_eq!((cell(1).symbol(), cell(1).modifier.contains(Modifier::DIM), cell(20).modifier.contains(Modifier::DIM)), ("▀", false, true));
}

#[test]
fn bigger_screens_show_more() {
    let wide = Desk::on(Tab::Chats).screen(120, 40);
    assert!(wide.contains("6 Chats") && wide.contains("Asistente\n") && wide.contains("Codex\n"), "{wide}");
    assert!(Desk::on(Tab::Status).screen(140, 40).contains("▀██▀"), "sobra sitio para el cráneo");
}
