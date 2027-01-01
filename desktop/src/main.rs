//! La ventana de Trex. Enseña los proyectos y los chats de los servidores, que son quienes los llevan: el de este equipo, que ella misma
//! arranca, y los de otros equipos, a los que entra por SSH.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod art;
mod backdrop;
mod chat;
mod chime;
mod clock;
mod console;
mod explore;
mod far;
mod files;
mod git;
mod header;
mod home;
mod host;
mod inbox;
mod launch;
mod launcher;
mod link;
mod look;
mod memo;
mod nav;
mod notices;
mod office;
mod over;
mod palette;
mod recover;
mod reader;
mod reveal;
mod servers;
mod settings;
mod shelf;
mod shell;
mod shortcuts;
mod sidebar;
mod split;
mod start;
mod talk;
mod terminal;
mod tray;
mod theme;
mod ui;
mod updates;
mod visit;
mod voice;

use std::path::PathBuf;
use std::process::ExitCode;

use gpui_kit::*;

use crate::host::Source;

/// `trex-desktop [--data-dir <carpeta de un servidor en marcha>] [--chat <id o título>] [--focus no]`
struct Options { source: Source, chat: Option<String>, focus: bool }

impl Options {
    fn read(mut args: impl Iterator<Item = String>) -> std::result::Result<Self, String> {
        let (mut home, mut chat, mut focus) = (std::env::var_os("TREX_DATA_DIR").map(PathBuf::from), None, true);
        while let Some(arg) = args.next() {
            let value = args.next().ok_or_else(|| format!("Falta el valor de {arg}."));
            match arg.as_str() { "--data-dir" => home = Some(value?.into()), "--chat" => chat = Some(value?), "--focus" => focus = value? != "no", _ => return Err(format!("No se conoce «{arg}».")) }
        }
        Ok(Self { source: home.map_or_else(Source::own, |home| Ok(Source::Running(home)))?, chat, focus })
    }
}

fn main() -> ExitCode {
    // `ssh` llama a este mismo programa cuando necesita una contraseña: se la pide a la ventana que está abierta y se va.
    if let Some(code) = trex_ssh::answering() { return code; }
    let options = match Options::read(std::env::args().skip(1)) { Ok(options) => options, Err(why) => { eprintln!("{why}"); return ExitCode::from(2) } };
    let data = options.source.data();
    // Las copias de los archivos de otros equipos que se abrieron la última vez.
    std::thread::spawn(files::sweep);
    // Con los mismos datos solo hay una ventana: la segunda enseña la primera y se va. Si no contesta, mejor dos que ninguna.
    let mark = host::first(data);
    if mark.is_none() && host::show_other(&options.source).is_ok() { return ExitCode::SUCCESS; }
    let (memory, source) = (data.join("ventana.json"), options.source.clone());
    let (link, news) = link::start(options.source);
    gpui_kit::application().with_assets(look::Assets).run(move |cx| {
        gpui_kit::init(cx);
        look::install(cx);
        memo::Memo::install(memory, cx);
        cx.set_global(link.clone());
        cx.set_app_identity(&host::id(), "TREX");
        cx.on_system_notification_response(notices::answer);
        voice::install(&source, cx);
        cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit(); }).detach();
        let place = WindowBounds::Windowed(Bounds::centered(None, size(px(1600.), px(1025.)), cx));
        let window = WindowOptions { focus: options.focus, window_bounds: Some(place), window_min_size: Some(size(px(760.), px(480.))),
            titlebar: Some(TitlebarOptions { title: Some("trex".into()), appears_transparent: true, ..Default::default() }), ..Default::default() };
        gpui_kit::open_window(window, cx, move |window, cx| cx.new(|cx| shell::Shell::new(link, news, &source, options.chat, window, cx))).detach_and_log_err(cx);
    });
    ExitCode::SUCCESS
}
