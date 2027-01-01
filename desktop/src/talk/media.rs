//! Los archivos y las imágenes que se nombran en un chat. Están en el equipo del servidor: se le piden una vez y se guardan aquí.
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use base64::Engine as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::link::{self, Link};

/// Cuántas imágenes se quedan en memoria; las que se dejan de ver se vuelven a pedir.
const PICTURES: usize = 40;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo { pub exists: bool, pub is_dir: bool, pub size: u64 }

#[derive(Clone)]
pub enum Picture { Loading, Ready(Arc<Image>), Failed }

impl Picture { pub fn ready(&self) -> Option<Arc<Image>> { if let Self::Ready(image) = self { Some(image.clone()) } else { None } } }

pub struct Media {
    link: Link,
    infos: HashMap<String, Option<FileInfo>>,
    pictures: HashMap<String, Picture>,
    order: VecDeque<String>,
    /// La carpeta personal en el equipo del servidor.
    pub home: String,
}

struct Shared(Entity<Media>);
impl Global for Shared {}

impl Media {
    pub fn install(link: Link, cx: &mut App) {
        let media = cx.new(|_| Self { link, infos: HashMap::new(), pictures: HashMap::new(), order: VecDeque::new(), home: String::new() });
        cx.set_global(Shared(media));
    }

    pub fn of(cx: &App) -> Entity<Self> { cx.global::<Shared>().0.clone() }

    /// Lo que no es de un chat y se sabe al conectar.
    pub fn connected(&mut self, cx: &mut Context<Self>) {
        self.infos.clear();
        let answer = self.run("app_info", json!({}));
        cx.spawn(async move |media, cx| if let Some(info) = answer.await { let _ = media.update(cx, |media, cx| { media.home = info["homeDir"].as_str().unwrap_or_default().into(); cx.notify(); }); }).detach();
    }

    pub fn run(&self, command: &str, args: Value) -> impl std::future::Future<Output = Option<Value>> + 'static {
        let answer = self.link.ask("desk.run", json!({ "command": command, "args": args }));
        async move { answer.await.ok()?.ok() }
    }

    /// Lo que se sabe de un archivo; `None` mientras se pregunta.
    pub fn info(&mut self, path: &str, cx: &mut Context<Self>) -> Option<FileInfo> {
        if let Some(info) = self.infos.get(path) { return info.clone(); }
        self.infos.insert(path.into(), None);
        let (answer, path) = (self.run("file_info", json!({ "paths": [path] })), path.to_string());
        cx.spawn(async move |media, cx| {
            let info = answer.await.and_then(|mut found| serde_json::from_value(found.get_mut(0)?.take()).ok()).unwrap_or(FileInfo { exists: false, is_dir: false, size: 0 });
            let _ = media.update(cx, |media, cx| { media.infos.insert(path, Some(info)); cx.notify(); });
        }).detach();
        None
    }

    /// Un archivo que no estaba puede haber llegado ya.
    pub fn look_again(&mut self) { self.infos.retain(|_, info| info.as_ref().is_some_and(|info| info.exists)); }

    pub fn picture(&mut self, path: &str, cx: &mut Context<Self>) -> Picture {
        if let Some(picture) = self.pictures.get(path) { return picture.clone(); }
        self.keep(path.into(), Picture::Loading);
        let (answer, path) = (self.run("read_image_file", json!({ "path": path })), path.to_string());
        cx.spawn(async move |media, cx| {
            let read = answer.await;
            let picture = cx.background_executor().spawn(async move { read.and_then(|image| decode(image["mediaType"].as_str()?, image["data"].as_str()?)) }).await;
            let _ = media.update(cx, |media, cx| { media.pictures.insert(path, picture.map_or(Picture::Failed, Picture::Ready)); cx.notify(); });
        }).detach();
        Picture::Loading
    }

    /// La miniatura de un mensaje, que ya viene dentro de él.
    pub fn preview(&mut self, key: &str, url: &str) -> Picture {
        if let Some(picture) = self.pictures.get(key) { return picture.clone(); }
        let picture = data_url(url).map_or(Picture::Failed, Picture::Ready);
        self.keep(key.into(), picture.clone());
        picture
    }

    fn keep(&mut self, key: String, picture: Picture) {
        self.pictures.insert(key.clone(), picture);
        self.order.push_back(key);
        while self.order.len() > PICTURES { if let Some(old) = self.order.pop_front() { self.pictures.remove(&old); } }
    }
}

pub fn format_of(media_type: &str) -> Option<ImageFormat> {
    Some(match media_type { "image/png" => ImageFormat::Png, "image/jpeg" | "image/jpg" => ImageFormat::Jpeg, "image/webp" => ImageFormat::Webp, "image/gif" => ImageFormat::Gif, "image/bmp" => ImageFormat::Bmp, "image/svg+xml" => ImageFormat::Svg, _ => return None })
}

pub fn media_type_of(format: ImageFormat) -> &'static str {
    match format { ImageFormat::Jpeg => "image/jpeg", ImageFormat::Webp => "image/webp", ImageFormat::Gif => "image/gif", ImageFormat::Bmp => "image/bmp", ImageFormat::Svg => "image/svg+xml", _ => "image/png" }
}

fn decode(media_type: &str, data: &str) -> Option<Arc<Image>> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).ok()?;
    Some(Arc::new(Image::from_bytes(format_of(media_type)?, bytes)))
}

/// Lee una imagen del equipo del servidor sin guardarla aquí: para verla entera, copiarla o adjuntarla.
pub fn read(path: &str, cx: &App) -> impl std::future::Future<Output = Result<Arc<Image>, SharedString>> + 'static {
    let (answer, background) = (link::run("read_image_file", json!({ "path": path }), cx), cx.background_executor().clone());
    async move {
        let file = answer.await.map_err(|_| "El servidor no contestó.")??;
        background.spawn(async move { decode(file["mediaType"].as_str()?, file["data"].as_str()?) }).await.ok_or_else(|| "No se pudo abrir la imagen.".into())
    }
}

/// `data:image/png;base64,…`
pub fn data_url(url: &str) -> Option<Arc<Image>> {
    let (kind, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    decode(kind, data)
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn only_pictures_that_can_be_drawn_are_read() {
        assert!(data_url("data:image/png;base64,iVBORw0KGgo=").is_some());
        for bad in ["https://example.com/a.png", "data:text/html;base64,PGI+", "data:image/png;base64,¿?", "data:image/png,abc"] { assert!(data_url(bad).is_none(), "{bad}"); }
    }
}
