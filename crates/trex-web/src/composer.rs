//! Donde se escribe. Los adjuntos se suben al equipo al elegirlos y el mensaje solo lleva sus nombres.
use std::ops::Range;
use std::rc::Rc;

use gloo_events::EventListener;
use serde_json::Value;
use trex_engine::chat::references::{insert_image_references, remove_image_reference, ReferenceKind};
use trex_engine::chat::remote::RemoteDetail;
use trex_engine::text::{byte_at, trim};
use wasm_bindgen::JsCast;
use web_sys::{Blob, File, HtmlElement, HtmlInputElement, HtmlTextAreaElement, ProgressEvent, Url, XmlHttpRequest};
use yew::prelude::*;

use crate::art;
use crate::chat::Desk;
use crate::client::{bearer, Action};
use crate::page;
use crate::photo;

const MAX_IMAGES: usize = 10;
const MAX_FILES: usize = 10;

fn size_of(bytes: f64) -> String {
    if bytes < 1024. { format!("{bytes} B") } else if bytes < 1024. * 1024. { format!("{} KB", (bytes / 1024.).round()) } else { format!("{:.1} MB", bytes / 1024. / 1024.) }
}

/// Una subida en marcha. Al soltarla se cancela.
struct Upload { request: XmlHttpRequest, ears: Vec<EventListener> }

impl Drop for Upload { fn drop(&mut self) { self.ears.clear(); let _ = self.request.abort(); } }

impl Upload {
    /// `XMLHttpRequest` y no `fetch`: así se ve el progreso, que con fotos grandes y por VPN importa.
    fn start(body: &Blob, name: &str, tell: Callback<Progress>) -> Result<Self, String> {
        let request = XmlHttpRequest::new().map_err(page::reason)?;
        request.open("POST", "/api/upload").map_err(page::reason)?;
        request.set_request_header("authorization", &bearer()).map_err(page::reason)?;
        request.set_request_header("x-file-name", &String::from(js_sys::encode_uri_component(if name.is_empty() { "archivo" } else { name }))).map_err(page::reason)?;
        let mut ears = Vec::new();
        if let Ok(upload) = request.upload() {
            let tell = tell.clone();
            ears.push(EventListener::new(&upload, "progress", move |event| {
                if let Some(event) = event.dyn_ref::<ProgressEvent>().filter(|event| event.length_computable() && event.total() > 0.) { tell.emit(Progress::Part(event.loaded() / event.total())); }
            }));
        }
        { let (tell, request) = (tell.clone(), request.clone()); ears.push(EventListener::new(&request.clone(), "load", move |_| {
            let body: Value = request.response_text().ok().flatten().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null);
            let status = request.status().unwrap_or(0);
            tell.emit(match body["id"].as_str().filter(|_| status == 200) {
                Some(id) => Progress::Done { id: id.into(), size: body["size"].as_f64() },
                None => Progress::Failed(body["error"].as_str().unwrap_or(if status == 413 { "El archivo pesa más de 100 MB." } else { "No se pudo subir el archivo al PC." }).into()),
            });
        })); }
        ears.push(EventListener::new(&request, "error", move |_| tell.emit(Progress::Failed("Se cortó la conexión al subir el archivo.".into()))));
        request.send_with_opt_blob(Some(body)).map_err(page::reason)?;
        Ok(Self { request, ears })
    }
}

pub enum Progress { Part(f64), Done { id: String, size: Option<f64> }, Failed(String) }

struct Attached {
    key: u32,
    kind: ReferenceKind,
    name: String,
    size: f64,
    /// La vista previa de una foto: una dirección que hay que soltar.
    preview: Option<String>,
    part: f64,
    id: Option<String>,
    error: Option<String>,
    upload: Option<Upload>,
}

impl Drop for Attached { fn drop(&mut self) { if let Some(url) = &self.preview { let _ = Url::revoke_object_url(url); } } }

impl Attached { fn uploading(&self) -> bool { self.id.is_none() && self.error.is_none() } }

#[derive(Properties, PartialEq)]
pub struct Props { pub desk: Desk, pub detail: Rc<RemoteDetail> }

pub enum Msg { Write(String), Pick(Vec<File>), /** La foto, ya reducida. */ Ready(u32, Blob), Progress(u32, Progress), Remove(u32), Send, Sent(bool) }

#[derive(Default)]
pub struct Composer { text: String, items: Vec<Attached>, next: u32, busy: bool, grown: bool, area: NodeRef, picker: NodeRef }

impl Composer {
    fn count(&self, kind: ReferenceKind) -> usize { self.items.iter().filter(|item| item.kind == kind).count() }

    /// Dónde está el cursor, o el final si no se está escribiendo.
    fn caret(&self) -> Range<usize> {
        let end = self.text.len();
        let Some(area) = self.area.cast::<HtmlTextAreaElement>() else { return end..end };
        if page::document().active_element().as_ref() != Some(area.unchecked_ref()) { return end..end; }
        // El navegador cuenta en unidades UTF-16.
        let at = |at: Result<Option<u32>, _>| at.ok().flatten().map_or(end, |at| byte_at(&self.text, at as usize));
        at(area.selection_start())..at(area.selection_end())
    }

    fn ready(&self) -> bool { (!trim(&self.text).is_empty() || !self.items.is_empty()) && self.items.iter().all(|item| item.id.is_some()) }

    fn pick(&mut self, ctx: &Context<Self>, files: Vec<File>) -> bool {
        let (pictures, others): (Vec<File>, Vec<File>) = files.into_iter().partition(|file| photo::is_picture(&file.type_()));
        let mut caret = self.caret();
        let mut changed = false;
        for (kind, mut files, most, what) in [(ReferenceKind::Image, pictures, MAX_IMAGES, "imágenes"), (ReferenceKind::File, others, MAX_FILES, "archivos")] {
            let first = self.count(kind);
            if files.len() > most - first { ctx.props().desk.toast.emit(format!("Puedes adjuntar hasta {most} {what} por mensaje.")); }
            files.truncate(most - first);
            if files.is_empty() { continue; }
            changed = true;
            // Las citas «[Imagen 1]» van donde estaba el cursor, como en el equipo.
            (self.text, caret) = insert_image_references(&self.text, caret, first, files.len(), kind);
            // Primero las imágenes y luego los archivos: así se numeran en el equipo.
            let mut place = if kind == ReferenceKind::Image { first } else { self.items.len() };
            for file in files {
                self.next += 1;
                let (key, image) = (self.next, kind == ReferenceKind::Image);
                let name = Some(file.name()).filter(|name| !name.is_empty()).unwrap_or_else(|| if image { "foto.jpg" } else { "archivo" }.into());
                let preview = image.then(|| Url::create_object_url_with_blob(&file).ok()).flatten();
                self.items.insert(place, Attached { key, kind, name, size: file.size(), preview, part: 0., id: None, error: None, upload: None });
                place += 1;
                let blob: Blob = file.unchecked_into();
                if image { ctx.link().send_future(async move { Msg::Ready(key, photo::prepare(blob).await) }); } else { ctx.link().send_message(Msg::Ready(key, blob)); }
            }
        }
        self.grown |= changed;
        changed
    }

    fn fail(&mut self, ctx: &Context<Self>, key: u32, error: String) {
        let Some(item) = self.items.iter_mut().find(|item| item.key == key) else { return };
        ctx.props().desk.toast.emit(format!("{}: {error}", item.name));
        item.error = Some(error);
    }
}

impl Component for Composer {
    type Message = Msg;
    type Properties = Props;

    fn create(_: &Context<Self>) -> Self { Self { grown: true, ..Self::default() } }

    fn update(&mut self, ctx: &Context<Self>, msg: Msg) -> bool {
        match msg {
            Msg::Write(text) => { self.text = text; self.grown = true; }
            Msg::Pick(files) => return self.pick(ctx, files),
            Msg::Ready(key, blob) => {
                let Some(item) = self.items.iter_mut().find(|item| item.key == key) else { return false };
                if item.kind == ReferenceKind::Image { item.name = photo::renamed(&item.name, &blob.type_()); }
                item.size = blob.size();
                match Upload::start(&blob, &item.name, ctx.link().callback(move |progress| Msg::Progress(key, progress))) { Ok(upload) => item.upload = Some(upload), Err(error) => self.fail(ctx, key, error) }
            }
            Msg::Progress(key, progress) => {
                let Some(item) = self.items.iter_mut().find(|item| item.key == key) else { return false };
                match progress {
                    Progress::Part(part) => item.part = part,
                    Progress::Done { id, size } => { item.part = 1.; item.id = Some(id); item.size = size.unwrap_or(item.size); }
                    Progress::Failed(error) => self.fail(ctx, key, error),
                }
            }
            Msg::Remove(key) => {
                let Some(place) = self.items.iter().position(|item| item.key == key) else { return false };
                let kind = self.items[place].kind;
                let index = self.items[..place].iter().filter(|item| item.kind == kind).count();
                self.text = remove_image_reference(&self.text, self.caret(), index, self.count(kind), kind).0;
                self.items.remove(place);
                self.grown = true;
            }
            Msg::Send => {
                if self.busy || !self.ready() { return false; }
                self.busy = true;
                let action = Action::Send { text: trim(&self.text).into(), attachments: self.items.iter().filter_map(|item| item.id.clone()).collect() };
                let desk = ctx.props().desk.clone();
                ctx.link().send_future(async move { Msg::Sent(desk.run(action).await) });
            }
            Msg::Sent(ok) => { self.busy = false; if ok { self.text.clear(); self.items.clear(); self.grown = true; } }
        }
        true
    }

    fn rendered(&mut self, _: &Context<Self>, _: bool) {
        if !std::mem::take(&mut self.grown) { return; }
        let Some(area) = self.area.cast::<HtmlElement>() else { return };
        page::set_style(&area, "height", "auto");
        page::set_style(&area, "height", format!("{}px", area.scroll_height().min(150)));
    }

    fn view(&self, ctx: &Context<Self>) -> Html {
        let detail = &ctx.props().detail;
        if let Some(why) = &detail.locked { return html! { <div class="r-composer"><div class="r-locked">{ why }</div></div> }; }
        let link = ctx.link();
        let uploading = self.items.iter().any(Attached::uploading);
        let open = { let picker = self.picker.clone(); move |_| if let Some(picker) = picker.cast::<HtmlElement>() { picker.click(); } };
        let onchange = link.callback(|event: Event| {
            let picker: HtmlInputElement = event.target_unchecked_into();
            let files = picker.files().map(|files| (0..files.length()).filter_map(|at| files.get(at)).collect()).unwrap_or_default();
            // Para que elegir el mismo archivo otra vez también cuente.
            picker.set_value("");
            Msg::Pick(files)
        });
        let mut counts = [0, 0];
        html! {
            <div class="r-composer">
                if detail.queues { <div class="r-queued">{ "se entregará al terminar el turno" }if detail.queued > 0 { { format!(" · {} en cola", detail.queued) } }</div> }
                if !self.items.is_empty() {
                    <div class="r-atts">{ for self.items.iter().map(|item| {
                        let count = &mut counts[(item.kind == ReferenceKind::File) as usize];
                        *count += 1;
                        chip(item, *count, link.callback({ let key = item.key; move |_| Msg::Remove(key) }))
                    }) }</div>
                }
                <div class="r-box">
                    <button type="button" class="r-attach" aria-label="Adjuntar fotos o archivos" onclick={open}>{ art::icon(art::PLUS, 22) }</button>
                    <input ref={self.picker.clone()} type="file" multiple=true hidden=true {onchange} />
                    <textarea ref={self.area.clone()} rows="1" value={self.text.clone()} placeholder={if detail.queues { "Escribe para encolar…" } else { "Escribe una indicación…" }} aria-label="Mensaje"
                        oninput={link.callback(|event: InputEvent| Msg::Write(event.target_unchecked_into::<HtmlTextAreaElement>().value()))} />
                    <button type="button" class="r-send" aria-label={if detail.queues { "Añadir a la cola" } else { "Enviar" }} disabled={!self.ready() || self.busy} onclick={link.callback(|_| Msg::Send)}>
                        { if self.busy || uploading { art::loader(14) } else { art::icon(art::ARROW_UP, 19) } }
                    </button>
                </div>
            </div>
        }
    }
}

fn chip(item: &Attached, number: usize, remove: Callback<MouseEvent>) -> Html {
    let name = if item.kind == ReferenceKind::Image { "Imagen" } else { "Archivo" };
    let state = if item.error.is_some() { "no se subió".into() } else if item.uploading() { format!("{} %", (item.part * 100.).round()) } else { size_of(item.size) };
    let note = item.error.as_ref().unwrap_or(&item.name);
    html! {
        <div key={item.key} class={classes!("r-att", item.error.is_some().then_some("is-error"))} title={note.clone()}>
            <span class="r-att-thumb">if let Some(url) = &item.preview { <img src={url.clone()} alt="" /> } else { { art::icon(art::FILE, 20) } }</span>
            <span class="r-att-body"><span class="r-att-ref">{ format!("[{name} {number}]") }<small>{ state }</small></span><span class="r-att-name">{ note }</span></span>
            if item.uploading() { <span class="r-att-bar" style={format!("transform:scaleX({})", item.part.max(0.04))} /> }
            <button type="button" class="r-att-x" aria-label={format!("Quitar {}", item.name)} onclick={remove}>{ art::bold(art::CLOSE, 16, 2.) }</button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_said_briefly() {
        assert_eq!([size_of(12.), size_of(2048.), size_of(1_600_000.)], ["12 B", "2 KB", "1.5 MB"]);
    }
}
