//! Lo que lee el agente. Texto breve en lugar de JSON: cuesta menos y dice qué hacer después.
use super::*;

const SECRET: [&str; 12] = [
    "token", "secret", "password", "passwd", "pwd", "apikey", "api_key", "key", "auth", "code",
    "session", "signature",
];
fn secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace('-', "_");
    SECRET
        .iter()
        .any(|s| name == *s || name.ends_with(&format!("_{s}")) || (s.len() > 4 && name.contains(s)))
}
/// Dirección para registros y agentes. Conserva los parámetros, que hacen falta para depurar,
/// y tapa los que por su nombre llevan credenciales.
pub fn safe_url(raw: &str) -> String {
    let Ok(mut u) = reqwest::Url::parse(raw) else {
        return clip(raw, 200);
    };
    if !matches!(u.scheme(), "https" | "http") {
        return format!("{}:…", u.scheme());
    }
    let _ = u.set_username("");
    let _ = u.set_password(None);
    if u.query().is_some() {
        let query = u
            .query()
            .unwrap_or("")
            .split('&')
            .map(|pair| match pair.split_once('=') {
                Some((name, _)) if secret(name) => format!("{name}=***"),
                _ => pair.to_owned(),
            })
            .collect::<Vec<_>>()
            .join("&");
        u.set_query(Some(&query));
    }
    // Las rutas de una SPA van tras «#». Los tokens de un inicio de sesión, también.
    if u.fragment()
        .is_some_and(|f| f.split('&').any(|p| p.split_once('=').is_some_and(|(n, _)| secret(n))))
    {
        u.set_fragment(Some("***"));
    }
    clip(u.as_str(), 400)
}
fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}
fn list<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v[key].as_array().into_iter().flatten()
}
fn count(n: &Value, one: &str, many: &str) -> String {
    match n.as_u64().unwrap_or(0) {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}
pub fn element(v: &Value) -> String {
    let name = s(v, "name");
    let name = if name.is_empty() {
        String::new()
    } else {
        format!(" «{name}»")
    };
    format!("{} {}{name}", s(v, "ref"), s(v, "role")).trim().to_owned()
}
pub fn request(r: &Value) -> String {
    let result = r["error"]
        .as_str()
        .map(str::to_owned)
        .or(r["status"].as_u64().map(|s| s.to_string()))
        .or(r["canceled"].as_str().map(|_| "cancelada".into()))
        .unwrap_or_else(|| "en curso".into());
    let mut line = format!("{result} {} {}", s(r, "method"), s(r, "url"));
    if let Some(ms) = r["ms"].as_u64() {
        line += &format!(" · {ms} ms");
    }
    if let Some(body) = r["body"].as_str() {
        line += &format!("\n    respuesta: {}", body.trim());
    }
    line
}
pub fn message(m: &Value) -> String {
    let at = m["at"].as_str().map(|a| format!(" ({a})")).unwrap_or_default();
    // Una excepción ya trae su pila, con la línea.
    let text = s(m, "text");
    let at = if text.contains("\n    at ") { "" } else { &at };
    format!("{}: {text}{at}", s(m, "type"))
}
pub fn dialog(d: &Value) -> String {
    let answer = if d["type"] == "prompt" {
        " Con accept, text es la respuesta."
    } else {
        ""
    };
    format!(
        "Diálogo {} abierto: «{}». La página está parada hasta que uses lab_act con accept o dismiss.{answer}",
        s(d, "type"),
        s(d, "message")
    )
}
/// Consecuencias de abrir o actuar, comunes a las dos.
fn effects(v: &Value, out: &mut Vec<String>) {
    if !v["dialog"].is_null() {
        out.push(dialog(&v["dialog"]));
    }
    for tab in list(v, "opened") {
        out.push(format!(
            "Se abrió otra pestaña: {} «{}». Sigues en la anterior. Cambia con lab_switch id {}.",
            safe_url(s(tab, "url")),
            s(tab, "title"),
            s(tab, "id")
        ));
    }
    if v["closed"].as_u64().unwrap_or(0) > 0 {
        out.push("Se cerró una pestaña.".into());
    }
    for d in list(v, "downloads") {
        let state = match s(d, "state") {
            "completed" => format!("descargado, {} bytes", d["bytes"]),
            "canceled" => "cancelado".into(),
            _ => format!("descargando, {} bytes", d["bytes"]),
        };
        out.push(format!("Archivo «{}» {state}. {}", s(d, "name"), s(d, "note")).trim().into());
        if let Some(text) = d["text"].as_str() {
            out.push(format!("  empieza por: {}", text.trim()));
        }
    }
    let errors: Vec<_> = list(v, "errors").collect();
    if !errors.is_empty() {
        out.push(format!("⚠ Errores de consola ({}):", v["errorCount"]));
        out.extend(errors.iter().map(|m| format!("  {}", message(m))));
    }
    let failed: Vec<_> = list(v, "failed").collect();
    if !failed.is_empty() {
        out.push(format!("⚠ Peticiones fallidas ({}):", v["failedCount"]));
        out.extend(failed.iter().map(|r| format!("  {}", request(r))));
    }
    if v["pending"].as_u64().unwrap_or(0) > 0 {
        out.push(format!("Sin terminar: {}.", count(&v["pending"], "petición", "peticiones")));
    }
}
fn seconds(v: &Value) -> String {
    format!("{:.1} s", v["ms"].as_f64().unwrap_or_default() / 1000.).replace('.', ",")
}
fn open(v: &Value) -> String {
    let status = v["status"]
        .as_u64()
        .map(|s| format!(" · HTTP {s}"))
        .unwrap_or_default();
    let mut out = vec![match s(v, "state") {
        "waiting" => format!("El servidor todavía no ha respondido tras {}. La sesión sigue abierta y la carga continúa. Espera con lab_check (timeoutMs hasta 30000).", seconds(v)),
        state => format!("{} · «{}»{status} · {}", safe_url(s(v, "url")), s(v, "title"),
            if state == "loading" { format!("sigue cargando tras {}", seconds(v)) } else { format!("cargada en {}", seconds(v)) }),
    }];
    if let Some(problem) = v["problem"].as_str() {
        out.push(format!("⚠ {problem}"));
    }
    effects(v, &mut out);
    out.join("\n")
}
fn act(v: &Value) -> String {
    let mut out = vec![];
    let target = element(&v["target"]);
    let mut head = s(v, "action").to_owned();
    if !target.is_empty() {
        head += &format!(" · {target}");
    }
    if let Some(value) = v["value"].as_str() {
        head += &format!(" · valor «{}»", clip(value, 200));
    }
    out.push(head);
    if let Some(note) = v["note"].as_str() {
        out.push(format!("⚠ {note}"));
    }
    let state = &v["now"];
    let mut now = vec![];
    match state["checked"].as_bool() {
        Some(true) => now.push("marcado".to_owned()),
        Some(false) => now.push("sin marcar".into()),
        None => {}
    }
    for (key, label) in [("expanded", "desplegado"), ("selected", "seleccionado"), ("pressed", "pulsado")] {
        if let Some(value) = state[key].as_str() {
            now.push(format!("{label}: {}", if value == "true" { "sí" } else { "no" }));
        }
    }
    if let Some(problem) = state["problem"].as_str() {
        now.push(format!("no válido: {problem}"));
    }
    if !now.is_empty() {
        out.push(format!("Ahora: {}", now.join(" · ")));
    }
    if v["navigated"] == true {
        let status = v["status"]
            .as_u64()
            .map(|s| format!(" · HTTP {s}"))
            .unwrap_or_default();
        out.push(format!("Página: {} · «{}»{status}", safe_url(s(v, "url")), s(v, "title")));
    }
    if let Some(problem) = v["problem"].as_str() {
        out.push(format!("⚠ {problem}"));
    }
    out.extend(list(v, "added").filter_map(Value::as_str).map(|l| format!("+ {l}")));
    if v["moreAdded"].as_u64().unwrap_or(0) > 0 {
        out.push(format!("+ … y {} más", count(&v["moreAdded"], "línea", "líneas")));
    }
    out.extend(list(v, "removed").filter_map(Value::as_str).map(|l| format!("− {l}")));
    if v["moreRemoved"].as_u64().unwrap_or(0) > 0 {
        out.push(format!("− … y {} más", count(&v["moreRemoved"], "línea", "líneas")));
    }
    if let Some(focus) = v["focus"].as_str() {
        out.push(format!("Foco: {focus}"));
    }
    if let Some(y) = v["scrolled"].as_i64() {
        out.push(format!("Desplazada a {y} px"));
    }
    effects(v, &mut out);
    if v["still"] == true {
        out.push("Sin cambios visibles en la página.".into());
    } else if v["restyled"].as_u64().unwrap_or(0) > 0 && list(v, "added").next().is_none() && list(v, "removed").next().is_none() && v["navigated"] != true {
        out.push(format!("Cambió el aspecto de {}, sin texto nuevo.", count(&v["restyled"], "elemento", "elementos")));
    }
    out.join("\n")
}
fn read(v: &Value) -> String {
    let status = v["status"].as_u64().map(|s| format!(" · HTTP {s}")).unwrap_or_default();
    let ready = if v["ready"] == "complete" { "" } else { " · sigue cargando" };
    let mut out = vec![format!("«{}» · {}{status}{ready} · {} × {}", s(v, "title"), safe_url(s(v, "url")), v["width"], v["height"])];
    let items: Vec<_> = list(v, "items").collect();
    if !items.is_empty() {
        out.push("\nControles (usa la referencia o el nombre en lab_act):".into());
        let (mut group, mut frame) = ("", "");
        for item in &items {
            if s(item, "frame") != frame {
                frame = s(item, "frame");
                out.push(format!("[marco {}]", safe_url(frame)));
            }
            if s(item, "group") != group && !s(item, "group").is_empty() {
                out.push(format!("[{}]", s(item, "group")));
            }
            group = s(item, "group");
            let mut line = element(item);
            if !s(item, "value").is_empty() {
                line += &format!(" = {}", s(item, "value"));
            }
            if !s(item, "state").is_empty() {
                line += &format!(" ({})", s(item, "state"));
            }
            out.push(line);
        }
        if let Some(next) = v["next"].as_u64() {
            out.push(format!("… hay {} en total. Sigue con offset {next}, o filtra con query o role.", v["total"]));
        }
    } else if v["filtered"] == true {
        out.push("Ningún control coincide.".into());
    }
    for part in list(v, "texts") {
        let from = s(part, "frame");
        out.push(if from.is_empty() { "\nTexto visible:".into() } else { format!("\nTexto del marco {}:", safe_url(from)) });
        out.push(s(part, "text").to_owned());
    }
    if let Some(next) = v["nextText"].as_u64() {
        out.push(format!("… el texto sigue. Continúa con textOffset {next}."));
    }
    if !v["dialog"].is_null() {
        out.push(dialog(&v["dialog"]));
    }
    out.join("\n")
}
fn logs(v: &Value) -> String {
    let mut out = vec![];
    let console: Vec<_> = list(v, "console").collect();
    let network: Vec<_> = list(v, "network").collect();
    if v["showConsole"] == true {
        out.push(if console.is_empty() { format!("Consola: sin {}.", s(v, "what")) } else { format!("Consola, lo último primero ({} de {}):", console.len(), v["consoleTotal"]) });
        out.extend(console.iter().map(|m| message(m)));
    }
    if v["showNetwork"] == true {
        out.push(if network.is_empty() { format!("Red: sin {}. {} en total.", if v["onlyFails"] == true { "fallos" } else { "peticiones" }, count(&v["requests"], "petición", "peticiones")) } else { format!("Red, lo último primero ({} de {}):", network.len(), v["networkTotal"]) });
        out.extend(network.iter().map(|r| request(r)));
    }
    if v["older"].as_u64().unwrap_or(0) > 0 {
        out.push(format!("Hay {} de páginas anteriores. Usa previous para verlo todo.", count(&v["older"], "registro", "registros")));
    }
    let mut more = vec![];
    effects(&json!({"downloads":v["downloads"]}), &mut more);
    out.extend(more);
    out.join("\n")
}
fn tabs(v: &Value) -> String {
    let mut out: Vec<_> = list(v, "tabs")
        .map(|t| format!("{}{} «{}» {}{}", if t["id"] == v["active"] { "→ " } else { "  " }, s(t, "id"), s(t, "title"), safe_url(s(t, "url")),
            if t["dialog"].is_null() { "" } else { " · tiene un diálogo abierto" }))
        .collect();
    if out.is_empty() {
        return "No hay páginas abiertas. Usa lab_open.".into();
    }
    if let Some(d) = v["device"].as_str() {
        out.push(format!("Pantalla: {d}"));
    }
    if !v["dialog"].is_null() {
        out.push(dialog(&v["dialog"]));
    }
    out.join("\n")
}
fn audit(v: &Value) -> String {
    let mut out = vec![format!("Revisión de {} · {}", safe_url(s(v, "url")), s(v, "device"))];
    let mut issues = 0;
    for (key, label) in [("overflow", ""), ("mobile", " en móvil (390 px)")] {
        let o = &v[key];
        if let Some(by) = o["by"].as_u64().filter(|n| *n > 0) {
            issues += 1;
            out.push(format!("✗ La página se sale {by} px a lo ancho{label}. Lo provoca:"));
            out.extend(list(o, "items").map(|i| format!("  {} · llega a {} px de {} · {}", element(i), i["right"], o["width"], s(i, "selector"))));
        }
    }
    let c = &v["contrast"];
    if c["total"].as_u64().unwrap_or(0) > 0 {
        issues += 1;
        out.push(format!("✗ Texto con poco contraste ({}):", c["total"]));
        out.extend(list(c, "items").map(|i| format!("  {} «{}» · {}:1 y necesita {}:1 · {} sobre {}{}", s(i, "ref"), s(i, "text"), i["ratio"], i["need"], s(i, "front"), s(i, "back"),
            if i["count"].as_u64().unwrap_or(1) > 1 { format!(" · {} textos iguales", i["count"]) } else { String::new() })));
    }
    for (key, label) in [("fields", "Campos sin etiqueta (el placeholder no cuenta)"), ("buttons", "Botones o enlaces sin nombre"), ("images", "Imágenes sin alt"), ("broken", "Imágenes que no cargan"), ("small", "Controles de menos de 24 px para el dedo")] {
        let group = &v[key];
        if group["total"].as_u64().unwrap_or(0) > 0 {
            issues += 1;
            out.push(format!("✗ {label} ({}):", group["total"]));
            out.extend(list(group, "items").map(|i| format!("  {} · {}", element(i), s(i, "selector"))));
        }
    }
    for note in list(v, "page").filter_map(Value::as_str) {
        issues += 1;
        out.push(format!("✗ {note}"));
    }
    if issues == 0 {
        out.push("✓ Sin fallos en lo que se puede medir.".into());
    }
    out.push(format!("Contraste medido en {}.{}", count(&c["measured"], "texto", "textos"), match c["unmeasured"].as_u64().unwrap_or(0) {
        0 => String::new(),
        n => format!(" Sin medir: {n} sobre imagen, degradado o transparencia. Compruébalo con una captura."),
    }));
    if v["mobile"].is_null() && v["phone"] != true {
        out.push("Para revisar desbordes en móvil, repite con mobile true.".into());
    }
    out.join("\n")
}
fn compare(v: &Value) -> String {
    let mut out = vec![format!("Captura {} frente a {} · cambió el {} % de la imagen", v["before"], v["after"], v["percent"].as_f64().map(|p| format!("{p:.2}").replace('.', ",")).unwrap_or_default())];
    if let Some(note) = v["note"].as_str() {
        out.push(format!("⚠ {note}"));
    }
    if v["percent"] == 0.0 {
        out.push("Las dos imágenes son iguales.".into());
    } else {
        out.push("Zonas (x, y, ancho × alto):".into());
        out.extend(list(v, "boxes").map(|b| format!("  {}, {} · {} × {}", b[0], b[1], b[2], b[3])));
    }
    out.join("\n")
}
/// Una operación terminada, en texto. Con imagen si la hay.
pub fn present(name: &str, v: &Value) -> Value {
    let text = match name.trim_start_matches("lab_") {
        "open" => open(v),
        "act" | "upload" => act(v),
        "read" => read(v),
        "logs" => logs(v),
        "tabs" => tabs(v),
        "switch" | "close_tab" => format!("Pestaña activa: {} «{}»{}", safe_url(s(v, "url")), s(v, "title"), if v["dialog"].is_null() { String::new() } else { format!("\n{}", dialog(&v["dialog"])) }),
        "check" => format!("✓ Se cumple · {}", s(v, "actual")),
        "device" => format!("Pantalla: {}. Si tu web elige el diseño en el servidor, recarga.", s(v, "device")),
        "audit" => audit(v),
        "compare" => compare(v),
        "close" => "Sesión cerrada. Su perfil temporal se borró.".into(),
        _ => s(v, "text").to_owned(),
    };
    json!({"text":text,"image":v["image"],"partial":v["partial"]})
}
