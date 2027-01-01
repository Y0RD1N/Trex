//! Acciones limitadas. Nunca acepta comandos CDP ni programas JavaScript del modelo.
//! Cada acción se comprueba: un envío que no llega a la página es un error, no un «hecho».
use super::cdp::{Browser, Device, Frame, Shot};
use super::*;
use std::sync::OnceLock;

pub fn url(raw: &str) -> Result<String, String> {
    let u =
        reqwest::Url::parse(raw).map_err(|_| "Indica una URL completa con http:// o https://.")?;
    if raw.len() > 4096
        || !matches!(u.scheme(), "https" | "http")
        || !u.has_host()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err("Solo se admiten páginas HTTP y HTTPS sin credenciales en la dirección. Para un HTML del proyecto usa path.".into());
    }
    Ok(u.to_string())
}
/// Lo que significa un error de red de Chromium y qué hacer.
fn friendly(code: &str) -> String {
    let hint = match code {
        "net::ERR_CONNECTION_REFUSED" => "No hay ningún servidor escuchando en esa dirección. Arráncalo y revisa el puerto.",
        "net::ERR_NAME_NOT_RESOLVED" => "Ese nombre de servidor no existe.",
        "net::ERR_EMPTY_RESPONSE" | "net::ERR_CONNECTION_RESET" => "El servidor cortó la conexión sin responder. Revisa su registro.",
        "net::ERR_SSL_PROTOCOL_ERROR" => "El servidor no habla HTTPS en ese puerto. Prueba con http://.",
        "net::ERR_TOO_MANY_REDIRECTS" => "La página se redirige en bucle.",
        c if c.starts_with("net::ERR_CERT") => "El certificado HTTPS no es de confianza. Prueba con http:// en local.",
        _ => "",
    };
    format!("No se pudo abrir la página. {hint} ({code})").replace("  ", " ")
}
fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 16384)
        .ok_or_else(|| format!("Falta {key} o es demasiado largo."))
}
pub fn is_target(a: &Value) -> bool {
    ["ref", "selector", "name"].iter().any(|k| a[*k].is_string())
}
fn wanted(a: &Value) -> String {
    let role = a["role"].as_str().map(|r| format!("{r} ")).unwrap_or_default();
    a["ref"]
        .as_str()
        .map(|r| format!("la referencia {r}"))
        .or(a["selector"].as_str().map(|s| format!("el selector «{}»", clip(s, 160))))
        .unwrap_or_else(|| format!("{role}«{}»", clip(a["name"].as_str().unwrap_or(""), 120)))
}
/// La lectura de la extensión y la de este navegador, en un solo bloque.
fn bundle() -> &'static str {
    static CODE: OnceLock<String> = OnceLock::new();
    CODE.get_or_init(|| {
        let shared = [
            include_str!("../../../../extension/dom.js"),
            include_str!("../../../../extension/page.js"),
        ]
        .map(|s| s.replace("\r\n", "\n").replace("\nexport ", "\n"))
        .join("\n");
        format!("(() => {{\n{shared}\n{}\n}})();\n", include_str!("page.js"))
    })
}

#[derive(Clone)]
pub struct Found {
    pub frame: Frame,
    pub item: Value,
}
impl Found {
    fn reference(&self) -> Value {
        json!({"ref":self.item["ref"]})
    }
}
/// Espera por turnos: entre comprobaciones el panel puede mirar y tomar el control.
pub enum Wait {
    Check { args: Value, timeout: Duration, last: String },
    Load(Load),
    Settle(Box<Settle>),
}
pub enum Flow {
    Done(Value),
    Wait(Wait),
}
#[derive(Clone)]
struct Before {
    serial: u64,
    nav: u64,
    url: String,
    tabs: Vec<String>,
}
pub struct Load {
    reply: u64,
    /// `Some(true)`: Chromium aceptó la dirección sin cargar otro documento (cambió el «#»).
    accepted: Option<bool>,
    timeout: Duration,
    before: Before,
}
pub struct Settle {
    before: Before,
    action: String,
    target: Option<Found>,
    expect: Option<bool>,
    least: Duration,
    extra: Value,
}

impl Browser {
    // --- Leer la página ---------------------------------------------------------------

    fn main(&self) -> Result<Frame, String> {
        let page = self.page()?;
        Ok(Frame {
            session: page.session().to_owned(),
            id: page.id.clone(),
            url: page.url.clone(),
        })
    }
    fn evaluate(&mut self, frame: &Frame, kind: &str, a: &Value) -> Result<Value, String> {
        let page = self.page()?;
        if page.crashed {
            return Err(cdp::Fault::Crashed.into());
        }
        if let Some(d) = &page.dialog {
            return Err(text::dialog(d));
        }
        let moving = |err: String| {
            let lost = ["No frame", "Cannot find context", "context was destroyed", "Session with given id"];
            if lost.iter().any(|l| err.contains(l)) {
                "La página está cambiando. Repite en un momento.".to_owned()
            } else {
                err
            }
        };
        let context = self
            .call_in(
                &frame.session,
                "Page.createIsolatedWorld",
                json!({"frameId":frame.id,"worldName":"trex-lab"}),
            )
            .map_err(moving)?["executionContextId"]
            .clone();
        let run = format!(
            "globalThis.__trexLab ? __trexLab({}, {a}, {}) : 0",
            json!(kind),
            self.refs
        );
        for code in [run.clone(), format!("{}{run}", bundle())] {
            let v = self
                .call_in(
                    &frame.session,
                    "Runtime.evaluate",
                    json!({"contextId":context,"expression":code,"returnByValue":true,"timeout":5000}),
                )
                .map_err(moving)?;
            if !v["exceptionDetails"].is_null() {
                return Err("No se pudo leer la página. Puede ser demasiado grande o estar cambiando.".into());
            }
            let result = &v["result"]["value"];
            if result.is_object() {
                self.refs = self.refs.max(result["sequence"].as_u64().unwrap_or(0));
                return match result["error"].as_str() {
                    Some(err) => Err(clip(err, 900)),
                    None => Ok(result["value"].clone()),
                };
            }
        }
        Err("No se obtuvo un resultado de la página.".into())
    }
    fn keep(&mut self, reference: &Value, frame: &Frame) {
        if self.homes.len() > 6000 {
            self.homes.clear();
        }
        if let Some(r) = reference.as_str() {
            self.homes.insert(r.to_owned(), frame.clone());
        }
    }
    /// El elemento que indica el agente, en el documento o en cualquiera de sus marcos.
    pub fn resolve(&mut self, a: &Value, any: bool) -> Result<Found, String> {
        let known = a["ref"].as_str().and_then(|r| self.homes.get(r)).cloned();
        let frames = match known {
            Some(frame) => vec![frame],
            None => self.frames()?,
        };
        let mut arg = json!({"any":any});
        for key in ["ref", "selector", "name", "role"] {
            if let Some(value) = a[key].as_str().filter(|v| !v.is_empty()) {
                arg[key] = json!(clip(value, 1000));
            }
        }
        let (mut found, mut total, mut hidden) = (vec![], 0, 0);
        for (i, frame) in frames.iter().enumerate() {
            let v = match self.evaluate(frame, "find", &arg) {
                Ok(v) => v,
                Err(err) if i == 0 => return Err(err),
                Err(_) => continue,
            };
            total += v["total"].as_u64().unwrap_or(0);
            hidden += v["hidden"].as_u64().unwrap_or(0);
            for item in v["matches"].as_array().into_iter().flatten() {
                self.keep(&item["ref"], frame);
                found.push(Found { frame: frame.clone(), item: item.clone() });
            }
        }
        match (total, found.len()) {
            (1, 1) => Ok(found.remove(0)),
            (0, _) if hidden > 0 => Err(format!("Existe {}, pero no se ve en la página.", wanted(a))),
            (0, _) if a["ref"].is_string() => Err(format!("Ya no existe {}. Vuelve a leer la página con lab_read.", wanted(a))),
            (0, _) => Err(format!("No se encontró {}. Mira los controles con lab_read.", wanted(a))),
            _ => Err(format!(
                "Hay {total} elementos para {}. Elige uno por su referencia: {}.",
                wanted(a),
                found.iter().take(6).map(|f| text::element(&f.item)).collect::<Vec<_>>().join(", ")
            )),
        }
    }
    pub fn read(&mut self, a: &Value) -> Result<Value, String> {
        let number = |key: &str, default: u64, max: u64| a[key].as_u64().unwrap_or(default).min(max);
        let limit = number("limit", 80, 200).max(1);
        let chars = number("maxChars", 6000, 40000).max(200);
        let (offset, text_offset) = (number("offset", 0, 100000), number("textOffset", 0, 10_000_000));
        let find = ["query", "role", "within"].iter().any(|k| a[*k].is_string());
        let mut selector = a["selector"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let mut frames = self.frames()?;
        if let Some(r) = a["ref"].as_str() {
            // Una referencia señala su zona: se lee por el selector que la encuentra.
            let found = self.resolve(&json!({"ref":r}), true)?;
            let place = self.evaluate(&found.frame, "place", &found.reference())?;
            selector = place["selector"].as_str().map(str::to_owned);
            frames = vec![found.frame];
        }
        let mut out = json!({"items":[],"texts":[],"filtered":find,"width":self.device.width,"height":self.device.height,
            "dialog":self.page()?.dialog});
        let (mut skip, mut left, mut total, mut chars_left, mut text_skip) = (offset, limit, 0, chars, text_offset);
        let (mut any, mut missing, mut more_text) = (false, None, false);
        for (i, frame) in frames.iter().enumerate() {
            let mut arg = json!({"mode":if find {"find"} else if a["viewport"] == true {"viewport"} else if selector.is_some() {"section"} else {"smart"},
                "limit":left,"offset":skip,"maxChars":chars_left.max(1),"textOffset":text_skip});
            for key in ["query", "role", "within"] {
                if let Some(value) = a[key].as_str() {
                    arg[key] = json!(clip(value, 300));
                }
            }
            if let Some(css) = &selector {
                arg["selector"] = json!(clip(css, 2000));
            }
            let v = match self.evaluate(frame, "read", &arg) {
                Ok(v) => v,
                Err(err) if i == 0 && selector.is_none() => return Err(err),
                Err(err) => {
                    missing.get_or_insert(err);
                    continue;
                }
            };
            if i > 0 && v["skip"] == true {
                continue;
            }
            any = true;
            let main = frame.id == self.target;
            if main || out["title"].is_null() {
                for key in ["title", "url", "ready"] {
                    out[key] = v[key].clone();
                }
                out["status"] = v["status"].clone();
            }
            let items = v["elements"].as_array().cloned().unwrap_or_default();
            let here = v["total"].as_u64().unwrap_or(0);
            total += here;
            skip = skip.saturating_sub(here);
            left = left.saturating_sub(items.len() as u64);
            for mut item in items {
                self.keep(&item["ref"], frame);
                if !main {
                    item["frame"] = json!(frame.url);
                }
                out["items"].as_array_mut().unwrap().push(item);
            }
            let content = v["text"].as_str().unwrap_or("").trim();
            let length = v["length"].as_u64().unwrap_or(0);
            text_skip = text_skip.saturating_sub(length);
            if !find && !content.is_empty() && chars_left > 0 {
                chars_left = chars_left.saturating_sub(content.encode_utf16().count() as u64);
                out["texts"].as_array_mut().unwrap().push(json!({"frame":if main {""} else {frame.url.as_str()},"text":content}));
            }
            more_text |= !find && (v["truncated"] == true || (length > 0 && chars_left == 0));
        }
        if !any {
            return Err(missing.unwrap_or_else(|| "No se pudo leer la página.".into()));
        }
        if out["status"].is_null() {
            out["status"] = json!(self.page()?.doc.status);
        }
        out["total"] = json!(total);
        let seen = offset + limit - left;
        if seen < total && seen > offset {
            out["next"] = json!(seen);
        }
        if more_text {
            out["nextText"] = json!(text_offset + chars);
        }
        Ok(out)
    }

    // --- Puntero, dedo y teclado ------------------------------------------------------

    fn inside(&self, x: f64, y: f64) -> Result<(f64, f64), String> {
        let d = &self.device;
        if (0.0..f64::from(d.width)).contains(&x) && (0.0..f64::from(d.height)).contains(&y) {
            Ok((x, y))
        } else {
            Err(format!("El punto {x:.0}, {y:.0} queda fuera de la vista de {} × {}.", d.width, d.height))
        }
    }
    /// Un punto del marco, en píxeles de la vista. Cuenta el marco y el zoom del móvil.
    fn place(&mut self, frame: &Frame, x: f64, y: f64) -> Result<(f64, f64, f64), String> {
        let (dx, dy) = self.offset(frame)?;
        let main = self.main()?;
        let view = self.evaluate(&main, "view", &json!({}))?;
        let get = |key: &str, default: f64| view[key].as_f64().unwrap_or(default);
        let scale = get("scale", 1.);
        Ok(((x + dx - get("x", 0.)) * scale, (y + dy - get("y", 0.)) * scale, scale))
    }
    fn spot(&mut self, found: &Found, arm: bool) -> Result<(f64, f64), String> {
        let p = self.evaluate(&found.frame, "point", &json!({"ref":found.item["ref"],"arm":arm}))?;
        let (x, y) = (p["x"].as_f64().unwrap_or(-1.), p["y"].as_f64().unwrap_or(-1.));
        let (x, y, _) = self.place(&found.frame, x, y)?;
        self.inside(x, y)
    }
    /// Destino del puntero: un elemento o un punto de la última captura.
    fn aim(&mut self, a: &Value, found: Option<&Found>, arm: bool) -> Result<(f64, f64), String> {
        if let Some(found) = found {
            return self.spot(found, arm);
        }
        match (a["x"].as_f64(), a["y"].as_f64()) {
            (Some(x), Some(y)) => self.inside(x, y),
            _ => Err("Indica ref, name, selector o x,y.".into()),
        }
    }
    fn mouse(&mut self, kind: &str, x: f64, y: f64, count: u32, button: &str) -> Result<(), String> {
        let bit = if button == "right" { 2 } else { 1 };
        let held = kind == "mousePressed" || (kind == "mouseMoved" && self.pressed);
        self.input(
            "Input.dispatchMouseEvent",
            json!({"type":kind,"x":x,"y":y,"button":if kind == "mouseMoved" && !held {"none"} else {button},"buttons":if held {bit} else {0},"clickCount":count}),
        )
    }
    fn touch(&mut self, kind: &str, x: f64, y: f64) -> Result<(), String> {
        let points = if kind == "touchEnd" { json!([]) } else { json!([{"x":x,"y":y}]) };
        self.input("Input.dispatchTouchEvent", json!({"type":kind,"touchPoints":points}))
    }
    #[cfg(test)]
    pub fn center(&mut self, css: &str, scroll: bool) -> (f64, f64) {
        let found = self.resolve(&json!({"selector":css}), false).unwrap();
        if scroll {
            return self.spot(&found, false).unwrap();
        }
        let p = self.evaluate(&found.frame, "still", &found.reference()).unwrap();
        (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap())
    }
    fn click(&mut self, x: f64, y: f64, count: u32, button: &str) -> Result<(), String> {
        self.cursor = Some((x, y));
        if self.device.mobile && button == "left" {
            for _ in 0..count {
                self.touch("touchStart", x, y)?;
                self.touch("touchEnd", x, y)?;
            }
            return Ok(());
        }
        self.mouse("mouseMoved", x, y, 0, button)?;
        for i in 1..=count {
            self.mouse("mousePressed", x, y, i, button)?;
            if self.page()?.dialog.is_some() {
                break;
            }
            self.mouse("mouseReleased", x, y, i, button)?;
        }
        Ok(())
    }
    /// Pulsar, mover y soltar por separado. Lo usan el arrastre del agente y tu ratón en el panel.
    fn press(&mut self, x: f64, y: f64, count: u32) -> Result<(), String> {
        self.cursor = Some((x, y));
        self.drag = None;
        if self.device.mobile {
            self.pressed = true;
            return self.touch("touchStart", x, y);
        }
        self.mouse("mouseMoved", x, y, 0, "left")?;
        self.pressed = true;
        self.mouse("mousePressed", x, y, count, "left")
    }
    fn slide(&mut self, x: f64, y: f64) -> Result<(), String> {
        self.cursor = Some((x, y));
        if self.device.mobile {
            return if self.pressed { self.touch("touchMove", x, y) } else { Ok(()) };
        }
        match self.drag.clone() {
            Some(data) => {
                self.input("Input.dispatchDragEvent", json!({"type":"dragEnter","x":x,"y":y,"data":data}))?;
                self.input("Input.dispatchDragEvent", json!({"type":"dragOver","x":x,"y":y,"data":data}))
            }
            None => self.mouse("mouseMoved", x, y, 0, "left"),
        }
    }
    fn release(&mut self, x: f64, y: f64, count: u32) -> Result<(), String> {
        self.pressed = false;
        if self.device.mobile {
            return self.touch("touchEnd", x, y);
        }
        if let Some(data) = self.drag.take() {
            self.input("Input.dispatchDragEvent", json!({"type":"dragOver","x":x,"y":y,"data":data}))?;
            self.input("Input.dispatchDragEvent", json!({"type":"drop","x":x,"y":y,"data":data}))?;
        }
        self.mouse("mouseReleased", x, y, count, "left")
    }
    fn drag_between(&mut self, from: (f64, f64), to: (f64, f64)) -> Result<(), String> {
        self.press(from.0, from.1, 1)?;
        // Las bibliotecas de arrastre esperan un pequeño movimiento antes de empezar.
        for i in 0..=10 {
            let t = f64::from(i) / 10.;
            let nudge = if i == 0 { 6. } else { 0. };
            self.slide(from.0 + (to.0 - from.0) * t + nudge, from.1 + (to.1 - from.1) * t)?;
            std::thread::sleep(Duration::from_millis(12));
            self.sync()?;
        }
        self.release(to.0, to.1, 1)
    }
    fn key(&mut self, raw: &str, agent: bool) -> Result<(), String> {
        let key = parse_key(raw).ok_or("Tecla no admitida. Ejemplos: Enter, Escape, ArrowDown, F2, Control+K, Shift+Tab. Para escribir usa type.")?;
        // El portapapeles es el de la persona.
        if agent && key.modifiers & 6 != 0 && matches!(key.code.as_str(), "KeyC" | "KeyX" | "KeyV") {
            return Err("El portapapeles es el de la persona. Escribe con fill o type.".into());
        }
        self.stroke(&key)
    }
    fn stroke(&mut self, key: &Key) -> Result<(), String> {
        let mut down = json!({"type":if key.text.is_empty() {"rawKeyDown"} else {"keyDown"},"key":key.key,"code":key.code,
            "windowsVirtualKeyCode":key.number,"nativeVirtualKeyCode":key.number,"modifiers":key.modifiers,"text":key.text,"unmodifiedText":key.text});
        if key.modifiers & 6 != 0 && key.code == "KeyA" {
            down["commands"] = json!(["selectAll"]);
        }
        self.input("Input.dispatchKeyEvent", down)?;
        if self.page()?.dialog.is_some() {
            return Ok(());
        }
        self.input(
            "Input.dispatchKeyEvent",
            json!({"type":"keyUp","key":key.key,"code":key.code,"windowsVirtualKeyCode":key.number,"modifiers":key.modifiers}),
        )
    }
    /// Tecla a tecla mientras sea corto: hay buscadores que solo escuchan el teclado.
    fn write(&mut self, value: &str) -> Result<(), String> {
        if value.chars().count() > 200 {
            return self.input("Input.insertText", json!({"text":value}));
        }
        for c in value.chars() {
            let name = if c == '\n' { "Enter".to_owned() } else { c.to_string() };
            match parse_key(&name) {
                Some(key) => self.stroke(&key)?,
                None => self.input("Input.insertText", json!({"text":c.to_string()}))?,
            }
        }
        Ok(())
    }

    // --- Formularios ------------------------------------------------------------------

    /// Escribe y comprueba el resultado. Devuelve el valor final y si difiere del pedido.
    fn fill(&mut self, found: &Found, value: &str, append: bool) -> Result<Value, String> {
        let r = found.reference();
        let info = self.evaluate(&found.frame, "field", &r)?;
        let name = text::element(&found.item);
        let before = info["value"].as_str().unwrap_or("").to_owned();
        match info["kind"].as_str().unwrap_or("") {
            "text" => {}
            "select" => return self.choose(found, value),
            "value" => {
                let done = self.evaluate(&found.frame, "assign", &json!({"ref":found.item["ref"],"text":value}))?;
                let now = done["value"].as_str().unwrap_or("");
                if now == value {
                    return Ok(json!({"value":now}));
                }
                let format = match info["type"].as_str().unwrap_or("") {
                    "date" => "AAAA-MM-DD",
                    "time" => "HH:MM",
                    "datetime-local" => "AAAA-MM-DDTHH:MM",
                    "month" => "AAAA-MM",
                    "week" => "AAAA-W12",
                    "color" => "#rrggbb",
                    _ => "un número dentro de sus límites",
                };
                return Err(format!("{name} no aceptó «{}» y quedó en «{now}». Formato: {format}.", clip(value, 80)));
            }
            "check" => return Err(format!("{name} es una casilla. Usa check o uncheck.")),
            "file" => return Err(format!("{name} pide un archivo. Usa lab_upload.")),
            "frame" => return Err(format!("{name} es un marco. Indica el campo que tiene dentro.")),
            _ => return Err(format!("{name} no es un campo de texto.")),
        }
        self.evaluate(&found.frame, "focus", &json!({"ref":found.item["ref"],"append":append}))?;
        if append {
            self.write(value)?;
        } else if value.is_empty() {
            self.stroke(&parse_key("Backspace").unwrap())?;
        } else {
            self.input("Input.insertText", json!({"text":value}))?;
        }
        let Ok(state) = self.evaluate(&found.frame, "state", &r) else {
            return Ok(json!({"value":Value::Null}));
        };
        let clean = |s: &str| s.replace("\r\n", "\n");
        let now = clean(state["raw"].as_str().unwrap_or(""));
        let goal = if append { clean(&format!("{before}{value}")) } else { clean(value) };
        let mut out = json!({"value":state["value"]});
        if now != goal && state["gone"] != true {
            if now == clean(&before) {
                return Err(format!("{name} no aceptó el texto y sigue en «{}».", clip(state["value"].as_str().unwrap_or(""), 120)));
            }
            out["note"] = json!("El valor final no es el que escribiste. La página le da formato, lo recorta o lo rechaza.");
        }
        Ok(out)
    }
    fn choose(&mut self, found: &Found, value: &str) -> Result<Value, String> {
        self.evaluate(&found.frame, "choose", &json!({"ref":found.item["ref"],"text":value}))
    }

    // --- Operaciones ------------------------------------------------------------------

    fn before(&self) -> Result<Before, String> {
        let page = self.page()?;
        Ok(Before {
            serial: self.mark(),
            nav: page.doc.nav,
            url: page.url.clone(),
            tabs: self.pages().iter().map(|p| p.id.clone()).collect(),
        })
    }
    pub fn navigate(&mut self, a: &Value) -> Result<Flow, String> {
        let target = match a["file"].as_str() {
            Some(file) => self
                .site
                .as_ref()
                .ok_or("No se pudo servir el proyecto.")?
                .url(std::path::Path::new(file))?,
            None => url(text(a, "url")?)?,
        };
        if a["newTab"] == true {
            self.new_tab()?;
        }
        if let Some(d) = &self.page()?.dialog {
            return Err(text::dialog(d));
        }
        let before = self.before()?;
        let reply = self.begin("Page.navigate", json!({"url":target}))?;
        let timeout = Duration::from_millis(a["timeoutMs"].as_u64().unwrap_or(12000).clamp(500, 30000));
        Ok(Flow::Wait(Wait::Load(Load { reply, accepted: None, timeout, before })))
    }
    pub fn start(&mut self, op: &str, a: &Value) -> Result<Flow, String> {
        let done = |v: Value| Ok(Flow::Done(v));
        match op {
            "open" => self.navigate(a),
            "tabs" => {
                self.names()?;
                done(json!({"tabs":self.tabs(),"active":self.target,"device":self.device.describe(),"dialog":self.page()?.dialog}))
            }
            "switch" | "close_tab" => {
                let id = text(a, "id")?.to_string();
                if !self.pages().iter().any(|t| t.id == id) {
                    return Err("Pestaña desconocida. Mira las que hay con lab_tabs.".into());
                }
                if op == "switch" {
                    self.activate(id)?;
                } else {
                    if self.pages().len() == 1 {
                        return Err("Usa lab_close para finalizar la última pestaña.".into());
                    }
                    self.close_tab(&id)?;
                }
                self.names()?;
                let page = self.page()?;
                done(json!({"active":page.id,"url":page.url,"title":page.title,"dialog":page.dialog}))
            }
            "device" => {
                let device = self.device.change(a)?;
                self.emulate(device)?;
                done(json!({"device":self.device.describe(),"viewport":[self.device.width,self.device.height]}))
            }
            "read" => done(self.read(a)?),
            "inspect" => {
                let main = self.main()?;
                done(self.evaluate(&main, "inspect", a)?)
            }
            "check" => {
                if !is_target(a)
                    && !["contains", "urlContains"].iter().any(|k| a[*k].as_str().is_some_and(|s| !s.trim().is_empty()))
                    && a["noErrors"] != true
                {
                    return Err("Indica qué comprobar: ref, name, selector, contains, urlContains o noErrors.".into());
                }
                if !is_target(a) && ["value", "checked", "enabled", "count"].iter().any(|k| !a[*k].is_null()) {
                    return Err("value, checked, enabled y count necesitan ref, name o selector.".into());
                }
                let timeout = Duration::from_millis(a["timeoutMs"].as_u64().unwrap_or(3000).min(30000));
                Ok(Flow::Wait(Wait::Check { args: a.clone(), timeout, last: String::new() }))
            }
            "act" => self.act(a),
            "logs" => done(self.logs(a)?),
            "audit" => done(self.audit(a)?),
            "upload" => {
                let before = self.before()?;
                let found = self.resolve(a, true)?;
                self.watch();
                let node = self.handle(&found)?;
                self.call_in(
                    &found.frame.session,
                    "DOM.setFileInputFiles",
                    json!({"objectId":node,"files":a["paths"]}),
                )
                .map_err(|_| format!("{} no es un campo de archivo.", text::element(&found.item)))?;
                let state = self.evaluate(&found.frame, "state", &found.reference())?;
                self.settle(before, "adjuntar", Some(found), json!({"value":state["value"]}))
            }
            _ => Err("Operación no admitida.".into()),
        }
    }
    fn handle(&mut self, found: &Found) -> Result<Value, String> {
        let context = self.call_in(
            &found.frame.session,
            "Page.createIsolatedWorld",
            json!({"frameId":found.frame.id,"worldName":"trex-lab"}),
        )?;
        let v = self.call_in(
            &found.frame.session,
            "Runtime.evaluate",
            json!({"contextId":context["executionContextId"],"expression":format!("globalThis.__trexRefs?.get({})", found.item["ref"])}),
        )?;
        let id = v["result"]["objectId"].clone();
        if id.is_null() {
            return Err("El elemento ya no existe.".into());
        }
        Ok(id)
    }
    fn watch(&mut self) {
        for frame in self.frames().unwrap_or_default() {
            let _ = self.evaluate(&frame, "watch", &json!({}));
        }
    }
    fn settle(&mut self, before: Before, action: &str, target: Option<Found>, extra: Value) -> Result<Flow, String> {
        let least = Duration::from_millis(if matches!(action, "scroll" | "reload" | "back" | "forward") { 300 } else { 130 });
        Ok(Flow::Wait(Wait::Settle(Box::new(Settle {
            before,
            action: action.to_owned(),
            target,
            expect: None,
            least,
            extra,
        }))))
    }
    /// Entrada directa desde el panel. Sin esperas ni resumen: la persona ya ve la página.
    pub fn manual(&mut self, a: &Value) -> Result<Value, String> {
        let at = || -> Result<(f64, f64), String> {
            Ok((a["x"].as_f64().ok_or("Falta x.")?, a["y"].as_f64().ok_or("Falta y.")?))
        };
        let count = a["count"].as_u64().unwrap_or(1).clamp(1, 3) as u32;
        match a["action"].as_str().unwrap_or("") {
            "down" => {
                let (x, y) = self.inside(at()?.0, at()?.1)?;
                self.press(x, y, count)?;
            }
            action @ ("move" | "up") => {
                // Al soltar fuera de la vista, el gesto termina en el borde.
                let (x, y) = at()?;
                let x = x.clamp(0., f64::from(self.device.width) - 1.);
                let y = y.clamp(0., f64::from(self.device.height) - 1.);
                if action == "move" {
                    self.slide(x, y)?;
                } else {
                    self.release(x, y, count)?;
                }
            }
            "context" => {
                let (x, y) = self.inside(at()?.0, at()?.1)?;
                self.click(x, y, 1, "right")?;
            }
            "scroll" => {
                let (x, y) = self.inside(at()?.0, at()?.1)?;
                self.wheel(x, y, a)?;
            }
            "type" => {
                let value = a["text"].as_str().filter(|s| s.len() <= 16384).ok_or("El texto es demasiado largo.")?;
                self.write(value)?;
            }
            "paste" => {
                let value = a["text"].as_str().filter(|s| s.len() <= 16384).ok_or("El texto es demasiado largo.")?;
                self.input("Input.insertText", json!({"text":value}))?;
            }
            "key" => self.key(text(a, "key")?, false)?,
            _ => return Err("Acción no admitida.".into()),
        }
        Ok(json!(true))
    }
    fn wheel(&mut self, x: f64, y: f64, a: &Value) -> Result<(), String> {
        self.cursor = Some((x, y));
        let part = |key: &str, default: f64| a[key].as_f64().unwrap_or(default).clamp(-20000., 20000.);
        self.input(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseWheel","x":x,"y":y,"deltaX":part("dx",0.),"deltaY":part("dy",if a["dx"].is_number() {0.} else {480.})}),
        )
    }
    fn act(&mut self, a: &Value) -> Result<Flow, String> {
        let action = text(a, "action")?.to_owned();
        if matches!(action.as_str(), "accept" | "dismiss") {
            let Some(d) = self.page()?.dialog.clone() else {
                return Err("No hay ningún diálogo abierto.".into());
            };
            let before = self.before()?;
            let answer = a["text"].as_str().or(d["default"].as_str()).unwrap_or("");
            self.call_in(
                d["session"].as_str().unwrap_or(""),
                "Page.handleJavaScriptDialog",
                json!({"accept":action=="accept","promptText":answer}),
            )?;
            // La página retoma el clic que la detuvo. La vigilancia de ese clic sigue puesta.
            return self.settle(before, &action, None, json!({}));
        }
        if let Some(d) = &self.page()?.dialog {
            return Err(text::dialog(d));
        }
        let before = self.before()?;
        let found = if is_target(a) { Some(self.resolve(a, false)?) } else { None };
        let need = || found.clone().ok_or_else(|| "Indica ref, name o selector.".to_owned());
        let value = || a["text"].as_str().filter(|s| s.len() <= 16384).ok_or("Indica text (máximo 16 KiB).");
        let mut extra = json!({});
        let mut expect = None;
        match action.as_str() {
            "click" | "double_click" | "right_click" | "check" | "uncheck" => {
                if matches!(action.as_str(), "check" | "uncheck") {
                    let found = need()?;
                    let goal = action == "check";
                    let state = self.evaluate(&found.frame, "state", &found.reference())?;
                    match state["checked"].as_bool() {
                        None => return Err(format!("{} no es una casilla.", text::element(&found.item))),
                        Some(now) if now == goal => {
                            return Ok(Flow::Done(json!({"action":action,"target":found.item,"now":state,"note":"Ya estaba así. No se tocó."})));
                        }
                        _ => expect = Some(goal),
                    }
                }
                let (x, y) = self.aim(a, found.as_ref(), true)?;
                self.watch();
                self.click(x, y, if action == "double_click" { 2 } else { 1 }, if action == "right_click" { "right" } else { "left" })?;
                self.landed(found.as_ref())?;
            }
            "hover" => {
                let (x, y) = self.aim(a, found.as_ref(), false)?;
                self.watch();
                self.cursor = Some((x, y));
                self.mouse("mouseMoved", x, y, 0, "left")?;
            }
            "scroll" => {
                let (x, y) = if found.is_none() && a["x"].is_null() {
                    (f64::from(self.device.width) / 2., f64::from(self.device.height) / 2.)
                } else {
                    self.aim(a, found.as_ref(), false)?
                };
                self.watch();
                self.mouse("mouseMoved", x, y, 0, "left")?;
                self.wheel(x, y, a)?;
            }
            "drag" => {
                let mut to = json!({"ref":a["toRef"],"name":a["toName"],"selector":a["toSelector"]});
                let goal = if is_target(&to) { Some(self.resolve(&to, false)?) } else { None };
                to["x"] = a["toX"].clone();
                to["y"] = a["toY"].clone();
                let mut from = self.aim(a, found.as_ref(), false)?;
                let end = self.aim(&to, goal.as_ref(), false).map_err(|e| format!("Destino. {e}"))?;
                // Llevar el destino a la vista pudo mover el origen.
                if let Some(found) = &found {
                    let r = self.evaluate(&found.frame, "still", &found.reference())?;
                    let (x, y, _) = self.place(&found.frame, r["x"].as_f64().unwrap_or(-1.), r["y"].as_f64().unwrap_or(-1.))?;
                    from = self.inside(x, y).map_err(|_| "El origen y el destino no caben a la vez en la vista. Usa una pantalla más alta con lab_device.".to_owned())?;
                }
                self.watch();
                self.drag_between(from, end)?;
            }
            "fill" | "type" => {
                let value = value()?;
                self.watch();
                match &found {
                    Some(found) => extra = self.fill(found, value, action == "type")?,
                    None if action == "type" => self.write(value)?,
                    None => return Err("Indica ref, name o selector.".into()),
                }
                if a["submit"] == true {
                    self.key("Enter", true)?;
                }
            }
            "select" => {
                let found = need()?;
                let value = value()?;
                self.watch();
                extra = self.choose(&found, value)?;
            }
            "key" => {
                let key = text(a, "key")?.to_owned();
                self.watch();
                if let Some(found) = &found {
                    self.evaluate(&found.frame, "focus", &json!({"ref":found.item["ref"],"append":true}))?;
                }
                self.key(&key, true)?;
                extra = json!({"value":key});
            }
            "reload" => {
                self.watch();
                self.call("Page.reload", json!({}))?;
            }
            "back" | "forward" => {
                let history = self.call("Page.getNavigationHistory", json!({}))?;
                let i = history["currentIndex"].as_i64().unwrap_or(-1) + if action == "back" { -1 } else { 1 };
                let id = usize::try_from(i)
                    .ok()
                    .and_then(|i| history["entries"][i]["id"].as_i64())
                    .ok_or("No hay otra página en esa dirección.")?;
                self.watch();
                self.call("Page.navigateToHistoryEntry", json!({"entryId":id}))?;
            }
            _ => return Err("Acción no admitida.".into()),
        };
        let mut flow = self.settle(before, &action, found, extra)?;
        if let Flow::Wait(Wait::Settle(s)) = &mut flow {
            s.expect = expect;
        }
        Ok(flow)
    }
    /// Un clic que otra capa se queda no es un clic en el elemento.
    fn landed(&mut self, found: Option<&Found>) -> Result<(), String> {
        let Some(found) = found.filter(|_| self.page().is_ok_and(|p| p.dialog.is_none())) else {
            return Ok(());
        };
        match self.evaluate(&found.frame, "landed", &json!({})) {
            Ok(v) if v["landed"] == false => Err(format!(
                "El clic salió, pero {} no lo recibió. Otra capa puede estar encima. Mira la página con lab_screenshot.",
                text::element(&found.item)
            )),
            _ => Ok(()),
        }
    }

    // --- Esperas ----------------------------------------------------------------------

    pub fn resume(&mut self, wait: &mut Wait, elapsed: Duration) -> Result<Option<Value>, String> {
        self.sync()?;
        match wait {
            Wait::Load(load) => self.loaded(load, elapsed),
            Wait::Settle(settle) => self.settled(settle, elapsed),
            Wait::Check { args, timeout, last } => {
                let result = self.checked(args);
                match result {
                    Ok(v) if v["pass"] == true => return Ok(Some(v)),
                    Ok(v) => *last = v["actual"].as_str().unwrap_or("").to_owned(),
                    Err(err) if self.page()?.dialog.is_some() => return Err(err),
                    Err(err) => *last = err,
                }
                if elapsed < *timeout {
                    return Ok(None);
                }
                let page = self.page()?;
                let mut hint = String::new();
                if page.doc.loading {
                    hint += " La página sigue cargando.";
                }
                let errors = self.trouble(0, true).0.len();
                if errors > 0 && args["noErrors"] != true {
                    hint += &format!(" Hay {errors} errores de consola: míralos con lab_logs.");
                }
                Err(format!("✗ No se cumplió en {:.1} s. {last}.{hint}", elapsed.as_secs_f64()))
            }
        }
    }
    fn checked(&mut self, a: &Value) -> Result<Value, String> {
        let (mut pass, mut actual) = (true, vec![]);
        if let Some(part) = a["urlContains"].as_str() {
            let main = self.main()?;
            let url = self.evaluate(&main, "view", &json!({}))?["url"].as_str().unwrap_or("").to_owned();
            pass &= url.contains(part);
            actual.push(format!("dirección {}", text::safe_url(&url)));
        }
        if a["noErrors"] == true {
            let (console, network) = self.trouble(0, true);
            pass &= console.is_empty() && network.is_empty();
            actual.push(format!("{} errores de consola y {} peticiones fallidas", console.len(), network.len()));
            actual.extend(console.iter().rev().take(2).map(text::message));
            actual.extend(network.iter().rev().take(2).map(text::request));
        }
        if is_target(a) || a["contains"].is_string() {
            let frames = match a["ref"].as_str().and_then(|r| self.homes.get(r)) {
                Some(frame) => vec![frame.clone()],
                None => self.frames()?,
            };
            let (mut hits, mut seen, mut best) = (0, 0, None);
            for (i, frame) in frames.iter().enumerate() {
                let v = match self.evaluate(frame, "check", a) {
                    Ok(v) => v,
                    Err(err) if i == 0 => return Err(err),
                    Err(_) => continue,
                };
                let count = |k: &str| v[k].as_u64().unwrap_or(0);
                hits += count("pass");
                seen += count("seen");
                if best.is_none() || count("pass") > 0 || (is_target(a) && count("total") > 0) {
                    best = v["actual"].as_str().map(str::to_owned);
                }
            }
            let ok = match a["count"].as_u64() {
                Some(n) => hits == n,
                None => hits > 0,
            };
            pass &= if a["hidden"] == true { hits == 0 } else { ok };
            if a["count"].is_u64() {
                actual.push(format!("{seen} visibles"));
            }
            actual.extend(best);
        }
        Ok(json!({"pass":pass,"actual":actual.join(" · ")}))
    }
    /// Errores de consola y peticiones fallidas posteriores a `after`. Con `page`, solo de esta página.
    pub fn trouble(&self, after: u64, page: bool) -> (Vec<Value>, Vec<Value>) {
        let Ok(p) = self.page() else { return (vec![], vec![]) };
        let recent = |r: &&Value| r["n"].as_u64().unwrap_or(0) > after && (!page || r["nav"] == p.doc.nav);
        (
            p.console.iter().filter(recent).filter(|m| matches!(m["type"].as_str(), Some("error" | "assert")) && m["network"] != true).cloned().collect(),
            p.network.iter().filter(recent).filter(|r| failed(r)).cloned().collect(),
        )
    }
    fn downloading(&self, before: &Before) -> bool {
        self.downloads
            .iter()
            .any(|d| d["n"].as_u64().unwrap_or(0) > before.serial && d["state"] == "inProgress")
    }
    fn arriving(&mut self, before: &Before) -> Result<bool, String> {
        let fresh: Vec<_> = self
            .pages()
            .iter()
            .filter(|p| !before.tabs.contains(&p.id) && p.dialog.is_none() && !p.crashed)
            .map(|p| Frame { session: p.session().to_owned(), id: p.id.clone(), url: p.url.clone() })
            .collect();
        for frame in fresh {
            let Ok(v) = self.evaluate(&frame, "view", &json!({})) else { return Ok(true) };
            let url = v["url"].as_str().unwrap_or("");
            if v["ready"] != "complete" || (url == "about:blank" && frame.url != url) {
                return Ok(true);
            }
            self.retitle(&frame.id, v["title"].as_str().unwrap_or(""), url);
        }
        Ok(false)
    }
    /// Lo que ocurrió desde `before`, para contarlo tras abrir o actuar.
    fn effects(&mut self, before: &Before, out: &mut Value) -> Result<(), String> {
        let (console, network) = self.trouble(before.serial, false);
        out["errorCount"] = json!(console.len());
        out["errors"] = json!(console.iter().rev().take(4).collect::<Vec<_>>());
        out["failedCount"] = json!(network.len());
        out["failed"] = json!(network.iter().rev().take(4).collect::<Vec<_>>());
        out["downloads"] = json!(self.downloads.iter().filter(|d| d["n"].as_u64().unwrap_or(0) > before.serial).collect::<Vec<_>>());
        out["opened"] = json!(self.pages().iter().filter(|p| !before.tabs.contains(&p.id)).map(|p| p.tab()).collect::<Vec<_>>());
        out["closed"] = json!(before.tabs.iter().filter(|id| !self.pages().iter().any(|p| p.id == **id)).count());
        let page = self.page()?;
        out["dialog"] = json!(page.dialog);
        if page.crashed {
            out["problem"] = json!("La página se bloqueó y Chromium la cerró.");
        } else if let Some(err) = page.doc.error.as_deref().filter(|_| page.doc.nav != before.nav) {
            out["problem"] = json!(friendly(err));
        } else if let Some(status) = page.doc.status.filter(|s| *s >= 400 && page.doc.nav != before.nav) {
            out["problem"] = json!(format!("El servidor respondió {status} a la página."));
        }
        Ok(())
    }
    fn describe_page(&mut self, out: &mut Value) {
        let known = self.main().and_then(|main| self.evaluate(&main, "view", &json!({})));
        if let Ok(page) = self.page() {
            let pick = |key: &str, other: &str| known.as_ref().ok().and_then(|v| v[key].as_str()).unwrap_or(other).to_owned();
            out["url"] = json!(pick("url", &page.url));
            out["title"] = json!(clip(&pick("title", &page.title), 160));
            out["status"] = page.doc.status.map(Value::from).or(known.ok().map(|v| v["status"].clone())).unwrap_or(Value::Null);
        }
    }
    fn loaded(&mut self, load: &mut Load, elapsed: Duration) -> Result<Option<Value>, String> {
        let downloading = self.downloads.iter().any(|d| d["n"].as_u64().unwrap_or(0) > load.before.serial);
        match self.answer(load.reply) {
            Some(Err(err)) => return Err(err),
            Some(Ok(v)) => {
                if let Some(err) = v["errorText"].as_str().filter(|_| !downloading) {
                    return Err(friendly(err));
                }
                load.accepted = Some(v["loaderId"].is_null());
            }
            None => {}
        }
        let page = self.page()?;
        let doc = &page.doc;
        let quiet = doc.settled.map(|t| t.elapsed()).unwrap_or_default();
        let ready = match load.accepted {
            None => false,
            Some(true) => true,
            Some(false) => !doc.loading && quiet > Duration::from_millis(120) && (page.inflight(0) == 0 || quiet > Duration::from_millis(1800)),
        };
        if self.downloading(&load.before) && elapsed < Duration::from_secs(3).min(load.timeout) {
            return Ok(None);
        }
        if !ready && page.dialog.is_none() && !page.crashed && !downloading && elapsed < load.timeout {
            return Ok(None);
        }
        let state = if load.accepted.is_none() && page.dialog.is_none() && !downloading {
            "waiting"
        } else if doc.loading {
            "loading"
        } else {
            "complete"
        };
        let mut out = json!({"state":state,"ms":elapsed.as_millis() as u64});
        if page.dialog.is_none() && state != "waiting" {
            self.describe_page(&mut out);
        } else {
            out["url"] = json!(page.url);
            out["title"] = json!(page.title);
        }
        let before = load.before.clone();
        self.effects(&before, &mut out)?;
        Ok(Some(out))
    }
    fn settled(&mut self, s: &Settle, elapsed: Duration) -> Result<Option<Value>, String> {
        let Ok(page) = self.page() else {
            // La acción cerró su propia pestaña: se sigue en la anterior.
            let next = self.pages().last().map(|p| p.id.clone()).ok_or("La acción cerró la última página. Abre otra con lab_open.")?;
            self.activate(next)?;
            let mut out = json!({"action":s.action,"target":s.target.as_ref().map(|t| &t.item),"navigated":true});
            self.describe_page(&mut out);
            self.effects(&s.before, &mut out)?;
            return Ok(Some(out));
        };
        let blocked = page.dialog.is_some() || page.crashed;
        let ms = |n: u64| Duration::from_millis(n);
        if !blocked {
            let navigated = page.doc.nav != s.before.nav;
            let fresh = page.doc.settled.map(|t| t.elapsed()).unwrap_or(ms(9999));
            if elapsed < s.least
                || (page.doc.loading && elapsed < ms(10000))
                || (navigated && fresh < ms(150))
                || (page.inflight(s.before.serial) > 0 && elapsed < ms(3000))
                || (self.downloading(&s.before) && elapsed < ms(3000))
            {
                return Ok(None);
            }
            if elapsed < ms(1500) {
                let frames = self.frames().unwrap_or_default();
                for frame in frames.iter().take(6) {
                    let quiet = self.evaluate(frame, "quiet", &json!({})).ok().and_then(|v| v["quiet"].as_f64()).unwrap_or(-1.);
                    if (0. ..100.).contains(&quiet) {
                        return Ok(None);
                    }
                }
            }
        }
        // Una pestaña nueva se cuenta con su título, no a medio cargar.
        if self.arriving(&s.before)? && elapsed < ms(3000) {
            return Ok(None);
        }
        let mut out = s.extra.clone();
        out["action"] = json!(s.action);
        out["target"] = json!(s.target.as_ref().map(|t| &t.item));
        let page = self.page()?;
        let navigated = page.doc.nav != s.before.nav;
        out["pending"] = json!(if navigated { 0 } else { page.inflight(s.before.serial) });
        let mut changed = navigated;
        if !blocked {
            let main = self.main()?;
            for frame in self.frames().unwrap_or_default() {
                let Ok(v) = self.evaluate(&frame, "report", &json!({})) else { continue };
                if v["fresh"] == true {
                    continue;
                }
                for key in ["added", "removed"] {
                    let mut lines = out[key].as_array().cloned().unwrap_or_default();
                    lines.extend(v[key].as_array().into_iter().flatten().cloned());
                    changed |= !lines.is_empty();
                    out[key] = json!(lines);
                }
                for key in ["moreAdded", "moreRemoved", "restyled"] {
                    let n = out[key].as_u64().unwrap_or(0) + v[key].as_u64().unwrap_or(0);
                    changed |= n > 0;
                    out[key] = json!(n);
                }
                if frame.id == main.id {
                    out["scrolled"] = v["scrolled"].clone();
                }
                let own = s.target.as_ref().and_then(|t| t.item["name"].as_str()).unwrap_or("");
                if v["focus"].as_str().is_some_and(|f| own.is_empty() || !f.contains(own)) {
                    out["focus"] = v["focus"].clone();
                }
            }
            changed |= !out["scrolled"].is_null() || !out["focus"].is_null();
            let state = match &s.target {
                Some(t) => self.evaluate(&t.frame, "state", &t.reference()).unwrap_or(json!({"gone":true})),
                None => json!({}),
            };
            if let Some(goal) = s.expect {
                if state["gone"] != true && state["checked"].as_bool() != Some(goal) {
                    return Err(format!("El clic llegó a {}, pero sigue {}.", text::element(&s.target.as_ref().unwrap().item), if goal { "sin marcar" } else { "marcada" }));
                }
            }
            changed |= state["checked"].is_boolean() && matches!(s.action.as_str(), "click" | "check" | "uncheck");
            out["now"] = state;
            self.describe_page(&mut out);
            changed |= out["url"].as_str() != Some(s.before.url.as_str());
        }
        out["navigated"] = json!(navigated || (!blocked && out["url"].as_str() != Some(s.before.url.as_str())));
        self.effects(&s.before, &mut out)?;
        let busy = |k: &str| out[k].as_array().is_some_and(|l| !l.is_empty());
        out["still"] = json!(!changed && !blocked && !out["value"].is_string() && !busy("opened") && !busy("downloads") && out["closed"] == 0 && !busy("errors") && !busy("failed"));
        Ok(Some(out))
    }

    // --- Registros, revisión y capturas -----------------------------------------------

    fn logs(&mut self, a: &Value) -> Result<Value, String> {
        let filter = a["filter"].as_str().unwrap_or("errors");
        if !matches!(filter, "errors" | "console" | "network" | "all") {
            return Err("filter admite errors, console, network o all.".into());
        }
        let limit = a["limit"].as_u64().unwrap_or(20).clamp(1, 100) as usize;
        let part = a["url"].as_str().unwrap_or("");
        let page = self.page()?;
        let nav = page.doc.nav;
        let current = |r: &&Value| a["previous"] == true || r["nav"] == nav;
        let errors = filter == "errors";
        let console: Vec<_> = page
            .console
            .iter()
            .filter(current)
            .filter(|m| !errors || (matches!(m["type"].as_str(), Some("error" | "assert" | "warning")) && m["network"] != true))
            .collect();
        let network: Vec<_> = page
            .network
            .iter()
            .filter(current)
            .filter(|r| !errors || failed(r))
            .filter(|r| part.is_empty() || r["url"].as_str().is_some_and(|u| u.contains(part)))
            .collect();
        let older = if a["previous"] == true { 0 } else { page.console.iter().chain(&page.network).filter(|r| r["nav"] != nav).count() };
        Ok(json!({"showConsole":filter != "network" && part.is_empty(),"showNetwork":filter != "console","onlyFails":errors,
            "what":if errors {"errores ni avisos"} else {"mensajes"},
            "consoleTotal":console.len(),"networkTotal":network.len(),"requests":page.doc.requests,"older":older,
            "console":console.iter().rev().take(limit).collect::<Vec<_>>(),"network":network.iter().rev().take(limit).collect::<Vec<_>>(),
            "downloads":self.downloads.iter().rev().take(5).collect::<Vec<_>>()}))
    }
    fn audit(&mut self, a: &Value) -> Result<Value, String> {
        let old = self.device.clone();
        let arg = json!({"touch":old.mobile});
        let mut out = json!({});
        for (i, frame) in self.frames()?.iter().enumerate() {
            let v = match self.evaluate(frame, "audit", &arg) {
                Ok(v) => v,
                Err(err) if i == 0 => return Err(err),
                Err(_) => continue,
            };
            self.adopt(&v, frame);
            if i == 0 {
                out = v;
                continue;
            }
            if v["skip"] == true {
                continue;
            }
            // Lo que se sale dentro de un marco es cosa del marco. El resto se suma.
            for key in ["contrast", "fields", "buttons", "images", "broken", "small"] {
                for count in ["total", "measured", "unmeasured"] {
                    if let Some(n) = v[key][count].as_u64() {
                        out[key][count] = json!(out[key][count].as_u64().unwrap_or(0) + n);
                    }
                }
                let mut items = out[key]["items"].as_array().cloned().unwrap_or_default();
                items.extend(v[key]["items"].as_array().into_iter().flatten().cloned());
                items.truncate(10);
                out[key]["items"] = json!(items);
            }
        }
        if a["mobile"] == true && old.width > 480 {
            self.emulate(Device { width: 390, height: 844, mobile: true, ..old.clone() })?;
            std::thread::sleep(Duration::from_millis(350));
            let main = self.main()?;
            let phone = self.evaluate(&main, "audit", &json!({"touch":true}));
            self.emulate(old.clone())?;
            let phone = phone?;
            self.adopt(&phone, &main);
            out["mobile"] = phone["overflow"].clone();
            out["small"] = phone["small"].clone();
        }
        out["phone"] = json!(old.width <= 480);
        out["device"] = json!(self.device.describe());
        self.describe_page(&mut out);
        Ok(out)
    }
    fn adopt(&mut self, v: &Value, frame: &Frame) {
        for key in ["overflow", "contrast", "fields", "buttons", "images", "broken", "small"] {
            for item in v[key]["items"].as_array().into_iter().flatten() {
                self.keep(&item["ref"], frame);
            }
        }
    }
    /// Captura de la vista, de la página completa o de un elemento.
    pub fn picture(&mut self, a: &Value) -> Result<(String, String), String> {
        if let Some(d) = &self.page()?.dialog {
            return Err(text::dialog(d));
        }
        if is_target(a) {
            let found = self.resolve(a, false)?;
            let r = self.evaluate(&found.frame, "rect", &found.reference())?;
            let get = |key: &str| r[key].as_f64().unwrap_or_default();
            let (x, y, scale) = self.place(&found.frame, get("x"), get("y"))?;
            let (w, h) = (get("width").min(4000.), get("height").min(3000.));
            let data = self.shot(Shot::Area(x / scale, y / scale, w, h))?;
            return Ok((data, format!("{} · {w:.0} × {h:.0}", text::element(&found.item))));
        }
        if a["fullPage"] == true {
            return Ok((self.shot(Shot::Full)?, "Página completa".into()));
        }
        Ok((self.shot(Shot::View)?, format!("{} × {}", self.device.width, self.device.height)))
    }
}
pub fn failed(r: &Value) -> bool {
    !r["error"].is_null() || r["status"].as_u64().is_some_and(|s| s >= 400) && !favicon(r["url"].as_str().unwrap_or(""))
}
/// Chromium pide este icono por su cuenta. Que falte no es un fallo de la página.
pub fn favicon(url: &str) -> bool {
    url.splitn(4, '/').nth(3) == Some("favicon.ico")
}

impl Device {
    pub fn describe(&self) -> String {
        let mut text = format!("{} × {}", self.width, self.height);
        for (on, label) in [(self.mobile, " · táctil"), (self.dark, " · tema oscuro"), (self.calm, " · menos movimiento")] {
            if on {
                text += label;
            }
        }
        text
    }
    fn change(&self, a: &Value) -> Result<Self, String> {
        let mut d = self.clone();
        let preset = match (a["preset"].as_str(), a["mobile"].as_bool()) {
            (Some(name), _) => Some(name),
            // «mobile» con medidas propias solo decide si es táctil.
            (None, Some(m)) if a["width"].is_null() => Some(if m { "mobile" } else { "desktop" }),
            _ => None,
        };
        if let Some(name) = preset {
            (d.width, d.height, d.mobile) = match name {
                "mobile" => (390, 844, true),
                "tablet" => (820, 1180, true),
                "desktop" => (1280, 800, false),
                "wide" => (1920, 1080, false),
                _ => return Err("preset admite mobile, tablet, desktop o wide.".into()),
            };
        }
        for (key, side, max) in [("width", &mut d.width, 2560), ("height", &mut d.height, 2000)] {
            if !a[key].is_null() {
                *side = a[key].as_u64().filter(|n| (240..=max).contains(n)).ok_or(format!("{key} va de 240 a {max}."))? as u32;
            }
        }
        if let (false, Some(mobile)) = (a["width"].is_null(), a["mobile"].as_bool()) {
            d.mobile = mobile;
        }
        d.dark = a["dark"].as_bool().unwrap_or(d.dark);
        d.calm = a["reducedMotion"].as_bool().unwrap_or(d.calm);
        if ["preset", "mobile", "width", "height", "dark", "reducedMotion"].iter().all(|k| a[*k].is_null()) {
            return Err("Indica preset, width y height, dark o reducedMotion.".into());
        }
        Ok(d)
    }
}

#[derive(Debug, PartialEq)]
pub struct Key {
    pub key: String,
    pub code: String,
    pub number: u32,
    pub modifiers: u32,
    pub text: String,
}
/// «Enter», «Control+Shift+K», «F2», «a»… Las mismas teclas que admite la extensión.
pub fn parse_key(raw: &str) -> Option<Key> {
    if raw.chars().count() > 40 || raw.is_empty() {
        return None;
    }
    let mut parts: Vec<&str> = if raw.chars().count() == 1 { vec![raw] } else { raw.split('+').map(str::trim).collect() };
    let name = parts.pop().filter(|n| !n.is_empty())?;
    let mut modifiers = 0;
    for part in parts {
        modifiers |= match part.to_ascii_lowercase().as_str() {
            "alt" | "option" => 1,
            "ctrl" | "control" => 2,
            "meta" | "cmd" | "command" => 4,
            "mod" | "controlormeta" => if cfg!(target_os = "macos") { 4 } else { 2 },
            "shift" => 8,
            _ => return None,
        };
    }
    let named = match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => ("Enter", "Enter", 13, "\r"),
        "tab" => ("Tab", "Tab", 9, ""),
        "escape" | "esc" => ("Escape", "Escape", 27, ""),
        "backspace" => ("Backspace", "Backspace", 8, ""),
        "delete" => ("Delete", "Delete", 46, ""),
        "space" | " " => (" ", "Space", 32, " "),
        "arrowup" => ("ArrowUp", "ArrowUp", 38, ""),
        "arrowdown" => ("ArrowDown", "ArrowDown", 40, ""),
        "arrowleft" => ("ArrowLeft", "ArrowLeft", 37, ""),
        "arrowright" => ("ArrowRight", "ArrowRight", 39, ""),
        "pageup" => ("PageUp", "PageUp", 33, ""),
        "pagedown" => ("PageDown", "PageDown", 34, ""),
        "home" => ("Home", "Home", 36, ""),
        "end" => ("End", "End", 35, ""),
        _ => ("", "", 0, ""),
    };
    if named.2 > 0 {
        return Some(Key { key: named.0.into(), code: named.1.into(), number: named.2, modifiers,
            // Con Ctrl, Alt o Meta la tecla es un atajo: no escribe nada.
            text: if modifiers & 7 != 0 { String::new() } else { named.3.into() } });
    }
    if let Some(n) = name.strip_prefix(['f', 'F']).and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=12).contains(n)) {
        return Some(Key { key: format!("F{n}"), code: format!("F{n}"), number: 111 + n, modifiers, text: String::new() });
    }
    let mut chars = name.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    let upper = c.to_ascii_uppercase();
    let typed = if modifiers & 8 != 0 { upper } else { c };
    let (code, number) = if c.is_ascii_alphabetic() { (format!("Key{upper}"), upper as u32) }
        else if c.is_ascii_digit() { (format!("Digit{c}"), c as u32) } else { (String::new(), 0) };
    Some(Key { key: typed.to_string(), code, number, modifiers, text: if modifiers & 7 != 0 { String::new() } else { typed.to_string() } })
}
