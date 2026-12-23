use super::*;
#[test]
fn only_http_without_credentials() {
    for raw in [
        "file:///C:/temp",
        "chrome://version",
        "data:text/html,test",
        "http://a:b@localhost",
        "javascript:1",
        "http://",
    ] {
        assert!(ops::url(raw).is_err(), "{raw}");
    }
    assert_eq!(
        ops::url("http://localhost:5173").unwrap(),
        "http://localhost:5173/"
    );
}
#[test]
fn closing_and_bad_requests_do_not_allocate_chromium() {
    let labs = Labs::default();
    assert!(labs
        .run("chat", "open", json!({"url":"file:///test"}), false, || {
            true
        })
        .is_err());
    assert!(labs
        .run(
            "chat",
            "open",
            json!({"url":"http://localhost/"}),
            false,
            || false
        )
        .is_err());
    assert_eq!(
        labs.run("chat", "frame", json!({}), true, || true).unwrap()["running"],
        false
    );
    assert!(labs.0.lock().unwrap().is_empty());
    assert_eq!(tools().len(), 12);
    assert!(!read_only("lab_act"));
    assert!(read_only("lab_read"));
}

#[test]
#[ignore = "requiere Chrome/Chromium instalado"]
fn chromium_real() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag = alive.clone();
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        while flag.load(std::sync::atomic::Ordering::Relaxed) {
            let Ok((mut s, _)) = listener.accept() else {
                std::thread::sleep(Duration::from_millis(8));
                continue;
            };
            std::thread::spawn(move || {
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0; 8192];
                if let Ok(n) = s.read(&mut buf) {
                    let body = r#"<!doctype html><meta name="viewport" content="width=device-width"><title>Prueba</title>
                    <input id="nombre"><button id="ok" onclick="document.cookie='qa=yes';document.querySelector('output').textContent = document.querySelector('input').value">Aceptar</button>
                    <output></output><script>console.warn('prueba local');document.querySelector('output').textContent=document.cookie||'limpio'</script>"#;
                    if n > 0 {
                        let _=write!(s,"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body);
                    }
                }
            });
        }
    });
    let labs = Labs::default();
    let run = |key: &str, op: &str, args: Value| {
        labs.run(key, op, args, false, || true)
            .unwrap_or_else(|err| panic!("{op} {err}"))
    };
    let panel = |op: &str, args: Value| labs.run("a", op, args, true, || true).unwrap();
    let home = json!({"url":format!("http://{address}/?private=1")});
    run("a", "open", home.clone());
    run(
        "a",
        "check",
        json!({"selector":"output","contains":"limpio"}),
    );
    assert_eq!(
        run("a", "read", json!({}))["items"][0]["selector"],
        "#nombre"
    );
    run(
        "a",
        "act",
        json!({"action":"fill","selector":"#nombre","text":"Trex"}),
    );
    run("a", "act", json!({"action":"click","selector":"#ok"}));
    run("a", "check", json!({"contains":"Trex"}));
    assert!(labs
        .run(
            "a",
            "check",
            json!({"contains":"no existe","timeoutMs":0}),
            false,
            || true
        )
        .is_err());
    let frame = panel("frame", json!({}));
    assert_eq!(
        frame["steps"].as_array().unwrap().last().unwrap()["ok"],
        false
    );
    assert!(frame["image"].as_str().unwrap().starts_with("/9j"));
    assert!(frame["console"].to_string().contains("prueba local"));
    assert!(!frame["network"].to_string().contains("private=1"));
    assert!(!frame["network"].as_array().unwrap().is_empty());
    // La página queda quieta. El puente puede omitir una imagen repetida incluso con el panel abierto.
    let mut still = frame;
    for _ in 0..5 {
        still = panel("frame", json!({"stamp":still["stamp"]}));
        if still["unchanged"] == true {
            break;
        }
    }
    assert_eq!(still, json!({"unchanged":true}));
    run("a", "device", json!({"mobile":true}));
    let png = run("a", "screenshot", json!({}));
    assert!(png["image"]["data"].as_str().unwrap().starts_with("iVBOR"));
    assert_eq!(
        panel("saved", json!({"id":panel("frame",json!({}))["shots"][0]})),
        png["image"]["data"]
    );
    panel("manual", json!({"value":true}));
    assert!(labs
        .run(
            "a",
            "act",
            json!({"action":"reload","manualInput":true,"target":"otra"}),
            true,
            || true
        )
        .is_err());
    assert!(labs
        .run("a", "act", json!({"action":"reload"}), false, || true)
        .is_err());
    assert!(panel("inspect", json!({"x":12,"y":12}))["selector"].is_string());
    panel("manual", json!({"value":false}));
    let full = run("a", "screenshot", json!({"fullPage": true}));
    assert!(full["image"]["data"].as_str().unwrap().starts_with("iVBOR"));
    assert_eq!(
        panel("frame", json!({}))["shots"].as_array().unwrap().len(),
        2
    );
    run("a", "open", json!({"url":home["url"],"newTab":true}));
    run("a", "check", json!({"contains":"qa=yes"}));
    assert_eq!(
        run("a", "tabs", json!({}))["tabs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    run("b", "open", home);
    run(
        "b",
        "check",
        json!({"selector":"output","contains":"limpio"}),
    );
    run("a", "close", json!({}));
    labs.0.lock().unwrap()["b"].lock().unwrap().used =
        Instant::now() - IDLE - Duration::from_secs(1);
    labs.reap();
    assert!(labs.0.lock().unwrap().is_empty());
    alive.store(false, std::sync::atomic::Ordering::Relaxed);
    server.join().unwrap();
}
