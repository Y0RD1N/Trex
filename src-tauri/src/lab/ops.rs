//! Acciones limitadas. Nunca acepta comandos CDP ni programas JavaScript del modelo.
use super::*;
use cdp::Browser;

pub fn url(raw: &str) -> Result<String, String> {
    let u =
        reqwest::Url::parse(raw).map_err(|_| "Indica una URL completa con http:// o https://.")?;
    if raw.len() > 4096
        || !matches!(u.scheme(), "https" | "http")
        || !u.has_host()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err(
            "Solo se admiten páginas HTTP y HTTPS sin credenciales en la dirección.".into(),
        );
    }
    Ok(u.to_string())
}

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 16384)
        .ok_or_else(|| format!("Falta {key} o es demasiado largo."))
}

impl Browser {
    fn evaluate(&mut self, kind: &str, a: &Value) -> Result<Value, String> {
        let frame = self.call("Page.getFrameTree", json!({}))?;
        let ctx = self.call(
            "Page.createIsolatedWorld",
            json!({"frameId":frame["frameTree"]["frame"]["id"],"worldName":"trex-lab"}),
        )?;
        let expr = format!("({})({},{})", include_str!("page.js"), json!(kind), a);
        let v=self.call("Runtime.evaluate",json!({"contextId":ctx["executionContextId"],"expression":expr,"returnByValue":true,"timeout":2000}))?;
        if !v["exceptionDetails"].is_null() {
            return Err(
                "No se pudo leer la página. Comprueba el selector y si sigue navegando.".into(),
            );
        }
        let result = &v["result"]["value"];
        if let Some(err) = result["error"].as_str() {
            return Err(clip(err, 180));
        }
        if result.is_null() {
            return Err("No se obtuvo un resultado de la página.".into());
        }
        Ok(result.clone())
    }
    fn pointer(&mut self, action: &str, a: &Value) -> Result<Value, String> {
        let pos = if a["selector"].is_string() {
            self.evaluate("locate", a)?
        } else {
            a.clone()
        };
        let (w, h) = self.dimensions();
        let x = pos["x"]
            .as_f64()
            .filter(|n| (0.0..w as f64).contains(n))
            .ok_or("Coordenada x fuera de la página.")?;
        let y = pos["y"]
            .as_f64()
            .filter(|n| (0.0..h as f64).contains(n))
            .ok_or("Coordenada y fuera de la página.")?;
        self.cursor = Some((x, y));
        self.call(
            "Input.dispatchMouseEvent",
            json!({"type":"mouseMoved","x":x,"y":y}),
        )?;
        if action == "scroll" {
            let dy = a["dy"].as_f64().unwrap_or(480.).clamp(-5000., 5000.);
            let dx = a["dx"].as_f64().unwrap_or(0.).clamp(-5000., 5000.);
            self.call(
                "Input.dispatchMouseEvent",
                json!({"type":"mouseWheel","x":x,"y":y,"deltaX":dx,"deltaY":dy}),
            )?;
        } else if action != "hover" {
            let count = if action == "double_click" { 2 } else { 1 };
            for i in 1..=count {
                for (kind, buttons) in [("mousePressed", 1), ("mouseReleased", 0)] {
                    self.call("Input.dispatchMouseEvent",json!({"type":kind,"x":x,"y":y,"button":"left","buttons":buttons,"clickCount":i}))?;
                }
            }
        }
        Ok(json!({"x":x,"y":y}))
    }
    fn key(&mut self, key: &str) -> Result<(), String> {
        let code = match key {
            "Backspace" => 8,
            "Tab" | "Shift+Tab" => 9,
            "Enter" => 13,
            "Escape" => 27,
            " " => 32,
            "PageUp" => 33,
            "PageDown" => 34,
            "End" => 35,
            "Home" => 36,
            "ArrowLeft" => 37,
            "ArrowUp" => 38,
            "ArrowRight" => 39,
            "ArrowDown" => 40,
            "Delete" => 46,
            _ => return Err("Tecla no admitida. Usa type para escribir.".into()),
        };
        let name = if key == "Shift+Tab" { "Tab" } else { key };
        for t in ["keyDown", "keyUp"] {
            let data = if t == "keyDown" {
                match key {
                    "Enter" => "\r",
                    " " => " ",
                    _ => "",
                }
            } else {
                ""
            };
            self.call("Input.dispatchKeyEvent",json!({"type":t,"key":name,"code":if key==" "{"Space"}else{name},"windowsVirtualKeyCode":code,"modifiers":if key=="Shift+Tab"{8}else{0},"text":data}))?;
        }
        Ok(())
    }
    pub fn run(&mut self, op: &str, a: &Value) -> Result<Value, String> {
        match op {
            "open" => {
                let target = url(text(a, "url")?)?;
                if a["newTab"] == true {
                    self.new_tab()?;
                }
                let v = self.call("Page.navigate", json!({"url":target}))?;
                if let Some(e) = v["errorText"].as_str() {
                    return Err(format!("No se pudo abrir la página. {e}"));
                }
                Ok(json!({"navigation":"started","next":"lab_check or lab_read"}))
            }
            "tabs" => Ok(
                json!({"tabs":self.tabs,"active":self.target,"mobile":self.mobile,"dialog":self.dialog}),
            ),
            "switch" | "close_tab" => {
                let id = text(a, "id")?.to_string();
                if !self.tabs.iter().any(|t| t["id"] == id) {
                    return Err("Pestaña desconocida.".into());
                }
                if op == "switch" {
                    self.attach(id)?;
                } else {
                    if self.tabs.len() == 1 {
                        return Err("Usa Cerrar sesión para finalizar la última pestaña.".into());
                    }
                    self.root("Target.closeTarget", json!({"targetId":id}))?;
                    if self.target == id {
                        let next = self
                            .tabs
                            .iter()
                            .find(|t| t["id"] != id)
                            .and_then(|t| t["id"].as_str())
                            .ok_or("Falta la otra pestaña.")?
                            .to_owned();
                        self.attach(next)?;
                    }
                }
                Ok(json!({"active":self.target}))
            }
            "device" => {
                self.device(a["mobile"].as_bool().ok_or("Indica mobile.")?)?;
                Ok(json!({"viewport":self.dimensions()}))
            }
            "read" | "inspect" => self.evaluate(op, a),
            "check" => {
                let start = Instant::now();
                let timeout =
                    Duration::from_millis(a["timeoutMs"].as_u64().unwrap_or(3000).min(10000));
                if !["selector", "contains", "urlContains"]
                    .iter()
                    .any(|k| a[*k].as_str().is_some_and(|s| !s.trim().is_empty()))
                {
                    return Err("Indica selector, contains o urlContains.".into());
                }
                loop {
                    let value = self.evaluate("check", a);
                    if value.as_ref().is_ok_and(|v| v["pass"] == true) {
                        return value;
                    }
                    if start.elapsed() >= timeout {
                        return match value {
                            Ok(v) => Err(format!(
                                "No se cumplió la condición. {}",
                                v["actual"].as_str().unwrap_or("")
                            )),
                            Err(err) => Err(err),
                        };
                    }
                    std::thread::sleep(Duration::from_millis(125));
                }
            }
            "act" => {
                let action = text(a, "action")?;
                match action {
                    "click" | "double_click" | "hover" | "scroll" => {
                        return self.pointer(action, a)
                    }
                    "fill" | "type" => {
                        let value = a["text"]
                            .as_str()
                            .filter(|s| s.len() <= 16384)
                            .ok_or("Indica text (máximo 16 KiB).")?;
                        if action == "fill" || a["selector"].is_string() {
                            self.evaluate(action, a)?;
                        }
                        if value.is_empty() {
                            self.key("Backspace")?;
                        } else {
                            self.call("Input.insertText", json!({"text":value}))?;
                        }
                    }
                    "select" => return self.evaluate("select", a),
                    "key" => self.key(text(a, "key")?)?,
                    "accept" | "dismiss" => {
                        self.call("Page.handleJavaScriptDialog",json!({"accept":action=="accept","promptText":a["text"].as_str().unwrap_or("")}))?;
                    }
                    "reload" => {
                        self.call("Page.reload", json!({}))?;
                    }
                    "back" | "forward" => {
                        let history = self.call("Page.getNavigationHistory", json!({}))?;
                        let i = history["currentIndex"].as_i64().unwrap_or(-1)
                            + if action == "back" { -1 } else { 1 };
                        let id = history["entries"][i as usize]["id"]
                            .as_i64()
                            .ok_or("No hay otra página en esa dirección.")?;
                        self.call("Page.navigateToHistoryEntry", json!({"entryId":id}))?;
                    }
                    _ => return Err("Acción no admitida.".into()),
                };
                Ok(json!({"action":action,"dispatched":true}))
            }
            "logs" => Ok(
                json!({"console":self.console.iter().rev().take(15).collect::<Vec<_>>(),"network":self.network.iter().rev().take(25).collect::<Vec<_>>()}),
            ),
            "upload" => {
                let doc = self.call("DOM.getDocument", json!({"depth":0}))?;
                let node = self.call(
                    "DOM.querySelector",
                    json!({"nodeId":doc["root"]["nodeId"],"selector":text(a,"selector")?}),
                )?;
                if node["nodeId"] == 0 {
                    return Err("No se encontró el selector.".into());
                }
                self.call(
                    "DOM.setFileInputFiles",
                    json!({"nodeId":node["nodeId"],"files":a["paths"]}),
                )?;
                Ok(json!({"dispatched":true}))
            }
            _ => Err("Operación no admitida.".into()),
        }
    }
}
