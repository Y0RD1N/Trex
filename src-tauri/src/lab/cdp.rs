//! Chromium dedicado. El depurador solo escucha en loopback, con puerto aleatorio.
//! Nunca conectamos con una ventana existente ni pasamos credenciales del agente.
use super::*;
use std::{
    fs,
    io::ErrorKind,
    net::{Ipv4Addr, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
};
use tokio_tungstenite::tungstenite::{
    self, client::client_with_config, protocol::WebSocketConfig, Message, WebSocket,
};

pub fn executable() -> Option<PathBuf> {
    let mut paths = Vec::new();
    if let Some(p) = std::env::var_os("TREX_CHROMIUM_PATH")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        paths.push(p);
    }
    #[cfg(windows)]
    for folder in ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"] {
        if let Some(root) = std::env::var_os(folder) {
            for p in [
                r"Google\Chrome\Application\chrome.exe",
                r"Chromium\Application\chrome.exe",
                r"Microsoft\Edge\Application\msedge.exe",
                r"BraveSoftware\Brave-Browser\Application\brave.exe",
            ] {
                paths.push(PathBuf::from(&root).join(p));
            }
        }
    }
    #[cfg(not(windows))]
    for p in [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        "/usr/bin/chromium",
        "/usr/bin/chromium-browser",
        "/usr/bin/google-chrome",
        "/opt/google/chrome/chrome",
        "/snap/bin/chromium",
    ] {
        paths.push(p.into());
    }
    paths.into_iter().find(|p| p.is_file())
}

struct Profile {
    path: PathBuf,
    child: Option<Child>,
}
impl Drop for Profile {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            for _ in 0..12 {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(35));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        for _ in 0..8 {
            if fs::remove_dir_all(&self.path).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
}
/// Tope de filas de red por pestaña. Al llenarse salen antes las que fueron bien.
const MAX_REQUESTS: usize = 240;
/// Una descarga de prueba más grande se cancela.
const MAX_DOWNLOAD: u64 = 32 * 1024 * 1024;
/// Lo que puede tardar la página en contestar a una orden que no espera a la red.
const ANSWER: Duration = Duration::from_secs(6);

#[derive(Clone, PartialEq)]
pub struct Device {
    pub width: u32,
    pub height: u32,
    pub mobile: bool,
    pub dark: bool,
    pub calm: bool,
}
impl Default for Device {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            mobile: false,
            dark: false,
            calm: false,
        }
    }
}
/// La página principal de una pestaña: qué respondió el servidor y si sigue cargando.
#[derive(Clone, Default)]
pub struct Doc {
    request: String,
    pub status: Option<u64>,
    pub error: Option<String>,
    pub loading: bool,
    pub answered: bool,
    pub settled: Option<Instant>,
    /// Todas las peticiones, también las que ya no caben en la lista.
    pub requests: u64,
    /// Sube con cada página nueva. Distingue los registros de la página actual.
    pub nav: u64,
}
/// Una pestaña. Todas siguen conectadas, así que sus errores y diálogos no se pierden al cambiar.
pub struct Page {
    pub id: String,
    session: String,
    pub title: String,
    /// Dirección completa. Al agente se le muestra con `text::safe_url`.
    pub url: String,
    pub dialog: Option<Value>,
    pub crashed: bool,
    pub doc: Doc,
    pub console: VecDeque<Value>,
    pub network: VecDeque<Value>,
}
impl Page {
    /// Solicitudes posteriores a `after` que de verdad retrasan la página. Los canales abiertos
    /// no cuentan, ni los marcos: su respuesta puede llegar por otra sesión.
    pub fn inflight(&self, after: u64) -> usize {
        self.network
            .iter()
            .filter(|r| {
                r["nav"] == self.doc.nav
                    && r["n"].as_u64().unwrap_or(0) > after
                    && r["ms"].is_null()
                    && matches!(
                        r["type"].as_str(),
                        Some("XHR" | "Fetch" | "Script" | "Stylesheet")
                    )
            })
            .count()
    }
    pub fn session(&self) -> &str {
        &self.session
    }
    pub fn tab(&self) -> Value {
        json!({"id":self.id,"title":self.title,"url":self.url,"dialog":self.dialog.as_ref().map(|_| true)})
    }
}
/// Un marco donde ejecutar la lectura. Los de otro sitio viven en su propia sesión.
#[derive(Clone, PartialEq)]
pub struct Frame {
    pub session: String,
    pub id: String,
    pub url: String,
}
pub enum Fault {
    /// Un alert, confirm o prompt detiene la página hasta que alguien responda.
    Dialog,
    Slow,
    Crashed,
    Other(String),
}
impl From<Fault> for String {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Dialog => "La página abrió un diálogo y espera respuesta.".into(),
            Fault::Slow => "La página no responde. Puede ser un bucle o una carga muy pesada. La sesión sigue abierta. Espera con lab_check o abre la dirección de nuevo.".into(),
            Fault::Crashed => "La página se bloqueó y Chromium la cerró. Ábrela de nuevo con lab_open.".into(),
            Fault::Other(text) => text,
        }
    }
}
enum Want {
    Body { page: String, request: String },
    Keep,
}
pub struct Browser {
    profile: Profile,
    socket: WebSocket<TcpStream>,
    wait: Duration,
    broken: bool,
    seq: u64,
    serial: u64,
    wants: HashMap<u64, Want>,
    answers: HashMap<u64, Result<Value, String>>,
    pages: Vec<Page>,
    /// Sesión de un marco de otro sitio → pestaña a la que pertenece y su marco.
    children: HashMap<String, (String, String)>,
    pub target: String,
    pub device: Device,
    agent: String,
    /// Otra pestaña se puso delante. Una página tapada no atiende al ratón ni se pinta.
    behind: bool,
    pub drag: Option<Value>,
    pub pressed: bool,
    pub downloads: VecDeque<Value>,
    pub cursor: Option<(f64, f64)>,
    /// En qué marco vive cada referencia entregada al agente.
    pub homes: HashMap<String, Frame>,
    pub refs: u64,
    pub site: Option<super::site::Site>,
}
impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self
            .socket
            .send(Message::Text(r#"{"id":0,"method":"Browser.close"}"#.into()));
    }
}
fn io(err: impl std::fmt::Display) -> String {
    format!("Se perdió la conexión con Chromium. Cierra la sesión con lab_close y vuelve a abrirla. {err}")
}
fn skipped(url: &str) -> bool {
    ["data:", "blob:", "about:", "chrome"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
}
/// Una página que escribe mucho en la consola no debe borrar sus propios errores.
fn push_message(list: &mut VecDeque<Value>, row: Value) {
    if list.len() >= 160 {
        let i = list.iter().position(|m| m["type"] != "error").unwrap_or(0);
        list.remove(i);
    }
    list.push_back(row);
}
/// Al llenarse, se descarta antes una respuesta correcta que un fallo.
fn push_request(list: &mut VecDeque<Value>, row: Value) {
    if list.len() >= MAX_REQUESTS {
        let bad = |r: &Value| super::ops::failed(r);
        let i = list
            .iter()
            .position(|r| !bad(r) && !r["ms"].is_null())
            .or_else(|| list.iter().position(|r| !bad(r)))
            .unwrap_or(0);
        list.remove(i);
    }
    list.push_back(row);
}
impl Browser {
    pub fn alive(&mut self) -> bool {
        !self.broken && matches!(self.profile.child.as_mut().unwrap().try_wait(), Ok(None))
    }
    pub fn launch() -> Result<Self, String> {
        let exe = executable()
            .ok_or("Instala Chrome, Chromium o Edge, o indica su ruta en TREX_CHROMIUM_PATH.")?;
        let id = crate::remote::hex(&crate::remote::random_bytes::<16>()?);
        let path = std::env::temp_dir().join(format!("trex-lab-{id}"));
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&path).map_err(io)?;
        let mut profile = Profile { path, child: None };
        let mut cmd = Command::new(exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--remote-debugging-address=127.0.0.1",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-default-apps",
                "--disable-extensions",
                "--disable-sync",
                "--disable-background-networking",
                "--disable-component-update",
                "--mute-audio",
                "--disable-notifications",
                // Sin ventana a la vista, Chromium daría a la página la prioridad de una de fondo.
                "--disable-background-timer-throttling",
                "--disable-backgrounding-occluded-windows",
                "--disable-renderer-backgrounding",
                "--disable-features=CalculateNativeWinOcclusion",
                "--disk-cache-size=33554432",
                "--window-size=1280,800",
            ])
            .arg(format!("--user-data-dir={}", profile.path.display()))
            .arg("about:blank");
        for (key, _) in std::env::vars_os() {
            let name = key.to_string_lossy().to_uppercase();
            if name.starts_with("TREX_") || name.ends_with("_TOKEN") || name.ends_with("_API_KEY") {
                cmd.env_remove(key);
            }
        }
        let mut child = cmd.spawn().map_err(io)?;
        crate::process_lifetime::adopt(&child);
        let start = Instant::now();
        let endpoint = loop {
            if let Ok(s) = fs::read_to_string(profile.path.join("DevToolsActivePort")) {
                let mut lines = s.lines();
                if let (Some(port), Some(path)) = (
                    lines.next().and_then(|v| v.parse::<u16>().ok()),
                    lines.next().filter(|p| p.starts_with("/devtools/browser/")),
                ) {
                    break Some((port, path.to_string()));
                }
            }
            if start.elapsed() > Duration::from_secs(12) || !matches!(child.try_wait(), Ok(None)) {
                break None;
            }
            std::thread::sleep(Duration::from_millis(45));
        };
        profile.child = Some(child);
        let (port, path) = endpoint.ok_or("Chromium no pudo iniciar el perfil de pruebas.")?;
        let stream =
            TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2))
                .map_err(io)?;
        stream.set_read_timeout(Some(ANSWER)).map_err(io)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(io)?;
        stream.set_nodelay(true).map_err(io)?;
        let mut limits = WebSocketConfig::default();
        limits.max_message_size = Some(64 << 20);
        limits.max_frame_size = Some(64 << 20);
        let (socket, _) = client_with_config(
            format!("ws://127.0.0.1:{port}{path}"),
            stream,
            Some(limits),
        )
        .map_err(|_| "Chromium rechazó la conexión de pruebas.")?;
        let downloads = profile.path.join("trex-downloads");
        fs::create_dir_all(&downloads).map_err(io)?;
        let mut b = Self {
            profile,
            socket,
            wait: ANSWER,
            broken: false,
            seq: 0,
            serial: 0,
            wants: HashMap::new(),
            answers: HashMap::new(),
            pages: vec![],
            children: HashMap::new(),
            target: String::new(),
            device: Device::default(),
            agent: String::new(),
            behind: false,
            drag: None,
            pressed: false,
            downloads: VecDeque::new(),
            cursor: None,
            homes: HashMap::new(),
            refs: 0,
            site: None,
        };
        // Las descargas caen en el perfil temporal con un nombre interno y se borran con él.
        b.root(
            "Browser.setDownloadBehavior",
            json!({"behavior":"allowAndName","downloadPath":downloads,"eventsEnabled":true}),
        )?;
        b.agent = b.root("Browser.getVersion", json!({}))?["userAgent"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        b.root("Target.setDiscoverTargets", json!({"discover":true}))?;
        let start = Instant::now();
        while b.pages.is_empty() && start.elapsed() < Duration::from_millis(1500) {
            b.sync()?;
        }
        match b.pages.first().map(|p| p.id.clone()) {
            Some(id) => {
                b.activate(id)?;
                b.ready();
            }
            None => b.new_tab()?,
        }
        Ok(b)
    }

    // --- Mensajes ---------------------------------------------------------------------

    fn post(&mut self, method: &str, params: Value, session: Option<&str>) -> Result<u64, String> {
        self.seq += 1;
        // Navegar recupera una página que se había caído.
        if matches!(method, "Page.navigate" | "Page.reload" | "Page.navigateToHistoryEntry") {
            if let Some(page) = self.pages.iter_mut().find(|p| Some(p.session.as_str()) == session) {
                page.crashed = false;
            }
        }
        let mut request = json!({"id":self.seq,"method":method,"params":params});
        if let Some(session) = session {
            request["sessionId"] = json!(session);
        }
        if let Err(err) = self.socket.send(Message::Text(request.to_string().into())) {
            self.broken = true;
            return Err(io(err));
        }
        Ok(self.seq)
    }
    /// Orden sin esperar respuesta. Sirve dentro de `event`, donde no se puede bloquear.
    fn fire(&mut self, method: &str, params: Value, session: &str) {
        let _ = self.post(method, params, Some(session));
    }
    fn next(&mut self, wait: Duration) -> Result<Option<Value>, String> {
        let wait = wait.max(Duration::from_millis(1));
        if self.wait != wait {
            self.socket
                .get_ref()
                .set_read_timeout(Some(wait))
                .map_err(io)?;
            self.wait = wait;
        }
        match self.socket.read() {
            Ok(Message::Text(text)) => serde_json::from_str(&text).map(Some).map_err(io),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(err))
                if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
            {
                Ok(None)
            }
            Err(err) => {
                self.broken = true;
                Err(io(err))
            }
        }
    }
    /// Reparte un mensaje. Devuelve la respuesta si nadie la había encargado.
    fn take(&mut self, v: Value) -> Option<(u64, Result<Value, String>)> {
        let Some(id) = v["id"].as_u64() else {
            self.event(&v);
            return None;
        };
        let result = match v["error"]["message"].as_str() {
            Some(err) => Err(clip(err, 200)),
            None => Ok(v["result"].clone()),
        };
        match self.wants.remove(&id) {
            None => return Some((id, result)),
            Some(Want::Keep) => {
                self.answers.insert(id, result);
            }
            Some(Want::Body { page, request }) => {
                let body = result
                    .ok()
                    .filter(|r| r["base64Encoded"] != true)
                    .and_then(|r| r["body"].as_str().map(|s| clip(s, 1500)))
                    .filter(|s| !s.trim().is_empty());
                let row = self
                    .pages
                    .iter_mut()
                    .find(|p| p.id == page)
                    .and_then(|p| p.network.iter_mut().rev().find(|r| r["id"] == request));
                if let (Some(row), Some(body)) = (row, body) {
                    row["body"] = json!(body);
                }
            }
        }
        None
    }
    fn exchange(
        &mut self,
        method: &str,
        params: Value,
        session: Option<&str>,
        limit: Duration,
    ) -> Result<Value, Fault> {
        let id = self.post(method, params, session).map_err(Fault::Other)?;
        let page = session.and_then(|s| self.owner(s));
        let start = Instant::now();
        while start.elapsed() < limit {
            // La respuesta no llega mientras haya un diálogo abierto: no sirve esperarla.
            if method != "Page.handleJavaScriptDialog"
                && page
                    .as_ref()
                    .is_some_and(|id| self.pages.iter().any(|p| p.id == *id && p.dialog.is_some()))
            {
                return Err(Fault::Dialog);
            }
            // Una página caída tampoco contesta. Lo que resuelve el navegador sí.
            if method != "Page.getNavigationHistory"
                && session.is_some_and(|s| self.pages.iter().any(|p| p.session == s && p.crashed))
            {
                return Err(Fault::Crashed);
            }
            let Some(v) = self
                .next(Duration::from_millis(100))
                .map_err(Fault::Other)?
            else {
                continue;
            };
            if let Some((got, result)) = self.take(v) {
                if got == id {
                    return result.map_err(|err| Fault::Other(format!("{method} · {err}")));
                }
            }
        }
        Err(Fault::Slow)
    }
    pub fn root(&mut self, method: &str, params: Value) -> Result<Value, String> {
        Ok(self.exchange(method, params, None, ANSWER)?)
    }
    pub fn call_in(&mut self, session: &str, method: &str, params: Value) -> Result<Value, String> {
        self.exchange(method, params, Some(session), ANSWER)
            .map_err(|fault| match (&fault, self.owner(session)) {
                // Que quien espera sepa qué pregunta la página y cómo responder.
                (Fault::Dialog, Some(id)) => self
                    .pages
                    .iter()
                    .find(|p| p.id == id)
                    .and_then(|p| p.dialog.as_ref())
                    .map(super::text::dialog)
                    .unwrap_or_else(|| fault.into()),
                _ => fault.into(),
            })
    }
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let session = self.page()?.session.clone();
        self.call_in(&session, method, params)
    }
    /// Entrada del usuario. Si abre un diálogo, la acción ya ocurrió: se informa después.
    pub fn input(&mut self, method: &str, params: Value) -> Result<(), String> {
        let session = self.page()?.session.clone();
        match self.exchange(method, params, Some(&session), ANSWER) {
            Ok(_) | Err(Fault::Dialog) => Ok(()),
            Err(other) => Err(other.into()),
        }
    }
    /// Orden cuya respuesta puede tardar lo que tarde el servidor. Se recoge con `answer`.
    pub fn begin(&mut self, method: &str, params: Value) -> Result<u64, String> {
        let session = self.page()?.session.clone();
        let id = self.post(method, params, Some(&session))?;
        self.wants.insert(id, Want::Keep);
        Ok(id)
    }
    pub fn answer(&mut self, id: u64) -> Option<Result<Value, String>> {
        self.answers.remove(&id)
    }
    /// Procesa todo lo pendiente: al volver la respuesta, los eventos anteriores ya se aplicaron.
    pub fn sync(&mut self) -> Result<(), String> {
        self.root("Browser.getVersion", json!({})).map(|_| ())
    }

    // --- Eventos ----------------------------------------------------------------------

    fn owner(&self, session: &str) -> Option<String> {
        self.pages
            .iter()
            .find(|p| p.session == session)
            .map(|p| p.id.clone())
            .or_else(|| self.children.get(session).map(|c| c.0.clone()))
    }
    fn prepare(&mut self, session: &str, page: bool) {
        // Los cuerpos se piden solo si una respuesta falla. Evita retener descargas grandes.
        self.fire(
            "Network.enable",
            json!({"maxTotalBufferSize":4194304,"maxResourceBufferSize":262144,"maxPostDataSize":0}),
            session,
        );
        for method in ["Page.enable", "Runtime.enable", "Log.enable"] {
            self.fire(method, json!({}), session);
        }
        self.fire(
            "Target.setAutoAttach",
            json!({"autoAttach":true,"waitForDebuggerOnStart":false,"flatten":true}),
            session,
        );
        if page {
            // Sin esto, arrastrar en la página iniciaría un arrastre real del sistema.
            self.fire("Input.setInterceptDrags", json!({"enabled":true}), session);
            self.fire("Emulation.setFocusEmulationEnabled", json!({"enabled":true}), session);
        }
        for (method, params) in self.emulation(page) {
            self.fire(method, params, session);
        }
    }
    fn emulation(&self, page: bool) -> Vec<(&'static str, Value)> {
        let d = &self.device;
        let mut list = vec![
            (
                "Emulation.setTouchEmulationEnabled",
                json!({"enabled":d.mobile,"maxTouchPoints":5}),
            ),
            (
                "Emulation.setEmulatedMedia",
                json!({"features":[
                    {"name":"prefers-color-scheme","value":if d.dark {"dark"} else {"light"}},
                    {"name":"prefers-reduced-motion","value":if d.calm {"reduce"} else {""}}]}),
            ),
        ];
        if page {
            list.push(("Emulation.setDeviceMetricsOverride", json!({"width":d.width,"height":d.height,"mobile":d.mobile,"deviceScaleFactor":1})));
        }
        let version = self
            .agent
            .split_once("Chrome/")
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .unwrap_or("140.0.0.0");
        list.push(("Emulation.setUserAgentOverride", if d.mobile {
            json!({"userAgent":format!("Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{version} Mobile Safari/537.36"),
                "platform":"Linux armv8l","userAgentMetadata":{"platform":"Android","platformVersion":"14","architecture":"","model":"Pixel 8","mobile":true}})
        } else {
            json!({"userAgent":""})
        }));
        list
    }
    fn root_event(&mut self, method: &str, p: &Value) {
        let info = &p["targetInfo"];
        let id = info["targetId"].as_str().unwrap_or("").to_owned();
        match method {
            "Target.targetCreated"
                if info["type"] == "page"
                    && info["subtype"].is_null()
                    && !self.pages.iter().any(|p| p.id == id) =>
            {
                let _ = self.post(
                    "Target.attachToTarget",
                    json!({"targetId":id,"flatten":true}),
                    None,
                );
            }
            "Target.attachedToTarget"
                if info["type"] == "page" && !self.pages.iter().any(|p| p.id == id) =>
            {
                let session = p["sessionId"].as_str().unwrap_or("").to_owned();
                self.pages.push(Page {
                    id,
                    session: session.clone(),
                    title: clip(info["title"].as_str().unwrap_or(""), 96),
                    url: clip(info["url"].as_str().unwrap_or(""), 4096),
                    dialog: None,
                    crashed: false,
                    doc: Doc::default(),
                    console: VecDeque::new(),
                    network: VecDeque::new(),
                });
                self.behind = true;
                self.prepare(&session, true);
            }
            "Target.targetInfoChanged" => {
                if let Some(page) = self.pages.iter_mut().find(|p| p.id == id) {
                    page.title = clip(info["title"].as_str().unwrap_or(""), 96);
                    page.url = clip(info["url"].as_str().unwrap_or(""), 4096);
                }
            }
            "Target.targetDestroyed" => {
                let id = p["targetId"].as_str().unwrap_or("");
                self.pages.retain(|p| p.id != id);
                self.children.retain(|_, (page, _)| page != id);
            }
            "Browser.downloadWillBegin" => {
                self.serial += 1;
                push(
                    &mut self.downloads,
                    json!({"n":self.serial,"guid":p["guid"],"name":clip(p["suggestedFilename"].as_str().unwrap_or("archivo"),160),"state":"inProgress","bytes":0}),
                );
            }
            "Browser.downloadProgress" => {
                let bytes = p["receivedBytes"].as_f64().unwrap_or_default() as u64;
                let total = p["totalBytes"].as_f64().unwrap_or_default() as u64;
                let folder = self.profile.path.join("trex-downloads");
                let Some(row) = self.downloads.iter_mut().find(|d| d["guid"] == p["guid"]) else {
                    return;
                };
                row["bytes"] = json!(bytes);
                row["state"] = p["state"].clone();
                // El identificador lo pone Chromium. Aun así, no se usa como ruta si no lo parece.
                let guid = p["guid"].as_str().unwrap_or("").to_owned();
                if p["state"] == "completed"
                    && !guid.is_empty()
                    && guid.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
                {
                    use std::io::Read;
                    let mut start = Vec::new();
                    if let Ok(file) = fs::File::open(folder.join(&guid)) {
                        let _ = file.take(1200).read_to_end(&mut start);
                    }
                    let text = String::from_utf8_lossy(&start);
                    if !start.is_empty() && !text.contains('\0') && !text.contains('\u{fffd}') {
                        row["text"] = json!(clip(&text, 600));
                    }
                } else if p["state"] == "inProgress" && bytes.max(total) > MAX_DOWNLOAD {
                    row["note"] = json!("Cancelada por superar 32 MiB.");
                    let _ = self.post("Browser.cancelDownload", json!({"guid":guid}), None);
                }
            }
            _ => {}
        }
    }
    fn event(&mut self, v: &Value) {
        let p = &v["params"];
        let method = v["method"].as_str().unwrap_or("");
        let Some(session) = v["sessionId"].as_str() else {
            return self.root_event(method, p);
        };
        let Some(owner) = self.owner(session) else {
            return;
        };
        if method == "Target.attachedToTarget" {
            let child = p["sessionId"].as_str().unwrap_or("").to_owned();
            if p["targetInfo"]["type"] == "iframe" {
                let frame = p["targetInfo"]["targetId"].as_str().unwrap_or("").to_owned();
                self.children.insert(child.clone(), (owner, frame));
                self.prepare(&child, false);
            }
            return;
        }
        if method == "Target.detachedFromTarget" {
            self.children.remove(p["sessionId"].as_str().unwrap_or(""));
            return;
        }
        if method == "Input.dragIntercepted" {
            self.drag = Some(p["data"].clone());
            return;
        }
        self.serial += 1;
        let serial = self.serial;
        let session = session.to_owned();
        let mut body = None;
        let Some(page) = self.pages.iter_mut().find(|p| p.id == owner) else {
            return;
        };
        let main = page.session == session;
        match method {
            "Runtime.consoleAPICalled" | "Runtime.exceptionThrown" | "Log.entryAdded" => {
                let mut kind = p["type"]
                    .as_str()
                    .or(p["entry"]["level"].as_str())
                    .unwrap_or("error");
                if kind == "warn" {
                    kind = "warning";
                }
                let mut msg = if let Some(args) = p["args"].as_array() {
                    args.iter()
                        .take(8)
                        .map(|a| {
                            clip(
                                &a["value"]
                                    .as_str()
                                    .or(a["description"].as_str())
                                    .map(String::from)
                                    .unwrap_or_else(|| a["value"].to_string()),
                                300,
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    p["exceptionDetails"]["exception"]["description"]
                        .as_str()
                        .or(p["exceptionDetails"]["text"].as_str())
                        .or(p["entry"]["text"].as_str())
                        .unwrap_or("")
                        .to_owned()
                };
                // «Failed to load resource» no dice cuál. La red ya guarda el resto.
                let source = p["entry"]["url"]
                    .as_str()
                    .or(p["stackTrace"]["callFrames"][0]["url"].as_str())
                    .filter(|u| !u.is_empty());
                if p["entry"]["source"] == "network" {
                    if let Some(url) = source {
                        msg = format!("{msg} · {}", super::text::safe_url(url));
                    }
                }
                let line = p["stackTrace"]["callFrames"][0]["lineNumber"]
                    .as_u64()
                    .or(p["entry"]["lineNumber"].as_u64());
                let at = source.map(|u| match line {
                    Some(line) => format!("{}:{}", super::text::safe_url(u), line + 1),
                    None => super::text::safe_url(u),
                });
                let network = p["entry"]["source"] == "network";
                if !(network && source.is_some_and(super::ops::favicon)) {
                    push_message(
                        &mut page.console,
                        json!({"n":serial,"nav":page.doc.nav,"type":kind,"text":clip(&msg,800),"at":at,"network":network}),
                    );
                }
            }
            "Network.requestWillBeSent" => {
                let r = &p["request"];
                let id = p["requestId"].as_str().unwrap_or("");
                if main && p["type"] == "Document" && p["frameId"] == page.id.as_str() {
                    page.doc = Doc {
                        request: id.to_owned(),
                        loading: true,
                        nav: page.doc.nav + u64::from(page.doc.request != id),
                        ..Doc::default()
                    };
                    page.crashed = false;
                }
                // Una redirección repite el identificador: la fila anterior ya terminó.
                if !p["redirectResponse"].is_null() {
                    if let Some(row) = page.network.iter_mut().rev().find(|r| r["id"] == id) {
                        row["status"] = p["redirectResponse"]["status"].clone();
                        row["ms"] = json!(elapsed(row, p));
                        row["id"] = json!(format!("{id}-{serial}"));
                    }
                }
                let url = r["url"].as_str().unwrap_or("");
                if !skipped(url) {
                    page.doc.requests += 1;
                    push_request(
                        &mut page.network,
                        json!({"n":serial,"nav":page.doc.nav,"id":id,"method":r["method"],"type":p["type"],"url":super::text::safe_url(url),"time":p["timestamp"]}),
                    );
                }
            }
            "Network.responseReceived" | "Network.loadingFinished" | "Network.loadingFailed" => {
                let response = method == "Network.responseReceived";
                let failed = method == "Network.loadingFailed";
                if main && p["requestId"] == page.doc.request.as_str() {
                    page.doc.answered = true;
                    if response {
                        page.doc.status = p["response"]["status"].as_u64();
                    } else if failed {
                        page.doc.error = Some(clip(p["errorText"].as_str().unwrap_or("error"), 100));
                        page.doc.loading = false;
                        page.doc.settled = Some(Instant::now());
                    }
                }
                let Some(row) = page
                    .network
                    .iter_mut()
                    .rev()
                    .find(|r| r["id"] == p["requestId"])
                else {
                    return;
                };
                if response {
                    row["status"] = p["response"]["status"].clone();
                    return;
                }
                row["ms"] = json!(elapsed(row, p));
                row["bytes"] = p["encodedDataLength"].clone();
                if failed {
                    // Cancelar una petición propia (cambiar de página, AbortController) no es un fallo.
                    let key = if p["canceled"] == true { "canceled" } else { "error" };
                    row[key] = json!(clip(p["errorText"].as_str().unwrap_or("error"), 100));
                } else if row["status"].as_u64().is_some_and(|s| s >= 400)
                    && matches!(row["type"].as_str(), Some("XHR" | "Fetch" | "Document"))
                {
                    body = p["requestId"].as_str().map(str::to_owned);
                }
            }
            "Page.loadEventFired" if main => {
                page.doc.loading = false;
                page.doc.settled = Some(Instant::now());
            }
            "Page.frameNavigated" if main && p["frame"]["parentId"].is_null() => {
                page.url = clip(
                    &format!(
                        "{}{}",
                        p["frame"]["url"].as_str().unwrap_or(""),
                        p["frame"]["urlFragment"].as_str().unwrap_or("")
                    ),
                    4096,
                );
                // Volver a una página guardada en memoria no pasa por la red.
                if p["type"] == "BackForwardCacheRestore" {
                    page.doc = Doc {
                        nav: page.doc.nav + 1,
                        settled: Some(Instant::now()),
                        ..Doc::default()
                    };
                }
            }
            "Page.navigatedWithinDocument" if main && p["frameId"] == page.id.as_str() => {
                page.url = clip(p["url"].as_str().unwrap_or(""), 4096);
            }
            "Page.javascriptDialogOpening" => {
                page.dialog = Some(json!({"type":p["type"],"message":clip(p["message"].as_str().unwrap_or(""),400),
                    "default":clip(p["defaultPrompt"].as_str().unwrap_or(""),400),"session":session}));
            }
            "Page.javascriptDialogClosed" => page.dialog = None,
            "Inspector.targetCrashed" if main => page.crashed = true,
            _ => {}
        }
        if let Some(request) = body {
            if let Ok(id) = self.post(
                "Network.getResponseBody",
                json!({"requestId":request}),
                Some(&session),
            ) {
                self.wants.insert(id, Want::Body { page: owner, request });
            }
        }
    }

    // --- Pestañas y dispositivo -------------------------------------------------------

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }
    pub fn page(&self) -> Result<&Page, String> {
        self.pages
            .iter()
            .find(|p| p.id == self.target)
            .ok_or_else(|| "Se cerró la página. Abre una nueva con lab_open.".into())
    }
    pub fn tabs(&self) -> Vec<Value> {
        self.pages.iter().map(Page::tab).collect()
    }
    /// Una pestaña que acaba de abrir la página. Se conecta tarde, así que se le pregunta a ella.
    pub fn retitle(&mut self, id: &str, title: &str, url: &str) {
        if let Some(page) = self.pages.iter_mut().find(|p| p.id == id) {
            page.title = clip(title, 96);
            page.url = clip(url, 4096);
        }
    }
    /// Una página cambia su título sin avisar. Chromium lo sabe si se le pregunta.
    pub fn names(&mut self) -> Result<(), String> {
        let now = self.root("Target.getTargets", json!({}))?;
        for info in now["targetInfos"].as_array().into_iter().flatten() {
            let get = |key: &str| info[key].as_str().unwrap_or("");
            self.retitle(get("targetId"), get("title"), get("url"));
        }
        Ok(())
    }
    /// Serial de lo último registrado. Lo que llegue después es consecuencia de la acción.
    pub fn mark(&self) -> u64 {
        self.serial
    }
    pub fn new_tab(&mut self) -> Result<(), String> {
        if self.pages.len() >= 12 {
            return Err("Cierra una pestaña antes de abrir otra.".into());
        }
        let t = self.root("Target.createTarget", json!({"url":"about:blank"}))?;
        let id = t["targetId"]
            .as_str()
            .ok_or("No se pudo abrir la pestaña.")?
            .to_owned();
        let start = Instant::now();
        while !self.pages.iter().any(|p| p.id == id) {
            if start.elapsed() > Duration::from_secs(4) {
                return Err("No se pudo abrir la pestaña.".into());
            }
            self.sync()?;
        }
        self.activate(id)?;
        self.ready();
        Ok(())
    }
    /// Espera a que una pestaña nueva atienda lo que pide `prepare`.
    /// Chromium 159 se cae a veces (1 de cada 50) si navega con esas órdenes a medias.
    fn ready(&mut self) {
        let _ = self.call("Page.getFrameTree", json!({}));
    }
    pub fn activate(&mut self, id: String) -> Result<(), String> {
        self.target = id;
        self.cursor = None;
        self.drag = None;
        self.pressed = false;
        self.behind = true;
        self.front()
    }
    /// Devuelve delante la pestaña en uso si otra la tapó.
    pub fn front(&mut self) -> Result<(), String> {
        if !std::mem::take(&mut self.behind) {
            return Ok(());
        }
        self.root("Target.activateTarget", json!({"targetId":self.target}))
            .map(|_| ())
    }
    pub fn close_tab(&mut self, id: &str) -> Result<(), String> {
        self.root("Target.closeTarget", json!({"targetId":id}))?;
        let start = Instant::now();
        while self.pages.iter().any(|p| p.id == id) && start.elapsed() < Duration::from_secs(2) {
            self.sync()?;
        }
        if self.pages.iter().any(|p| p.id == id) {
            return Err("La pestaña pide confirmación para cerrarse. Responde a su diálogo.".into());
        }
        if self.target == id {
            let next = self.pages.last().ok_or("Falta la otra pestaña.")?.id.clone();
            self.activate(next)?;
        }
        Ok(())
    }
    pub fn emulate(&mut self, device: Device) -> Result<(), String> {
        self.device = device;
        self.cursor = None;
        let children: Vec<_> = self.children.keys().cloned().collect();
        for session in children {
            for (method, params) in self.emulation(false) {
                self.fire(method, params, &session);
            }
        }
        for (id, session) in self
            .pages
            .iter()
            .map(|p| (p.id.clone(), p.session.clone()))
            .collect::<Vec<_>>()
        {
            for (method, params) in self.emulation(true) {
                if id == self.target {
                    self.call_in(&session, method, params)?;
                } else {
                    self.fire(method, params, &session);
                }
            }
        }
        Ok(())
    }

    // --- Marcos -----------------------------------------------------------------------

    /// El documento principal y sus marcos, también los de otro sitio.
    pub fn frames(&mut self) -> Result<Vec<Frame>, String> {
        let page = self.page()?;
        let (id, session) = (page.id.clone(), page.session.clone());
        let mut sessions = vec![session];
        sessions.extend(
            self.children
                .iter()
                .filter(|(_, (page, _))| *page == id)
                .map(|(s, _)| s.clone()),
        );
        let mut frames = Vec::new();
        for (i, session) in sessions.into_iter().enumerate() {
            let tree = match self.call_in(&session, "Page.getFrameTree", json!({})) {
                Ok(tree) => tree,
                Err(err) if i == 0 => return Err(err),
                Err(_) => continue,
            };
            let mut stack = vec![&tree["frameTree"]];
            while let Some(node) = stack.pop() {
                if frames.len() >= 24 {
                    break;
                }
                frames.push(Frame {
                    session: session.clone(),
                    id: node["frame"]["id"].as_str().unwrap_or("").to_owned(),
                    url: node["frame"]["url"].as_str().unwrap_or("").to_owned(),
                });
                stack.extend(node["childFrames"].as_array().into_iter().flatten().rev());
            }
        }
        Ok(frames)
    }
    /// Dónde empieza un marco dentro de la vista de la pestaña.
    pub fn offset(&mut self, frame: &Frame) -> Result<(f64, f64), String> {
        let (page, session) = {
            let p = self.page()?;
            (p.id.clone(), p.session.clone())
        };
        let (mut x, mut y, mut at) = (0., 0., frame.clone());
        for _ in 0..8 {
            if at.id == page {
                return Ok((x, y));
            }
            let own = self.children.get(&at.session).map(|c| c.1.clone());
            // La raíz de una sesión propia se coloca desde la del documento que la contiene.
            let hosts: Vec<String> = if own.as_ref() == Some(&at.id) {
                let mut list = vec![session.clone()];
                list.extend(
                    self.children
                        .keys()
                        .filter(|s| **s != at.session)
                        .cloned(),
                );
                list
            } else {
                vec![at.session.clone()]
            };
            let mut found = None;
            for host in hosts {
                let Ok(node) = self.call_in(&host, "DOM.getFrameOwner", json!({"frameId":at.id}))
                else {
                    continue;
                };
                let model = self.call_in(
                    &host,
                    "DOM.getBoxModel",
                    json!({"backendNodeId":node["backendNodeId"]}),
                )?;
                let quad = &model["model"]["content"];
                found = Some((
                    host,
                    quad[0].as_f64().unwrap_or_default(),
                    quad[1].as_f64().unwrap_or_default(),
                ));
                break;
            }
            let (host, dx, dy) = found.ok_or("No se pudo localizar el marco.")?;
            x += dx;
            y += dy;
            let id = if host == session {
                page.clone()
            } else {
                self.children
                    .get(&host)
                    .map(|c| c.1.clone())
                    .ok_or("El marco se cerró.")?
            };
            at = Frame { session: host, id, url: String::new() };
        }
        Err("Hay demasiados marcos anidados.".into())
    }

    // --- Capturas ---------------------------------------------------------------------

    pub fn shot(&mut self, kind: Shot) -> Result<String, String> {
        let limit = if matches!(kind, Shot::Live) {
            Duration::from_millis(2500)
        } else {
            Duration::from_secs(12)
        };
        let p = match kind {
            Shot::Live => json!({"format":"jpeg","quality":74,"optimizeForSpeed":true}),
            Shot::View => json!({"format":"png"}),
            Shot::Area(x, y, width, height) => {
                let size = self.call("Page.getLayoutMetrics", json!({}))?;
                let view = &size["cssVisualViewport"];
                json!({"format":"png","captureBeyondViewport":true,"clip":{"x":x+view["pageX"].as_f64().unwrap_or_default(),
                    "y":y+view["pageY"].as_f64().unwrap_or_default(),"width":width,"height":height,"scale":1}})
            }
            Shot::Full => {
                let size = self.call("Page.getLayoutMetrics", json!({}))?;
                let side = |key: &str| {
                    size["cssContentSize"][key]
                        .as_f64()
                        .unwrap_or_default()
                        .ceil()
                };
                let (width, height) = (side("width"), side("height"));
                if width < 1.
                    || height < 1.
                    || width.max(height) > 16384.
                    || width * height > 12000000.
                {
                    return Err("La página excede el límite de 12 megapíxeles. Captura solo la vista actual o un elemento.".into());
                }
                json!({"format":"png","captureBeyondViewport":true,"clip":{"x":0,"y":0,"width":width,"height":height,"scale":1}})
            }
        };
        let session = self.page()?.session.clone();
        let mut v = self.exchange("Page.captureScreenshot", p, Some(&session), limit)?;
        match v["data"].take() {
            Value::String(data) if data.len() <= 8 * 1024 * 1024 => Ok(data),
            _ => Err("La captura supera el límite de 8 MiB.".into()),
        }
    }
}
pub enum Shot {
    Live,
    View,
    Full,
    Area(f64, f64, f64, f64),
}
fn elapsed(row: &Value, p: &Value) -> u64 {
    ((p["timestamp"].as_f64().unwrap_or_default() - row["time"].as_f64().unwrap_or_default())
        * 1000.)
        .max(0.) as u64
}
