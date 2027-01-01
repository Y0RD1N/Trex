//! Las pruebas `chromium_*` usan un navegador real y se piden con `--include-ignored`.
//! Cada una reproduce fallos que un agente encontraba al probar una página normal.
use super::*;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};

const FIXTURE: &str = include_str!("fixture.html");
/// Con fallos de calidad conocidos.
const POOR: &str = r#"<!doctype html><meta name="viewport" content="width=device-width"><title>Pobre</title><body style="background:#fff;margin:0"><p style="color:#bbb">Texto pálido</p><p style="color:#222">Texto normal</p>
<input placeholder="Correo"><button><svg width="20" height="20"></svg></button><img src="/no.png" width="20" height="20"><div id="ancha" style="width:900px;height:20px;background:#eee">Fila ancha</div><b id="x"></b><i id="x"></i>"#;

struct Server {
    port: u16,
    alive: Arc<AtomicBool>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}
fn answer(path: &str) -> (u16, &'static str, String) {
    let html = "text/html; charset=utf-8";
    match path {
        "/" => (200, html, FIXTURE.into()),
        "/pobre" => (200, html, POOR.into()),
        "/marco" => (200, html, "<button onclick=\"this.textContent='marco ok'\">Dentro del marco</button><input aria-label='Campo interior'>".into()),
        "/otra" => (200, html, "<title>Otra</title><h1>Otra página</h1><script>console.error('fallo de otra')</script>".into()),
        "/galleta" => (200, html, "<title>G</title><output></output><button onclick=\"document.cookie='qa=yes'\">Poner</button><script>document.querySelector('output').textContent=document.cookie||'limpio'</script>".into()),
        "/api/x" => (500, "application/json", r#"{"error":"columna precio no existe"}"#.into()),
        "/roto" => (500, html, "<h1>Error interno</h1>".into()),
        "/archivo.csv" => (200, "text/csv", "a,b\n1,2".into()),
        "/lento" => {
            std::thread::sleep(Duration::from_millis(2500));
            (200, html, "<title>Lento</title><h1>Lento listo</h1>".into())
        }
        "/pesada" => (200, html, "<title>Pesada</title><img src=/tarda>".into()),
        "/tarda" => {
            std::thread::sleep(Duration::from_millis(900));
            (404, "text/plain", "no".into())
        }
        p if p.starts_with("/mod/") => (200, "text/javascript", "//".into()),
        _ => (404, "text/plain", "no".into()),
    }
}
impl Server {
    fn start() -> Self {
        let first = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = first.local_addr().unwrap().port();
        let alive = Arc::new(AtomicBool::new(true));
        // Otra dirección de loopback es otro sitio: su marco vive en un proceso aparte.
        let other = std::net::TcpListener::bind(("127.0.0.2", port)).ok();
        for listener in [Some(first), other].into_iter().flatten() {
            listener.set_nonblocking(true).unwrap();
            let flag = alive.clone();
            std::thread::spawn(move || {
                while flag.load(Ordering::Relaxed) {
                    let Ok((mut s, _)) = listener.accept() else {
                        std::thread::sleep(Duration::from_millis(4));
                        continue;
                    };
                    std::thread::spawn(move || {
                        let _ = s.set_nonblocking(false);
                        let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0; 8192];
                        let Ok(n) = s.read(&mut buf) else { return };
                        let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                        let path = head.split_whitespace().nth(1).unwrap_or("/");
                        let (status, kind, body) = answer(path.split('?').next().unwrap());
                        let _ = write!(s, "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                    });
                }
            });
        }
        Self { port, alive }
    }
    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }
}
struct Lab {
    labs: Labs,
    server: Server,
}
impl Lab {
    fn open(path: &str) -> Self {
        let lab = Self { labs: Labs::default(), server: Server::start() };
        lab.go(path);
        lab
    }
    fn go(&self, path: &str) -> String {
        self.say("open", json!({"url":self.server.url(path)}))
    }
    fn raw(&self, op: &str, a: Value) -> Result<Value, String> {
        let (start, shown) = (Instant::now(), clip(&a.to_string(), 90));
        let result = self.labs.run("a", op, a, false, || true);
        if start.elapsed() > Duration::from_millis(1100) {
            eprintln!("lento {:?} {op} {shown}", start.elapsed());
        }
        result
    }
    /// Lo que lee el agente.
    fn say(&self, op: &str, a: Value) -> String {
        let shown = a.to_string();
        let v = self.raw(op, a).unwrap_or_else(|e| panic!("{op} {shown}\n{e}"));
        present(op, &v)["text"].as_str().unwrap().to_owned()
    }
    fn no(&self, op: &str, a: Value) -> String {
        let shown = a.to_string();
        match self.raw(op, a) {
            Err(e) => e,
            Ok(v) => panic!("{op} {shown} debía fallar y devolvió\n{v}"),
        }
    }
    fn act(&self, action: &str, a: Value) -> String {
        let mut a = a;
        a["action"] = json!(action);
        self.say("act", a)
    }
    fn panel(&self, op: &str, a: Value) -> Result<Value, String> {
        self.labs.run("a", op, a, true, || true)
    }
}
#[track_caller]
fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "falta «{part}» en\n{text}");
    }
}

#[test]
fn only_http_without_credentials() {
    for raw in ["file:///C:/temp", "chrome://version", "data:text/html,test", "http://a:b@localhost", "javascript:1", "http://"] {
        assert!(ops::url(raw).is_err(), "{raw}");
    }
    assert_eq!(ops::url("http://localhost:5173").unwrap(), "http://localhost:5173/");
}
#[test]
fn closing_and_bad_requests_do_not_allocate_chromium() {
    let labs = Labs::default();
    assert!(labs.run("chat", "open", json!({"url":"file:///test"}), false, || true).is_err());
    assert!(labs.run("chat", "open", json!({"url":"http://localhost/"}), false, || false).is_err());
    assert!(labs.run("chat", "run", json!({"steps":[{"do":"check","contains":"x"}]}), false, || true).is_err());
    assert_eq!(labs.run("chat", "frame", json!({}), true, || true).unwrap()["running"], false);
    assert!(labs.0.lock().unwrap().is_empty());
    assert_eq!(tools().len(), 15);
    for (name, read) in [("lab_act", false), ("lab_run", false), ("lab_upload", false), ("lab_read", true), ("lab_audit", true), ("lab_compare", true)] {
        assert_eq!(read_only(name), read, "{name}");
    }
    // Los esquemas viajan en cada conversación: que no crezcan sin querer.
    let size = json!(tools()).to_string().len();
    assert!(size < 14_000, "{size}");
}
#[test]
fn addresses_keep_parameters_and_hide_credentials() {
    for (raw, shown) in [
        ("http://localhost:3000/a?id=7&token=abc&api-key=k&author=ana#/ruta", "http://localhost:3000/a?id=7&token=***&api-key=***&author=ana#/ruta"),
        ("https://u:p@x.test/cb#access_token=abc&state=1", "https://x.test/cb#***"),
        ("data:text/html,hola", "data:…"),
    ] {
        assert_eq!(text::safe_url(raw), shown);
    }
}
#[test]
fn keys_accept_combinations() {
    let key = |raw: &str| ops::parse_key(raw).map(|k| (k.key, k.code, k.number, k.modifiers, k.text));
    let is = |k: &str, c: &str, n, m, t: &str| Some((k.to_owned(), c.to_owned(), n, m, t.to_owned()));
    assert_eq!(key("Enter"), is("Enter", "Enter", 13, 0, "\r"));
    assert_eq!(key("Control+k"), is("k", "KeyK", 75, 2, ""));
    assert_eq!(key("ctrl+Shift+P"), is("P", "KeyP", 80, 10, ""));
    assert_eq!(key("Shift+Tab"), is("Tab", "Tab", 9, 8, ""));
    assert_eq!(key("F5"), is("F5", "F5", 116, 0, ""));
    assert_eq!(key("ñ"), is("ñ", "", 0, 0, "ñ"));
    assert_eq!(key("+"), is("+", "", 0, 0, "+"));
    for bad in ["", "Hiper+K", "F13", "Enterr", "Control+"] {
        assert!(key(bad).is_none(), "{bad}");
    }
}

// --- Bloque 1 · No engañar al agente ----------------------------------------------------

#[test]
#[ignore = "requiere Chrome/Chromium instalado"]
fn chromium_reports_what_really_happened() {
    let lab = Lab::open("/");
    // Fechas y deslizadores: antes decía «hecho» sin cambiar nada.
    has(&lab.act("fill", json!({"name":"Fecha","text":"2026-12-24"})), &["valor «2026-12-24»"]);
    has(&lab.act("fill", json!({"selector":"#rango","text":"80"})), &["valor «80»"]);
    lab.say("check", json!({"selector":"#rango","value":"80"}));
    has(&lab.no("act", json!({"action":"fill","name":"Fecha","text":"24/12/2026"})), &["no aceptó", "AAAA-MM-DD"]);
    has(&lab.act("fill", json!({"name":"Código","text":"abcdef"})), &["valor «abc»", "no es el que escribiste"]);
    has(&lab.no("act", json!({"action":"fill","name":"Terco","text":"hola"})), &["no aceptó el texto"]);
    // El valor de un campo se puede comprobar, y una contraseña no se repite.
    lab.act("fill", json!({"name":"Nombre","text":"Carla"}));
    lab.say("check", json!({"name":"Nombre","value":"Carla"}));
    assert!(!lab.act("fill", json!({"name":"Clave","text":"secreta1"})).contains("secreta1"));
    has(&lab.no("check", json!({"name":"Nombre","value":"Ana","timeoutMs":0})), &["valor «Carla»"]);
    // Texto con saltos de línea o en mayúsculas por CSS.
    lab.say("check", json!({"contains":"Primera línea Segunda línea"}));
    lab.say("check", json!({"contains":"Guardar cambios"}));
    lab.say("check", json!({"contains":"GUARDAR CAMBIOS"}));
    assert!(lab.no("check", json!({"contains":"Contenido del detalle","timeoutMs":0})).starts_with('✗'));
    // Cada acción cuenta su efecto.
    has(&lab.act("click", json!({"name":"Guardar cambios"})), &["+ guardado", "− listo"]);
    has(&lab.act("click", json!({"name":"Ver detalles"})), &["+ Contenido del detalle", "desplegado: sí"]);
    has(&lab.act("click", json!({"name":"Tapado"})), &["Sin cambios visibles"]);
    has(&lab.act("click", json!({"name":"Lanzar error"})), &["Errores de consola", "valor"]);
    has(&lab.act("click", json!({"name":"Llamar API"})), &["+ api 500", "500 POST", "columna precio no existe", "id=7", "token=***"]);
    has(&lab.act("click", json!({"name":"Abrir otra"})), &["Se abrió otra pestaña", "«Otra»", "lab_switch"]);
    has(&lab.act("click", json!({"name":"Exportar CSV"})), &["archivo.csv", "descargado", "a,b"]);
    // Un diálogo se anuncia al momento y se responde.
    let start = Instant::now();
    has(&lab.act("click", json!({"name":"Confirmar"})), &["Diálogo confirm", "¿Borrar?", "accept"]);
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
    has(&lab.no("read", json!({})), &["¿Borrar?"]);
    has(&lab.say("tabs", json!({})), &["¿Borrar?"]);
    has(&lab.act("accept", json!({})), &["+ confirma true"]);
    lab.act("click", json!({"name":"Preguntar"}));
    has(&lab.act("accept", json!({"text":"Eva"})), &["+ escribe Eva"]);
    // Estado HTTP, servidor apagado y servidor lento.
    has(&lab.act("click", json!({"name":"Ir a roto"})), &["HTTP 500", "respondió 500"]);
    has(&lab.go("/roto"), &["HTTP 500", "⚠"]);
    has(&lab.no("open", json!({"url":"http://127.0.0.1:9/"})), &["No se pudo abrir"]);
    has(&lab.say("open", json!({"url":lab.server.url("/lento"),"timeoutMs":600})), &["todavía no ha respondido", "sigue abierta"]);
    lab.say("check", json!({"contains":"Lento listo","timeoutMs":8000}));
    has(&lab.go("/"), &["«Banco de pruebas»", "HTTP 200"]);
}

// --- Bloque 2 · Ver y manejar todo ------------------------------------------------------

#[test]
#[ignore = "requiere Chrome/Chromium instalado"]
fn chromium_sees_and_drives_every_control() {
    let server = Server::start();
    let port = server.port;
    let lab = Lab { labs: Labs::default(), server };
    lab.go(&format!("/?ajeno=http://127.0.0.2:{port}/marco"));
    let page = lab.say("read", json!({}));
    has(&page, &["«Nombre» = Ana", "«Botón profundo»", "«Modo oscuro» = sin marcar", "button «Plan anual»", "Sigue con offset 80", "Primera línea"]);
    assert!(page.len() < 7000, "{}", page.len());
    let rest = lab.say("read", json!({"offset":80,"limit":100}));
    has(&rest, &["«Botón final»", "«Botón en sombra»", "[marco ", "«Dentro del marco»", "«Campo interior»"]);
    has(&lab.say("read", json!({"query":"botón final"})), &["«Botón final»"]);
    // El ancla de la página cambia de sitio, pero la referencia sigue señalando el mismo botón.
    let found = lab.raw("read", json!({"query":"Botón profundo"})).unwrap();
    let reference = found["items"][0]["ref"].clone();
    has(&lab.act("click", json!({"ref":reference})), &["+ profundo ok"]);
    has(&lab.act("click", json!({"name":"Botón final"})), &["+ final ok"]);
    has(&lab.act("click", json!({"name":"Botón en sombra"})), &["+ sombra ok"]);
    has(&lab.act("click", json!({"name":"Plan anual"})), &["+ tarjeta ok"]);
    has(&lab.act("check", json!({"name":"Modo oscuro"})), &["marcado", "+ modo true"]);
    has(&lab.act("check", json!({"name":"Modo oscuro"})), &["Ya estaba así"]);
    has(&lab.act("uncheck", json!({"name":"Modo oscuro"})), &["sin marcar"]);
    has(&lab.act("select", json!({"name":"País","text":"México"})), &["México"]);
    lab.say("check", json!({"name":"País","value":"México"}));
    has(&lab.no("act", json!({"action":"select","name":"País","text":"Perú"})), &["«España», «México»"]);
    has(&lab.act("key", json!({"key":"Control+k"})), &["+ paleta"]);
    has(&lab.act("type", json!({"name":"Buscar","text":"pan"})), &["+ busca pan"]);
    has(&lab.no("act", json!({"action":"key","key":"Control+V"})), &["portapapeles"]);
    has(&lab.act("drag", json!({"selector":"#caja","toSelector":"#zona"})), &["+ soltado x"]);
    has(&lab.act("drag", json!({"selector":"#ficha","toSelector":"#pista"})), &["+ ficha ok"]);
    // Un nombre exacto basta aunque otros lo contengan. Si hay varios, se listan para elegir. Lo que no existe se dice.
    lab.act("click", json!({"name":"Elemento 1"}));
    has(&lab.no("act", json!({"action":"click","name":"Elemento"})), &["Hay 120 elementos", "ref_"]);
    has(&lab.no("act", json!({"action":"click","name":"No existe"})), &["No se encontró"]);
    has(&lab.no("act", json!({"action":"click","ref":"ref_99999"})), &["Vuelve a leer"]);
    // Los dos marcos tienen el mismo botón, uno en otro proceso.
    let twins = lab.no("act", json!({"action":"click","name":"Dentro del marco"}));
    has(&twins, &["Hay 2 elementos"]);
    let inside = lab.raw("read", json!({"query":"Dentro del marco"})).unwrap();
    assert_eq!(inside["items"].as_array().unwrap().len(), 2);
    for item in inside["items"].as_array().unwrap() {
        has(&lab.act("click", json!({"ref":item["ref"]})), &["+ marco ok"]);
    }
    // Con el dedo, los controles reciben eventos táctiles y también el clic.
    lab.say("device", json!({"preset":"mobile"}));
    has(&lab.act("click", json!({"name":"Toque"})), &["+ dedo ok"]);
    has(&lab.act("click", json!({"name":"Guardar cambios"})), &["+ guardado"]);
}

// --- Bloque 3 · Probar más rápido -------------------------------------------------------

#[test]
#[ignore = "requiere Chrome/Chromium instalado"]
fn chromium_runs_sequences_and_project_pages() {
    let lab = Lab { labs: Labs::default(), server: Server::start() };
    let url = lab.server.url("/");
    let done = lab.raw("run", json!({"steps":[
        {"do":"open","url":url},
        {"do":"act","action":"fill","name":"Nombre","text":"Eva"},
        {"do":"check","name":"Nombre","value":"Eva"},
        {"do":"act","action":"click","name":"Guardar cambios"},
        {"do":"check","contains":"guardado","noErrors":false},
        {"do":"screenshot"}]})).unwrap();
    has(done["text"].as_str().unwrap(), &["1. ", "Los 6 pasos terminaron"]);
    assert!(done["image"]["data"].is_string() && done["partial"] == false);
    let stopped = lab.raw("run", json!({"steps":[{"do":"check","contains":"nunca","timeoutMs":0},{"do":"act","action":"click","name":"Guardar cambios"}]})).unwrap();
    has(stopped["text"].as_str().unwrap(), &["1. ✗", "Los pasos 2 a 2 no se ejecutaron"]);
    assert_eq!(present("lab_run", &stopped)["partial"], true);
    // Un fallo no se pierde entre cientos de módulos, y los registros son de esta página.
    lab.act("click", json!({"name":"Llamar API"}));
    lab.go("/?mods=1");
    let clean = lab.say("logs", json!({}));
    has(&clean, &["prueba local", "Red: sin fallos. 30", "páginas anteriores"]);
    has(&lab.say("logs", json!({"previous":true})), &["500 POST", "columna precio"]);
    has(&lab.say("logs", json!({"filter":"network","url":"/mod/299.js"})), &["(1 de 1)", "200 GET"]);
    lab.say("check", json!({"noErrors":true}));
    lab.act("click", json!({"name":"Lanzar error"}));
    has(&lab.no("check", json!({"noErrors":true,"timeoutMs":0})), &["1 errores de consola", "valor"]);
    // Tamaños y tema.
    has(&lab.say("device", json!({"width":1024,"height":700,"dark":true})), &["1024 × 700", "tema oscuro"]);
    let shot = lab.raw("screenshot", json!({})).unwrap();
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, shot["image"]["data"].as_str().unwrap()).unwrap();
    let picture = image::load_from_memory(&bytes).unwrap().to_rgb8();
    assert_eq!((picture.dimensions(), picture.get_pixel(2, 2).0), ((1024, 700), [17, 17, 17]));
    let part = lab.raw("screenshot", json!({"name":"Botón final"})).unwrap();
    has(part["text"].as_str().unwrap(), &["«Botón final»"]);
    assert!(lab.raw("device", json!({"width":10})).is_err());
    // Una maqueta del proyecto, con archivos vecinos y sin salir de su carpeta.
    let root = std::env::temp_dir().join(format!("trex-lab-site-{}", lab.server.port));
    std::fs::create_dir_all(root.join("dist/assets")).unwrap();
    let root = root.canonicalize().unwrap();
    std::fs::write(root.join("dist/ma queta.html"), "<title>Maqueta</title><h1>…</h1><script type=module src=/assets/a.js></script>").unwrap();
    std::fs::write(root.join("dist/assets/a.js"), "document.querySelector('h1').textContent='módulo listo'").unwrap();
    let start = Instant::now();
    has(&lab.say("open", json!({"path":"dist/ma queta.html","root":root,"file":root.join("dist/ma queta.html")})), &["«Maqueta»", "HTTP 200"]);
    assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    lab.say("check", json!({"contains":"módulo listo"}));
    std::fs::remove_dir_all(root).unwrap();
}

// --- Bloque 4 · El panel ----------------------------------------------------------------

#[test]
fn a_missing_automatic_icon_is_not_a_failure() {
    let row = |url: &str| ops::failed(&json!({"url":url,"status":404}));
    assert!(!row("http://localhost:5173/favicon.ico"));
    assert!(row("http://localhost:5173/img/favicon.ico") && row("http://localhost:5173/logo.png"));
}

#[test]
#[ignore = "requiere Chrome/Chromium instalado"]
fn chromium_panel_stays_alive_and_hands_over() {
    let lab = Lab::open("/?ruta=1#seccion");
    let frame = lab.panel("frame", json!({})).unwrap();
    assert!(frame["image"].as_str().unwrap().starts_with("/9j"));
    assert!(frame["tabs"][0]["url"].as_str().unwrap().ends_with("/?ruta=1#seccion"));
    assert_eq!((frame["width"].as_u64(), frame["steps"][0]["ok"].as_bool()), (Some(1280), Some(true)));
    assert_eq!(frame["tabs"][0]["title"], "Banco de pruebas");
    lab.act("click", json!({"name":"Guardar cambios"}));
    let frame = lab.panel("frame", json!({})).unwrap();
    assert_eq!(frame["steps"][1]["label"], "Clic · «GUARDAR CAMBIOS»");
    let mut still = frame;
    for _ in 0..8 {
        still = lab.panel("frame", json!({"stamp":still["stamp"]})).unwrap();
        if still["unchanged"] == true {
            break;
        }
    }
    assert_eq!(still, json!({"unchanged":true}));
    // Mientras el agente espera, el panel se pinta y la persona puede tomar el control.
    std::thread::scope(|scope| {
        let agent = scope.spawn(|| lab.raw("check", json!({"contains":"no llega","timeoutMs":9000})));
        std::thread::sleep(Duration::from_millis(400));
        let start = Instant::now();
        lab.panel("frame", json!({})).unwrap();
        lab.panel("manual", json!({"value":true})).unwrap();
        assert!(start.elapsed() < Duration::from_millis(1500), "{:?}", start.elapsed());
        has(&agent.join().unwrap().unwrap_err(), &["tomó el control"]);
    });
    has(&lab.no("act", json!({"action":"reload"})), &["La persona tiene el control"]);
    let target = lab.panel("frame", json!({})).unwrap()["target"].clone();
    let hand = |action: &str, extra: Value| {
        let mut a = extra;
        a["action"] = json!(action);
        a["manualInput"] = json!(true);
        a["target"] = target.clone();
        lab.panel("act", a).unwrap()
    };
    assert!(lab.panel("act", json!({"action":"key","key":"Tab","manualInput":true,"target":"otra"})).is_err());
    // El centro de un elemento, como lo vería la persona.
    let center = |css: &str, scroll: bool| {
        let slot = lab.labs.0.lock().unwrap()["a"].clone();
        let mut session = slot.live.lock().unwrap();
        session.browser.as_mut().unwrap().center(css, scroll)
    };
    let press = |css: &str, count: u64| {
        let (x, y) = center(css, true);
        for i in 1..=count {
            hand("down", json!({"x":x,"y":y,"count":i}));
            hand("up", json!({"x":x,"y":y,"count":i}));
        }
    };
    let see = |a: Value| lab.panel("check", a).unwrap_or_else(|e| panic!("{e}"));
    // Doble clic selecciona la palabra, pegar la sustituye y Ctrl+A la elige entera.
    press("#nombre", 2);
    hand("paste", json!({"text":"Texto pegado"}));
    see(json!({"selector":"#nombre","value":"Texto pegado"}));
    hand("key", json!({"key":"Control+a"}));
    hand("type", json!({"text":"Nuevo"}));
    see(json!({"selector":"#nombre","value":"Nuevo"}));
    let drag = |from: &str, to: &str| {
        let (b, a) = (center(to, true), center(from, false));
        hand("down", json!({"x":a.0,"y":a.1}));
        for i in 1..=6 {
            let t = f64::from(i) / 6.;
            hand("move", json!({"x":a.0 + (b.0 - a.0) * t,"y":a.1 + (b.1 - a.1) * t}));
            std::thread::sleep(Duration::from_millis(20));
        }
        hand("up", json!({"x":b.0,"y":b.1}));
    };
    drag("#caja", "#zona");
    see(json!({"contains":"soltado x"}));
    drag("#ficha", "#pista");
    see(json!({"contains":"ficha ok"}));
    press("#tarjeta", 1);
    see(json!({"contains":"tarjeta ok"}));
    // Un prompt se responde con texto y mientras tanto el panel no se queda colgado.
    lab.panel("manual", json!({"value":false})).unwrap();
    lab.act("click", json!({"name":"Preguntar"}));
    let asked = lab.panel("frame", json!({})).unwrap();
    assert_eq!((asked["dialog"]["type"].as_str(), asked["dialog"]["default"].as_str()), (Some("prompt"), Some("nadie")));
    lab.panel("act", json!({"action":"accept","text":"Luz"})).unwrap();
    see(json!({"contains":"escribe Luz"}));
    let inspected = lab.panel("inspect", json!({"x":60,"y":40})).unwrap();
    assert!(inspected["selector"].is_string());
}

// --- Bloque 5 · Calidad -----------------------------------------------------------------

#[test]
#[ignore = "requiere Chrome/Chromium instalado"]
fn chromium_audits_and_compares() {
    let lab = Lab::open("/pobre");
    let review = lab.say("audit", json!({"mobile":true}));
    has(&review, &["en móvil (390 px)", "#ancha", "Texto pálido", "necesita 4.5:1", "«Correo»", "Botones o enlaces sin nombre (1)", "Imágenes sin alt (1)", "Imágenes que no cargan (1)", "<html lang>", "«x» se repite 2"]);
    assert!(!review.contains("Texto normal"), "{review}");
    has(&lab.say("tabs", json!({})), &["1280 × 800"]);
    lab.go("/");
    let fine = lab.say("audit", json!({}));
    assert!(!fine.contains("contraste ("), "{fine}");
    has(&lab.no("compare", json!({})), &["dos capturas"]);
    lab.say("screenshot", json!({}));
    let id = lab.panel("frame", json!({})).unwrap()["shots"][0].clone();
    has(&lab.say("compare", json!({"before":id})), &["0,00 %", "iguales"]);
    lab.act("click", json!({"name":"Guardar cambios"}));
    let diff = lab.raw("compare", json!({"before":id})).unwrap();
    assert!(diff["percent"].as_f64().unwrap() > 0. && diff["percent"].as_f64().unwrap() < 5., "{}", diff["percent"]);
    has(present("lab_compare", &diff)["text"].as_str().unwrap(), &["Zonas"]);
    has(&lab.no("compare", json!({"before":9999})), &["cinco últimas"]);
    assert!(lab.raw("screenshot", json!({"fullPage":true})).unwrap()["image"]["data"].as_str().unwrap().starts_with("iVBOR"));
}

#[test]
#[ignore = "requiere Chrome/Chromium instalado"]
fn chromium_survives_a_crash_and_an_interrupted_load() {
    let lab = Lab::open("/otra");
    // La primera termina de cargar cuando ya se pidió la segunda.
    has(&lab.say("open", json!({"url":lab.server.url("/pesada"),"timeoutMs":500})), &["«Pesada»"]);
    has(&lab.go("/lento"), &["«Lento»", "HTTP 200"]);
    let slot = lab.labs.0.lock().unwrap()["a"].clone();
    slot.live.lock().unwrap().browser.as_mut().unwrap().begin("Page.crash", json!({})).unwrap();
    has(&lab.no("read", json!({})), &["se bloqueó", "lab_open"]);
    assert_eq!(lab.panel("frame", json!({})).unwrap()["stalled"], true);
    has(&lab.act("reload", json!({})), &["HTTP 200"]);
    has(&lab.go("/otra"), &["«Otra»", "HTTP 200"]);
}

// --- Aislamiento y limpieza -------------------------------------------------------------

#[test]
#[ignore = "requiere Chrome/Chromium instalado"]
fn chromium_real() {
    let lab = Lab::open("/galleta");
    let run = |key: &str, op: &str, args: Value| {
        lab.labs.run(key, op, args, false, || true).unwrap_or_else(|err| panic!("{op} {err}"))
    };
    let home = json!({"url":lab.server.url("/galleta"),"newTab":true});
    lab.say("check", json!({"selector":"output","contains":"limpio"}));
    lab.act("click", json!({"name":"Poner"}));
    lab.say("open", home.clone());
    lab.say("check", json!({"contains":"qa=yes"}));
    let tabs = lab.raw("tabs", json!({})).unwrap();
    assert_eq!(tabs["tabs"].as_array().unwrap().len(), 2);
    let first = tabs["tabs"][0]["id"].clone();
    lab.say("close_tab", json!({"id":tabs["active"]}));
    assert_eq!(lab.raw("tabs", json!({})).unwrap()["active"], first);
    // Atrás y adelante, con la página guardada en memoria.
    lab.go("/otra");
    has(&lab.act("back", json!({})), &["/galleta"]);
    has(&lab.act("forward", json!({})), &["«Otra»"]);
    run("b", "open", home);
    run("b", "check", json!({"selector":"output","contains":"limpio"}));
    lab.say("close", json!({}));
    lab.labs.0.lock().unwrap()["b"].live.lock().unwrap().used = Instant::now() - IDLE - Duration::from_secs(1);
    lab.labs.reap();
    assert!(lab.labs.0.lock().unwrap().is_empty());
}
