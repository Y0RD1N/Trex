//! La interfaz de terminal del servidor: un cliente más, que se puede cerrar sin parar nada.
//!
//! [`app`] guarda lo que hay en pantalla y decide qué hacer con cada tecla y cada respuesta, [`view`] lo
//! pinta y [`terminal`] los une con el teclado y con el servidor.
pub mod app;
pub mod art;
pub mod clock;
mod field;
pub mod look;
pub mod sample;
pub mod terminal;
pub mod text;
pub mod view;
