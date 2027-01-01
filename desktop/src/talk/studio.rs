//! Las imágenes de Codex de un chat: lo que se pidió, la biblioteca de su proyecto y el permiso para gastar su cuota. Las crea el
//! servidor (`crates/trex-core/src/images`) y siguen aunque se cierre la ventana; aquí se piden y se enseñan. De `src/images.ts`.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use base64::Engine as _;
use gpui_kit::*;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::oneshot;
use trex_engine::chat::state::{ChatItem, ToolItem, ToolStatus};
use trex_engine::config::Settings;
use trex_engine::launch::images::{image_access, image_account, image_preferences, image_profile, place_image_jobs, ImageAccess, ImageConfirm, ImageJob, ImagePreferences};

use super::composer::Composer;
use super::markdown;
use super::media::{media_type_of, read};
use super::menus::current_mode;
use super::viewer::{self, Seen};
use crate::chat::{Changed, Chat};
use crate::files::{copy_to, downloads};
use crate::home::Home;
use crate::{link, over};

mod card;
mod jobs;
mod panel;

pub use card::file_acts;
pub use jobs::{weave, Shown};
pub use panel::{Panel, Reference, Start};

/// Cuánto se ve que algo ya está hecho.
const DONE: Duration = Duration::from_millis(1600);

/// Una imagen de la biblioteca de un proyecto. `source`: de cuál salió, si se hizo a partir de otra.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Photo { pub id: String, pub path: String, pub preview: String, pub prompt: String, pub transparent: bool, pub width: u32, pub height: u32, pub source: Option<String> }

impl Photo { pub fn name(&self) -> String { format!("imagen-{}.png", self.id.get(..8).unwrap_or(&self.id)) } }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage { Approval, Queued, Running, Failed, Cancelled, Completed }

impl Stage {
    pub fn label(self) -> &'static str { match self { Self::Approval => "Por confirmar", Self::Queued => "En cola", Self::Running => "Generando", Self::Failed => "Error", Self::Cancelled => "Cancelada", Self::Completed => "Generada" } }
    pub fn active(self) -> bool { matches!(self, Self::Approval | Self::Queued | Self::Running) }
}

/// Lo que se pidió una vez: una o varias imágenes con las mismas instrucciones.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job { pub id: String, pub request_id: String, pub prompt: String, pub reference: Option<String>, pub count: usize, pub status: Stage, pub photos: Vec<Photo>, pub error: Option<String> }

/// Lo que se puede hacer con una imagen, en su tarjeta y en la respuesta que la enseña.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act { Attach, Edit, Reuse, Copy, Save }

impl Act {
    pub fn of(photo: &Photo) -> Vec<Self> { [Self::Attach, Self::Edit, Self::Reuse, Self::Copy].into_iter().filter(|act| *act != Self::Reuse || !photo.prompt.is_empty()).collect() }
    fn mark(self) -> &'static str { match self { Self::Attach => "paperclip", Self::Edit => "pencil", Self::Reuse => "rotate", Self::Copy => "copy", Self::Save => "download" } }
    fn label(self) -> &'static str { match self { Self::Attach => "Adjuntar al chat", Self::Edit => "Editar imagen", Self::Reuse => "Reutilizar instrucciones", Self::Copy => "Copiar imagen", Self::Save => "Guardar como…" } }
}

/// La imagen que Codex crea con su propia herramienta.
#[derive(Debug, Clone, PartialEq)]
enum Native { Asked, Missing, Ready(Photo), Failed(SharedString) }

pub struct Studio {
    chat: Entity<Chat>,
    home: Entity<Home>,
    /// Donde se adjunta una imagen. Un chat que solo se lee no tiene.
    composer: Option<WeakEntity<Composer>>,
    /// De qué depende el permiso: la carpeta, la cuenta y los ajustes. `None`: aquí no se crean imágenes. Si cambia se empieza de nuevo.
    binding: Option<Value>,
    pub jobs: Vec<Job>,
    pub error: Option<SharedString>,
    /// La última vez que se preguntó por los trabajos: lo que conteste una anterior no vale.
    round: u64,
    /// Tras qué elemento del hilo apareció cada trabajo.
    spots: RefCell<HashMap<String, String>>,
    library: Option<Result<Rc<Vec<Photo>>, SharedString>>,
    /// Se está leyendo, y si hay que volver a leerla después.
    reading: bool,
    again: bool,
    /// Las que nombra una respuesta y se buscaron ya: si no estaban, no se insiste.
    sought: HashSet<String>,
    /// Las de las herramientas de Codex, con la vez en que se preguntó por cada una.
    natives: HashMap<String, (Native, u64)>,
    /// Lo último que pasó con cada tarjeta.
    notes: HashMap<SharedString, SharedString>,
    done: HashSet<(String, &'static str)>,
    panel: Option<WeakEntity<Panel>>,
    /// El ancho del hilo, para repartir las imágenes en columnas.
    wide: Rc<Cell<f32>>,
}

fn ask(command: &str, args: Value, cx: &App) -> oneshot::Receiver<Result<Value, String>> { link::ask("desk.images", json!({ "command": command, "args": args }), cx) }

async fn told<T: DeserializeOwned>(answer: oneshot::Receiver<Result<Value, String>>) -> Result<T, SharedString> {
    let answer = answer.await.map_err(|_| "El servidor no contestó.")??;
    serde_json::from_value(answer).map_err(|error| format!("El servidor contestó algo que no se entiende: {error}").into())
}

/// Una imagen como la quiere el servidor cuando no está en su disco.
pub fn inline(image: &Image) -> String { format!("data:{};base64,{}", media_type_of(image.format()), base64::engine::general_purpose::STANDARD.encode(image.bytes())) }

fn copy(image: &Image, cx: &mut App) { cx.write_to_clipboard(ClipboardItem::new_image(image)); }

impl Studio {
    pub fn new(chat: Entity<Chat>, home: Entity<Home>, cx: &mut Context<Self>) -> Self {
        cx.observe(&home, |studio, _, cx| studio.bind(cx)).detach();
        // El modo del chat también da o quita el permiso.
        cx.subscribe(&chat, |studio, _, changed: &Changed, cx| if changed.whole { studio.bind(cx); }).detach();
        let mut turn = link::turns(&chat.read(cx).id, cx);
        cx.spawn(async move |studio, cx| loop {
            let now = *turn.borrow_and_update();
            if studio.update(cx, |studio, cx| if now > 0 { studio.refresh(cx); }).is_err() || turn.changed().await.is_err() { return; }
        }).detach();
        let mut studio = Self { chat, home, composer: None, binding: None, jobs: Vec::new(), error: None, round: 0, spots: RefCell::default(), library: None, reading: false, again: false, sought: HashSet::new(), natives: HashMap::new(), notes: HashMap::new(), done: HashSet::new(), panel: None, wide: Rc::new(Cell::new(724.)) };
        studio.bind(cx);
        studio
    }

    pub fn attach_to(&mut self, composer: &Entity<Composer>) { self.composer = Some(composer.downgrade()); }

    pub fn enabled(&self) -> bool { self.binding.is_some() }
    /// Los del equipo del chat, que es quien crea las imágenes y guarda su biblioteca.
    fn settings<'a>(&self, cx: &'a App) -> &'a Settings { self.home.read(cx).settings_of(&self.chat.read(cx).id) }
    pub fn prefs(&self, cx: &App) -> ImagePreferences { image_preferences(self.settings(cx).image_generation.as_ref()) }
    pub fn account(&self, cx: &App) -> SharedString { image_profile(self.settings(cx)).map(|profile| profile.name.clone().into()).unwrap_or_default() }
    fn session(&self, cx: &App) -> String { self.chat.read(cx).id.clone() }

    /// El permiso que tiene ahora el chat. Un grupo reparte él su trabajo y quien planea no crea nada.
    fn grant(&self, cx: &App) -> Option<Value> {
        let (home, chat, settings) = (self.home.read(cx), self.chat.read(cx), self.settings(cx));
        let open = home.chat(&chat.id)?;
        let blocked = chat.group.is_some() || open.tab.rest.get("workflow").is_some_and(|workflow| workflow["role"] == "planner");
        if image_access(settings, chat.provider, current_mode(chat), blocked) == ImageAccess::Disabled { return None; }
        let prefs = image_preferences(settings.image_generation.as_ref());
        Some(json!({ "cwd": home.folder(&chat.id), "account": image_account(image_profile(settings)?), "limit": prefs.limit, "confirm": prefs.confirm }))
    }

    /// Lo que no cambia el permiso no toca nada: una imagen en marcha no se pierde de vista por guardar otro ajuste.
    fn bind(&mut self, cx: &mut Context<Self>) {
        let grant = self.grant(cx);
        if grant == self.binding { return; }
        self.binding = grant;
        self.round += 1;
        (self.jobs, self.error, self.library, self.reading, self.again) = (Vec::new(), None, None, false, false);
        self.sought.clear(); self.natives.clear(); self.notes.clear();
        // Se puede cambiar de ajustes desde otra ventana con el estudio abierto.
        if self.panel.take().is_some_and(|panel| panel.upgrade().is_some()) { cx.defer(over::close); }
        self.refresh(cx);
        cx.notify();
    }

    /// Vuelve a preguntar por los trabajos.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.enabled() { return; }
        self.round += 1;
        let (round, answer) = (self.round, ask("images_jobs", json!({ "session": self.session(cx) }), cx));
        cx.spawn(async move |studio, cx| {
            let answer: Result<Option<Vec<Job>>, _> = told(answer).await;
            let _ = studio.update(cx, |studio, cx| {
                if studio.round != round { return; }
                match answer { Ok(jobs) => studio.jobs = jobs.unwrap_or_default(), Err(why) => studio.error = Some(why) }
                if studio.opened() { studio.load(cx); }
                cx.notify();
            });
        }).detach();
    }

    pub fn clear_error(&mut self, cx: &mut Context<Self>) { self.error = None; cx.notify(); }

    /// Permite una solicitud, la rechaza o la para.
    pub fn decide(&mut self, id: &str, approve: bool, cx: &mut Context<Self>) {
        let answer = ask("images_decide", json!({ "session": self.session(cx), "id": id, "approve": approve }), cx);
        cx.spawn(async move |studio, cx| if let Err(why) = told::<Value>(answer).await { let _ = studio.update(cx, |studio, cx| { studio.error = Some(why); cx.notify(); }); }).detach();
    }

    // --- La biblioteca ------------------------------------------------------------------------

    fn load(&mut self, cx: &mut Context<Self>) {
        if !self.enabled() { return; }
        if self.reading { self.again = true; return; }
        self.reading = true;
        let (bound, answer) = (self.binding.clone(), ask("images_library", json!({ "session": self.session(cx) }), cx));
        cx.spawn(async move |studio, cx| {
            let answer: Result<Option<Vec<Photo>>, _> = told(answer).await;
            let _ = studio.update(cx, |studio, cx| {
                if studio.binding != bound { return; }
                studio.reading = false;
                studio.library = Some(answer.map(|photos| Rc::new(photos.unwrap_or_default())));
                if std::mem::take(&mut studio.again) { studio.load(cx); }
                cx.notify();
            });
        }).detach();
    }

    /// Una imagen por su identificador. La biblioteca se lee una vez, y otra solo por una que le falte.
    pub fn find(&mut self, id: &str, cx: &mut Context<Self>) -> Option<Photo> {
        if !self.enabled() { return None; }
        let library = self.library.as_ref().and_then(|library| library.as_ref().ok());
        if let Some(photo) = self.jobs.iter().flat_map(|job| &job.photos).chain(library.into_iter().flat_map(|library| library.iter())).find(|photo| photo.id == id) { return Some(photo.clone()); }
        if self.sought.insert(id.into()) { self.load(cx); }
        None
    }

    /// La imagen de una herramienta de Codex, que el servidor guarda en la biblioteca al llegar.
    fn native(&mut self, tool: &ToolItem, cx: &mut Context<Self>) -> Option<Native> {
        if !self.enabled() || tool.name != "GenerateImage" || tool.status != ToolStatus::Done { return None; }
        // Si no estaba puede haber llegado ya: se vuelve a mirar cuando el servidor avisa, sin quitar lo que se ve.
        let known = self.natives.get(&tool.id).cloned();
        if let Some((known, round)) = &known { if *round == self.round || matches!(known, Native::Ready(_)) { return Some(known.clone()); } }
        let (round, shown) = (self.round, known.map_or(Native::Asked, |(known, _)| known));
        self.natives.insert(tool.id.clone(), (shown.clone(), round));
        let (id, answer) = (tool.id.clone(), ask("images_native", json!({ "session": self.session(cx), "id": tool.id }), cx));
        cx.spawn(async move |studio, cx| {
            let found = match told::<Option<Photo>>(answer).await { Ok(Some(photo)) => Native::Ready(photo), Ok(None) => Native::Missing, Err(why) => Native::Failed(why) };
            let _ = studio.update(cx, |studio, cx| { if studio.natives.get(&id).is_some_and(|(_, asked)| *asked == round) { studio.natives.insert(id, (found, round)); cx.notify(); } });
        }).detach();
        Some(shown)
    }

    // --- Dónde se ven -------------------------------------------------------------------------

    /// Los trabajos con algo que enseñar y el elemento del hilo tras el que van. Lo que ya se ve en una respuesta no se repite.
    pub fn placed(&self, items: &[ChatItem], cwd: &str) -> Vec<(Option<usize>, Shown)> {
        if !self.enabled() || self.jobs.is_empty() { return Vec::new(); }
        let known: Vec<ImageJob> = self.jobs.iter().map(|job| ImageJob { id: job.id.clone(), request_id: job.request_id.clone() }).collect();
        let spots = place_image_jobs(items, &known, &mut self.spots.borrow_mut());
        let made: HashSet<&str> = self.jobs.iter().flat_map(|job| &job.photos).map(|photo| photo.id.as_str()).collect();
        let seen = if made.is_empty() { HashSet::new() } else { markdown::pictured(items, cwd) };
        self.jobs.iter().zip(spots).filter_map(|(job, spot)| Some((spot, Shown::of(job, &seen)?))).collect()
    }

    // --- Lo que se hace con una imagen --------------------------------------------------------

    fn opened(&self) -> bool { self.panel.as_ref().is_some_and(|panel| panel.upgrade().is_some()) }

    /// Abre el estudio o, si ya lo está, empieza otra petición en él.
    pub fn open(studio: &Entity<Self>, start: Start, window: &mut Window, cx: &mut App) {
        if !studio.read(cx).enabled() { return; }
        if let Some(panel) = studio.read(cx).panel.as_ref().and_then(WeakEntity::upgrade) { panel.update(cx, |panel, cx| panel.start(start, window, cx)); return; }
        let panel = cx.new(|cx| Panel::new(studio.clone(), start, window, cx));
        studio.update(cx, |studio, cx| { studio.panel = Some(panel.downgrade()); studio.load(cx); });
        let first = panel.focus_handle(cx);
        over::open(over::Sheet::bare("Imágenes con Codex", 720., None).plain(), panel, Some(first), cx);
    }

    fn close(studio: &Entity<Self>, cx: &mut App) { if studio.update(cx, |studio, _| studio.panel.take()).is_some_and(|panel| panel.upgrade().is_some()) { over::close(cx); } }

    /// Cabe otra imagen en lo que se está escribiendo.
    fn room(&self, cx: &App) -> bool { self.composer.as_ref().and_then(WeakEntity::upgrade).is_some_and(|composer| composer.read(cx).takes_picture(cx)) }

    /// `card` es la tarjeta en la que se pulsó, donde se cuenta cómo fue. Sin ella se cuenta en un aviso.
    fn act(studio: &Entity<Self>, act: Act, photo: &Photo, name: SharedString, card: Option<SharedString>, window: &mut Window, cx: &mut App) {
        if let Some(card) = &card { studio.update(cx, |studio, cx| { studio.notes.remove(card); cx.notify(); }); }
        let tell = { let (studio, id) = (studio.clone(), photo.id.clone()); move |told: Result<&'static str, SharedString>, cx: &mut App| studio.update(cx, |studio, cx| studio.note(&id, act, card, told, cx)) };
        let (studio, photo) = (studio.clone(), photo.clone());
        match act {
            Act::Edit => Self::open(&studio, Start { prompt: String::new(), transparent: photo.transparent, reference: Some(Reference::photo(&photo, name)) }, window, cx),
            Act::Reuse => Self::open(&studio, Start { transparent: photo.transparent, reference: photo.source.map(Reference::original), prompt: photo.prompt }, window, cx),
            Act::Copy => {
                let image = read(&photo.path, cx);
                cx.spawn(async move |cx| { let image = image.await; cx.update(|cx| tell(image.map(|image| { copy(&image, cx); "Imagen copiada" }), cx)); }).detach();
            }
            Act::Attach => {
                let image = read(&photo.path, cx);
                window.spawn(cx, async move |cx| {
                    let image = image.await;
                    let _ = cx.update(|window, cx| match image {
                        Ok(image) => {
                            Self::close(&studio, cx);
                            if let Some(composer) = studio.read(cx).composer.as_ref().and_then(WeakEntity::upgrade) { composer.update(cx, |composer, cx| composer.attach_picture(&name, image.bytes().to_vec(), window, cx)); }
                        }
                        Err(why) => tell(Err(why), cx),
                    });
                }).detach();
            }
            Act::Save => {
                let chosen = cx.prompt_for_new_path(&downloads(), Some(&name));
                cx.spawn(async move |cx| {
                    let to = match chosen.await { Ok(Ok(Some(to))) => to, Ok(Err(error)) => { cx.update(|cx| tell(Err(format!("No se pudo elegir dónde guardarla: {error}").into()), cx)); return; } _ => return };
                    let saved = cx.update(|cx| copy_to(&photo.path, to, cx)).await;
                    cx.update(|cx| tell(saved.map(|()| "Copia guardada").map_err(Into::into), cx));
                }).detach();
            }
        }
    }

    fn note(&mut self, photo: &str, act: Act, card: Option<SharedString>, told: Result<&'static str, SharedString>, cx: &mut Context<Self>) {
        match (card, told) {
            (Some(card), told) => { self.notes.insert(card, told.map_or_else(|why| why, SharedString::from)); }
            (None, Err(why)) => cx.defer(move |cx| over::say(why, cx)),
            (None, Ok(_)) => {
                let key = (photo.to_string(), act.label());
                self.done.insert(key.clone());
                cx.spawn(async move |studio, cx| { cx.background_executor().timer(DONE).await; let _ = studio.update(cx, |studio, cx| { studio.done.remove(&key); cx.notify(); }); }).detach();
            }
        }
        cx.notify();
    }

    /// Enseña el original en el visor.
    fn view(studio: &Entity<Self>, photo: &Photo, card: SharedString, window: &mut Window, cx: &mut App) {
        studio.update(cx, |studio, cx| { studio.notes.remove(&card); cx.notify(); });
        let (studio, photo, image) = (studio.clone(), photo.clone(), read(&photo.path, cx));
        window.spawn(cx, async move |cx| {
            let image = image.await;
            let _ = cx.update(|window, cx| match image {
                Ok(image) => viewer::show(vec![Seen { name: photo.name().into(), image, path: Some(photo.path) }], 0, window, cx),
                Err(why) => studio.update(cx, |studio, cx| { studio.notes.insert(card, why); cx.notify(); }),
            });
        }).detach();
    }

    /// Permitir una vale para las siguientes de este chat.
    fn for_all(&self, cx: &App) -> bool { self.prefs(cx).confirm == ImageConfirm::Session }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn photo(id: char) -> Value { json!({ "id": id.to_string().repeat(64), "path": "C:/b/a.png", "preview": "C:/b/a.preview.png", "created": 1, "prompt": "Un faro", "transparent": false, "width": 10, "height": 8, "source": null }) }

    #[test]
    fn what_the_server_tells_is_understood() {
        let job: Job = serde_json::from_value(json!({ "id": "j", "prompt": "Un faro", "reference": null, "transparent": false, "count": 2, "status": "running", "photos": [photo('a')], "error": null, "requestId": "r" })).unwrap();
        assert_eq!((job.status.label(), job.status.active(), job.photos[0].name()), ("Generando", true, "imagen-aaaaaaaa.png".into()));
        for (name, active) in [("approval", true), ("queued", true), ("failed", false), ("cancelled", false), ("completed", false)] { assert_eq!(serde_json::from_value::<Stage>(json!(name)).unwrap().active(), active, "{name}"); }
    }

    #[test]
    fn instructions_are_reused_only_when_there_are_any() {
        let mut photo: Photo = serde_json::from_value(photo('a')).unwrap();
        assert_eq!(Act::of(&photo), [Act::Attach, Act::Edit, Act::Reuse, Act::Copy]);
        photo.prompt.clear();
        assert_eq!(Act::of(&photo), [Act::Attach, Act::Edit, Act::Copy]);
    }

    #[gpui_kit::test]
    fn a_copied_image_keeps_its_original(cx: &mut TestAppContext) {
        let image = Image::from_bytes(ImageFormat::Png, vec![1, 2, 3]);
        cx.update(|cx| {
            copy(&image, cx);
            let kept = cx.read_from_clipboard().unwrap();
            assert!(matches!(kept.entries(), [ClipboardEntry::Image(copied)] if copied.bytes == [1, 2, 3] && copied.format == ImageFormat::Png));
        });
        assert_eq!(inline(&image), "data:image/png;base64,AQID");
    }

    /// La cuenta y el permiso son los del equipo donde trabaja el chat, aunque aquí no haya ni Codex.
    #[gpui_kit::test]
    fn a_chat_of_another_computer_uses_its_own_codex(cx: &mut TestAppContext) {
        use crate::far::tag;
        use crate::home::Far;
        let share = |settings: Value| trex_protocol::Home {
            projects: vec![json!({ "id": "p", "name": "Casa", "path": "/srv/casa", "createdAt": 1 })], profiles: vec![], settings, ui: json!({}),
            chats: vec![trex_protocol::HomeChat { title: "a".into(), provider: "claude".into(), tab: json!({ "id": "a", "projectId": "p", "kind": "claude" }), status: trex_protocol::SessionStatus::Idle, activity: None, waits: None, updated_at: 1, branches: Vec::new() }],
        };
        let (key, mut home) = ("0a1b2c3d", Home::default());
        home.update(share(json!({})));
        home.join(Far::new(key.into(), "pi".into(), trex_ssh::Host::parse("pi@casa").unwrap()));
        home.change(key, |far| far.update(share(json!({ "profiles": [{ "id": "codex", "name": "Codex de casa", "provider": "codex", "command": "codex" }], "imageGeneration": { "enabled": true, "profileId": "codex", "agents": ["claude"], "confirm": "always", "limit": 2 } }))));
        let studio = cx.update(|cx| {
            cx.set_global(link::Link::nowhere());
            let home = cx.new(|_| home);
            [tag(Some(key), "a"), "a".into()].map(|id| { let (chat, home) = (cx.new(|_| Chat::new(id, trex_engine::Provider::Claude, link::Link::nowhere())), home.clone()); cx.new(|cx| Studio::new(chat, home, cx)) })
        });
        let seen = studio.map(|studio| studio.read_with(cx, |studio, cx| (studio.enabled(), studio.account(cx).to_string(), studio.prefs(cx).limit)));
        assert_eq!((seen[0].0, seen[0].1.as_str(), seen[0].2, seen[1].0), (true, "Codex de casa", 2, false));
    }
}
