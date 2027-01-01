//! Un JSON por línea, en los dos sentidos.
use std::io;

use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt};

/// Lee líneas enteras. Si una pasa del límite, la conexión ya no vale: no hay forma de saber dónde
/// empieza el mensaje siguiente.
pub(crate) struct Lines<R> {
    from: R,
    buffer: Vec<u8>,
    /// Hasta dónde se ha buscado ya el salto de línea.
    seen: usize,
    limit: usize,
}

impl<R: AsyncRead + Unpin> Lines<R> {
    pub fn new(from: R, limit: usize) -> Self { Self { from, buffer: Vec::new(), seen: 0, limit } }

    /// Cambia lo que puede ocupar una línea.
    pub fn allow(&mut self, limit: usize) { self.limit = limit; }

    /// La línea siguiente, sin su salto, o `None` si se cerró la conexión. Se puede abandonar a
    /// medias, por ejemplo en un `select!`: lo leído se queda aquí para la próxima vez.
    pub async fn next(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            let end = self.buffer[self.seen..].iter().position(|byte| *byte == b'\n').map(|at| self.seen + at);
            if end.unwrap_or(self.buffer.len()) > self.limit {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "El mensaje es demasiado grande."));
            }
            if let Some(end) = end {
                let rest = self.buffer.split_off(end + 1);
                let mut line = std::mem::replace(&mut self.buffer, rest);
                line.pop();
                self.seen = 0;
                return Ok(Some(line));
            }
            self.seen = self.buffer.len();
            // Con un mensaje largo se pide cada vez más, para no copiarlo a trocitos.
            self.buffer.reserve((self.buffer.len() / 2).clamp(8 * 1024, 1024 * 1024));
            if self.from.read_buf(&mut self.buffer).await? == 0 { return Ok(None); }
        }
    }
}

pub(crate) fn encode(message: &impl Serialize) -> serde_json::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lines_arrive_whole_however_they_were_cut() {
        let from = tokio_test_chunks(&[b"uno\nd", b"os", b"\n\ntres"]);
        let mut lines = Lines::new(from, 100);
        assert_eq!(lines.next().await.unwrap().unwrap(), b"uno");
        assert_eq!(lines.next().await.unwrap().unwrap(), b"dos");
        assert_eq!(lines.next().await.unwrap().unwrap(), b"");
        assert_eq!(lines.next().await.unwrap(), None, "una línea sin terminar al cerrar no es un mensaje");
    }

    #[tokio::test]
    async fn a_line_over_the_limit_is_an_error_with_or_without_its_end() {
        assert!(Lines::new(&b"12345\n"[..], 5).next().await.unwrap().is_some());
        assert!(Lines::new(&b"123456\n"[..], 5).next().await.is_err());
        assert!(Lines::new(&b"1234567890"[..], 5).next().await.is_err());
    }

    /// Un lector que entrega cada trozo por separado.
    fn tokio_test_chunks(chunks: &[&'static [u8]]) -> impl AsyncRead + Unpin {
        chunks.iter().fold(Box::new(tokio::io::empty()) as Box<dyn AsyncRead + Unpin>, |before, chunk| Box::new(before.chain(*chunk)))
    }
}
