//! Escribir en la pantalla sin salirse de ella.
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

use crate::look::Look;
use crate::text::{fit, wrap};

/// Escribe dentro de un rectángulo, con columnas y filas contadas desde su esquina. Lo que cae fuera no
/// se pinta, así que quien dibuja no tiene que preguntarse si la terminal es demasiado pequeña.
pub struct Pen<'a> {
    buffer: &'a mut Buffer,
    area: Rect,
    pub look: Look,
}

impl<'a> Pen<'a> {
    pub fn new(buffer: &'a mut Buffer, area: Rect, look: Look) -> Self { Self { area: area.intersection(buffer.area), buffer, look } }

    pub fn width(&self) -> u16 { self.area.width }
    pub fn height(&self) -> u16 { self.area.height }

    /// Una parte de este rectángulo, para pintar en ella por separado.
    pub fn part(&mut self, x: u16, y: u16, width: u16, height: u16) -> Pen<'_> {
        let (x, y) = (x.min(self.area.width), y.min(self.area.height));
        let area = Rect {
            x: self.area.x + x,
            y: self.area.y + y,
            width: width.min(self.area.width - x),
            height: height.min(self.area.height - y),
        };
        Pen { buffer: &mut *self.buffer, area, look: self.look }
    }

    /// Escribe en una sola línea y dice en qué columna se quedó. Lo que no cabe acaba en «…».
    pub fn put(&mut self, x: u16, y: u16, text: &str, style: Style) -> u16 { self.put_within(x, y, self.area.width.saturating_sub(x), text, style) }

    /// Lo mismo, ocupando como mucho `room` columnas.
    pub fn put_within(&mut self, x: u16, y: u16, room: u16, text: &str, style: Style) -> u16 {
        if x >= self.area.width || y >= self.area.height { return x; }
        let room = usize::from(room.min(self.area.width - x));
        // Lo que hubiera debajo no se mezcla: una raya tenue apagaría lo que se escribe encima.
        let style = Style::reset().patch(style);
        self.buffer.set_stringn(self.area.x + x, self.area.y + y, fit(text, room), room, style).0 - self.area.x
    }

    /// Escribe un párrafo de `room` columnas y dice cuál es la fila siguiente.
    pub fn paragraph(&mut self, x: u16, y: u16, room: u16, text: &str, style: Style) -> u16 {
        let room = room.min(self.area.width.saturating_sub(x));
        let lines = wrap(text, room.into());
        for (line, row) in lines.iter().zip(y..) { self.put(x, row, line, style); }
        y.saturating_add(lines.len() as u16)
    }

    /// Pega lo que hay en otra hoja a partir de la fila `from`.
    pub fn copy(&mut self, sheet: &Buffer, from: u16) {
        for (x, y) in (0..self.area.height).flat_map(|y| (0..self.area.width).map(move |x| (x, y))) {
            if let (Some(cell), Some(to)) = (sheet.cell((x, from + y)), self.buffer.cell_mut((self.area.x + x, self.area.y + y))) { *to = cell.clone(); }
        }
    }

    /// Dónde está en la pantalla una casilla de este rectángulo, si se ve.
    pub fn position(&self, x: u16, y: u16) -> Option<(u16, u16)> {
        (x < self.area.width && y < self.area.height).then(|| (self.area.x + x, self.area.y + y))
    }
}
