//! Lo que ocupa la pantalla hasta que se contesta: confirmar algo, escribir algo o poner en marcha el
//! servidor.
use ratatui::style::Style;

use super::status::put_skull;
use super::{Pen, Sheet, LEFT, WIDEST};
use crate::app::{start_options, About, App, Ask, Choice, Choose, Link};
use crate::text::width;

fn room(pen: &Pen) -> u16 { pen.width().min(WIDEST).saturating_sub(LEFT * 2) }

pub fn choice(choice: &Choice, pen: &mut Pen) -> Sheet {
    let mut y = pen.paragraph(LEFT, 0, room(pen), &choice.title, pen.look.strong()) + 1;
    for text in &choice.text { y = pen.paragraph(LEFT, y, room(pen), text, Style::new()); }
    options(&choice.options, choice.at, pen, y + 1)
}

fn options(options: &[Choose], at: usize, pen: &mut Pen, y: u16) -> Sheet {
    let look = pen.look;
    for (index, option) in options.iter().enumerate() {
        let row = y + index as u16;
        if index == at { pen.put(LEFT, row, "›", look.accent()); }
        pen.put(LEFT + 2, row, option.label, if index == at { look.strong() } else { Style::new() });
    }
    let end = y + options.len() as u16;
    let hint = options.get(at).map_or("", |option| option.hint);
    let rows = if hint.is_empty() { end } else { pen.paragraph(LEFT, end + 1, room(pen), hint, look.faint()) };
    Sheet { rows, focus: y + at as u16, caret: None }
}

pub fn ask(ask: &Ask, pen: &mut Pen) -> Sheet {
    let look = pen.look;
    let (title, text) = match ask.about {
        About::Port => ("Puerto de las conexiones", "Un número entre 1024 y 65535."),
        About::Project => ("Añadir un proyecto", "Escribe la ruta de su carpeta en este equipo. No se mueve ni se cambia nada de ella."),
    };
    let y = pen.paragraph(LEFT, 0, room(pen), title, look.strong()) + 1;
    let y = pen.paragraph(LEFT, y, room(pen), text, Style::new()) + 1;
    pen.put(LEFT, y, "›", look.accent());
    let (before, after) = ask.field.parts();
    // De una ruta más larga que la línea se ve el trozo en el que se escribe.
    let space = usize::from(room(pen).saturating_sub(3));
    let hidden = before.char_indices().map(|(at, _)| at).find(|at| width(&before[*at..]) <= space).unwrap_or(before.len());
    let caret = pen.put(LEFT + 2, y, &before[hidden..], Style::new());
    pen.put(caret, y, after, Style::new());
    let rows = ask.error.as_ref().map_or(y + 1, |error| pen.paragraph(LEFT, y + 2, room(pen), error, look.bad()));
    Sheet { rows, focus: y, caret: Some(caret) }
}

pub fn absent(app: &App, skull: bool, pen: &mut Pen) -> Sheet {
    let Link::Absent { before, reason, .. } = &app.link else { return Sheet::default() };
    let mut y = 0;
    if skull {
        put_skull(&mut pen.part(LEFT, 0, 29, 9));
        y = 10;
    }
    let title = match (reason, before) {
        (Some(_), _) => "No se puede hablar con el servidor.",
        (None, true) => "El servidor se ha parado.",
        (None, false) => "No hay ningún servidor de Trex en marcha en este equipo.",
    };
    y = pen.paragraph(LEFT, y, room(pen), title, pen.look.strong());
    if let Some(reason) = reason { y = pen.paragraph(LEFT, y, room(pen), reason, pen.look.bad()); }
    options(&start_options(&app.link), app.start(), pen, y + 1)
}
