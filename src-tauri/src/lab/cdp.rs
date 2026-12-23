//! Chromium dedicado. El depurador solo escucha en loopback, con puerto aleatorio.
//! Nunca conectamos con una ventana existente ni pasamos credenciales del agente.
use super::*;
use std::{
    fs,
    net::{Ipv4Addr, TcpStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
};
use tokio_tungstenite::tungstenite::{client, Message, WebSocket};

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
pub struct Browser {
    profile: Profile,
    socket: WebSocket<TcpStream>,
    seq: u64,
    session: String,
    pub target: String,
    pub mobile: bool,
    pub console: VecDeque<Value>,
    pub network: VecDeque<Value>,
    pub dialog: Option<String>,
    pub tabs: Vec<Value>,
    pub cursor: Option<(f64, f64)>,
}
impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self
            .socket
            .send(Message::Text(r#"{"id":0,"method":"Browser.close"}"#.into()));
    }
}
fn display_url(raw: &str) -> String {
    let Ok(mut u) = reqwest::Url::parse(raw) else {
        return String::new();
    };
    if !matches!(u.scheme(), "https" | "http") {
        return "about:blank".into();
    }
    u.set_query(None);
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    clip(u.as_str(), 400)
}
fn io(err: impl std::fmt::Display) -> String {
    format!("Chromium no responde. Cierra la sesión y vuelve a abrirla. {err}")
}
impl Browser {
    pub fn alive(&mut self) -> bool {
        matches!(self.profile.child.as_mut().unwrap().try_wait(), Ok(None))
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
        stream
            .set_read_timeout(Some(Duration::from_secs(6)))
            .map_err(io)?;
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .map_err(io)?;
        stream.set_nodelay(true).map_err(io)?;
        let (socket, _) = client(format!("ws://127.0.0.1:{port}{path}"), stream)
            .map_err(|_| "Chromium rechazó la conexión de pruebas.")?;
        let mut b = Self {
            profile,
            socket,
            seq: 0,
            session: String::new(),
            target: String::new(),
            mobile: false,
            console: VecDeque::new(),
            network: VecDeque::new(),
            dialog: None,
            tabs: vec![],
            cursor: None,
        };
        b.root("Browser.setDownloadBehavior", json!({"behavior":"deny"}))?;
        b.refresh_tabs()?;
        if b.tabs.is_empty() {
            b.new_tab()?;
        } else {
            b.attach(b.tabs[0]["id"].as_str().unwrap_or("").to_owned())?;
        }
        Ok(b)
    }
    fn event(&mut self, v: &Value) {
        if v["sessionId"] != self.session {
            return;
        }
        let p = &v["params"];
        let method = v["method"].as_str().unwrap_or("");
        match method {
            "Runtime.consoleAPICalled" | "Runtime.exceptionThrown" | "Log.entryAdded" => {
                let kind = p["type"]
                    .as_str()
                    .or(p["entry"]["level"].as_str())
                    .unwrap_or("error");
                let msg = if let Some(args) = p["args"].as_array() {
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
                push(
                    &mut self.console,
                    json!({"type":kind,"text":clip(&msg,800)}),
                );
            }
            "Network.requestWillBeSent" => {
                let r = &p["request"];
                push(
                    &mut self.network,
                    json!({"id":p["requestId"],"method":r["method"],"url":display_url(r["url"].as_str().unwrap_or("")),"time":p["timestamp"]}),
                );
            }
            "Network.responseReceived" | "Network.loadingFinished" | "Network.loadingFailed" => {
                if let Some(row) = self
                    .network
                    .iter_mut()
                    .rev()
                    .find(|r| r["id"] == p["requestId"])
                {
                    if method == "Network.responseReceived" {
                        row["status"] = p["response"]["status"].clone();
                    } else {
                        row["ms"] = json!(((p["timestamp"].as_f64().unwrap_or_default()
                            - row["time"].as_f64().unwrap_or_default())
                            * 1000.)
                            .max(0.) as u64);
                        row["bytes"] = p["encodedDataLength"].clone();
                        if let Some(err) = p["errorText"].as_str() {
                            row["error"] = json!(clip(err, 100));
                        }
                    }
                }
            }
            "Page.javascriptDialogOpening" => {
                self.dialog = Some(clip(p["message"].as_str().unwrap_or("Diálogo"), 240))
            }
            "Page.javascriptDialogClosed" => self.dialog = None,
            _ => {}
        }
    }
    fn exchange(&mut self, method: &str, params: Value, page: bool) -> Result<Value, String> {
        self.seq += 1;
        let mut request = json!({"id":self.seq,"method":method,"params":params});
        if page {
            request["sessionId"] = json!(self.session);
        }
        self.socket
            .send(Message::Text(request.to_string().into()))
            .map_err(io)?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            let Message::Text(text) = self.socket.read().map_err(io)? else {
                continue;
            };
            let v: Value = serde_json::from_str(&text).map_err(io)?;
            if v["id"] == self.seq {
                if let Some(err) = v["error"]["message"].as_str() {
                    return Err(format!("{method} · {}", clip(err, 200)));
                }
                return Ok(v["result"].clone());
            }
            self.event(&v);
        }
        Err("Chromium tardó demasiado. Comprueba el estado antes de volver a actuar.".into())
    }
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.exchange(method, params, true)
    }
    pub fn root(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.exchange(method, params, false)
    }
    pub fn refresh_tabs(&mut self) -> Result<(), String> {
        let list = self.root("Target.getTargets", json!({}))?;
        self.tabs=list["targetInfos"].as_array().into_iter().flatten().filter(|t|t["type"]=="page"&&t["subtype"].is_null()).take(24).map(|t|json!({"id":t["targetId"],"title":clip(t["title"].as_str().unwrap_or(""),96),"url":display_url(t["url"].as_str().unwrap_or(""))})).collect();
        self.tabs
            .sort_by_key(|t| t["id"].as_str().unwrap_or("").to_owned());
        Ok(())
    }
    pub fn new_tab(&mut self) -> Result<(), String> {
        if self.tabs.len() >= 12 {
            return Err("Cierra una pestaña antes de abrir otra.".into());
        }
        let t = self.root("Target.createTarget", json!({"url":"about:blank"}))?;
        self.attach(
            t["targetId"]
                .as_str()
                .ok_or("No se pudo abrir la pestaña.")?
                .to_owned(),
        )
    }
    pub fn attach(&mut self, id: String) -> Result<(), String> {
        if !self.session.is_empty() {
            let _ = self.root("Target.detachFromTarget", json!({"sessionId":self.session}));
        }
        let s = self.root(
            "Target.attachToTarget",
            json!({"targetId":id,"flatten":true}),
        )?;
        self.session = s["sessionId"]
            .as_str()
            .ok_or("No se pudo activar la pestaña.")?
            .to_owned();
        self.target = id;
        self.dialog = None;
        self.cursor = None;
        self.root("Target.activateTarget", json!({"targetId":self.target}))?;
        // Solo necesitamos metadatos. Evita retener respuestas grandes en el depurador.
        self.call(
            "Network.enable",
            json!({"maxTotalBufferSize":1048576,"maxResourceBufferSize":65536,"maxPostDataSize":0}),
        )?;
        for m in ["Page.enable", "Runtime.enable", "Log.enable"] {
            self.call(m, json!({}))?;
        }
        self.device(self.mobile)
    }
    pub fn dimensions(&self) -> (u32, u32) {
        if self.mobile {
            (390, 844)
        } else {
            (1280, 800)
        }
    }
    pub fn device(&mut self, mobile: bool) -> Result<(), String> {
        let (w, h) = if mobile { (390, 844) } else { (1280, 800) };
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({"width":w,"height":h,"mobile":mobile,"deviceScaleFactor":1}),
        )?;
        self.call(
            "Emulation.setTouchEmulationEnabled",
            json!({"enabled":mobile}),
        )?;
        self.mobile = mobile;
        self.cursor = None;
        Ok(())
    }
    pub fn shot(&mut self, live: bool, full: bool) -> Result<String, String> {
        let p = if full {
            let size = self.call("Page.getLayoutMetrics", json!({}))?;
            let width = size["cssContentSize"]["width"]
                .as_f64()
                .unwrap_or_default()
                .ceil();
            let height = size["cssContentSize"]["height"]
                .as_f64()
                .unwrap_or_default()
                .ceil();
            if width < 1. || height < 1. || width.max(height) > 16384. || width * height > 12000000.
            {
                return Err(
                    "La página excede el límite de 12 megapíxeles. Captura solo la vista actual."
                        .into(),
                );
            }
            json!({"format":"png","captureBeyondViewport":true,"clip":{"x":0,"y":0,"width":width,"height":height,"scale":1}})
        } else if live {
            json!({"format":"jpeg","quality":66,"optimizeForSpeed":true})
        } else {
            json!({"format":"png"})
        };
        let mut v = self.call("Page.captureScreenshot", p)?;
        match v["data"].take() {
            Value::String(data) if data.len() <= 8 * 1024 * 1024 => Ok(data),
            _ => Err("La captura supera el límite de 8 MiB.".into()),
        }
    }
}
