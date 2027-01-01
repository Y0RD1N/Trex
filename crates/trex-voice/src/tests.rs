//! La voz entera con un equipo de sonido de mentira y un Gemini de mentira en este mismo equipo.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

use crate::bench::{pretend, Bench};
use crate::{lock, Host, Sound, Voice, VoiceSettings};

const WAIT: Duration = Duration::from_secs(12);

/// Una app de mentira, con su carpeta. Se borra al terminar.
struct Stage { folder: PathBuf, bench: Bench, endpoint: String, events: Mutex<Vec<(String, Value)>> }

impl Host for Stage {
    fn data_dir(&self) -> Result<PathBuf, String> { Ok(self.folder.clone()) }
    fn emit(&self, event: &str, payload: Value) { lock(&self.events).push((event.into(), payload)); }
    fn runtime(&self) -> tokio::runtime::Handle { RUNTIME.handle().clone() }
    fn sound(&self) -> Arc<dyn Sound> { Arc::new(self.bench.clone()) }
    fn endpoint(&self) -> String { self.endpoint.clone() }
}

impl Drop for Stage { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.folder); } }

static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> = std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().unwrap());

fn stage(endpoint: &str) -> (Arc<Stage>, Voice) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!("trex-voz-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
    pretend(&folder, false).unwrap();
    let stage = Arc::new(Stage { folder, bench: Bench::default(), endpoint: endpoint.into(), events: Mutex::default() });
    (stage.clone(), Voice::new(stage))
}

impl Stage {
    /// Espera a una novedad que cumpla `fits` y la devuelve.
    fn wait(&self, event: &str, fits: impl Fn(&Value) -> bool) -> Value {
        let started = Instant::now();
        loop {
            if let Some((_, payload)) = lock(&self.events).iter().find(|(name, payload)| name == event && fits(payload)) { return payload.clone(); }
            assert!(started.elapsed() < WAIT, "no llegó {event}: {:?}", lock(&self.events));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn phase(&self, phase: &str) { self.wait("voice://status", |status| status["phase"] == phase); }
    fn all(&self, event: &str) -> Vec<Value> { lock(&self.events).iter().filter(|(name, _)| name == event).map(|(_, payload)| payload.clone()).collect() }
}

fn settings(voice: &Voice) -> VoiceSettings { VoiceSettings { enabled: true, ..VoiceSettings::from(&voice.status()) } }

#[test]
fn dictation_is_written_as_it_is_said_and_the_microphone_closes_with_it() {
    let (stage, voice) = stage("");
    assert!(voice.status().models_installed && voice.status().phase == "off");
    voice.start_dictation("chat-1".into(), "d-1".into()).unwrap();
    assert_eq!(voice.start_dictation("chat-2".into(), "d-2".into()).unwrap_err(), "Espera a que termine el dictado anterior.");
    stage.wait("voice://dictation", |event| event["kind"] == "started");
    stage.bench.hear("arregla el botón de guardar y prueba que funcione");
    let partial = stage.wait("voice://dictation", |event| event["kind"] == "partial");
    assert!("arregla el botón de guardar y prueba que funcione".starts_with(partial["text"].as_str().unwrap()) && partial["segment"] == 0);
    stage.wait("voice://dictation", |event| event["kind"] == "final" && event["text"] == "arregla el botón de guardar y prueba que funcione");
    // Se para a mitad de otra frase: lo que ya se oyó también se escribe.
    stage.bench.hear("y avísame cuando acabe");
    stage.wait("voice://dictation", |event| event["kind"] == "partial" && event["segment"] == 1);
    assert!(voice.stop_dictation("d-1", true) && !voice.stop_dictation("otro", true));
    let ended = stage.wait("voice://dictation", |event| event["kind"] == "ended");
    assert!(ended.get("error").is_none() && ended["target"] == "chat-1");
    assert!(stage.all("voice://dictation").iter().any(|event| event["kind"] == "final" && event["segment"] == 1 && event["text"].as_str().unwrap().starts_with("y avís")));
    stage.phase("off");
    assert_eq!(voice.status().dictating, None);
}

#[test]
fn only_what_is_said_to_trex_leaves_the_engine_and_then_it_answers() {
    let (stage, voice) = stage("");
    voice.configure(settings(&voice)).unwrap();
    stage.phase("idle");
    stage.bench.hear("pásame la sal");
    stage.phase("transcribing");
    stage.bench.hear("oye trex qué hizo claude anoche");
    let utterance = stage.wait("voice://utterance", |_| true);
    assert_eq!((utterance["command"].as_str(), utterance["wake"].as_bool()), (Some("qué hizo claude anoche"), Some(true)));
    // Dentro de la conversación ya no hace falta llamarle.
    stage.bench.hear("y los tests");
    assert_eq!(stage.wait("voice://utterance", |said| said["wake"] == false)["command"], "y los tests");
    assert_eq!(stage.all("voice://utterance").len(), 2, "lo que no iba con trex no sale");
    // Mientras habla no se oye a sí mismo.
    let speaking = std::thread::spawn({ let voice = voice.clone(); move || voice.speak("Anoche terminó el lector.") });
    stage.phase("speaking");
    speaking.join().unwrap().unwrap();
    assert_eq!(stage.bench.log(), ["dice: Anoche terminó el lector."]);
    voice.end_conversation();
    let off = voice.configure(VoiceSettings { enabled: false, ..settings(&voice) }).unwrap();
    assert!(!off.enabled && off.phase == "off");
    assert!(!Voice::new(stage.clone()).status().enabled, "lo elegido se guarda");
}

// --- Gemini de mentira -----------------------------------------------------------------------------

type Socket = WebSocketStream<TcpStream>;

async fn next(socket: &mut Socket) -> Value {
    loop {
        match tokio::time::timeout(WAIT, socket.next()).await.expect("la app no dijo nada").expect("la app colgó").unwrap() {
            Message::Text(text) => return serde_json::from_str(&text).unwrap(),
            Message::Close(_) => panic!("la app colgó"),
            _ => {}
        }
    }
}

/// El siguiente mensaje que no es el micrófono.
async fn important(socket: &mut Socket) -> Value { loop { let message = next(socket).await; if message["realtimeInput"]["audio"].is_null() { return message; } } }

async fn send(socket: &mut Socket, message: Value) { socket.send(Message::text(message.to_string())).await.unwrap(); }

/// Escucha en este equipo y atiende cada conexión con `serve`, que recibe cuál es y a qué dirección se llamó.
fn gemini<F: std::future::Future<Output = ()> + Send + 'static>(serve: impl Fn(u32, String, Socket) -> F + Send + 'static) -> String {
    let listener = RUNTIME.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
    let address = format!("ws://{}/live", listener.local_addr().unwrap());
    RUNTIME.spawn(async move {
        for count in 1..=u32::MAX {
            let (stream, _) = listener.accept().await.unwrap();
            let mut asked = String::new();
            #[allow(clippy::result_large_err)]
            let socket = tokio_tungstenite::accept_hdr_async(stream, |request: &tokio_tungstenite::tungstenite::handshake::server::Request, response| { asked = request.uri().to_string(); Ok(response) }).await.unwrap();
            serve(count, asked, socket).await;
        }
    });
    address
}

const KEY: &str = "clave-de-mentira-0123";

fn call(endpoint: &str) -> (Arc<Stage>, Voice) {
    let (stage, voice) = stage(endpoint);
    voice.set_key("gemini", KEY).unwrap();
    assert!(voice.status().has_gemini_key);
    voice.configure(VoiceSettings { mode: "live".into(), live_voice: "Puck".into(), ..settings(&voice) }).unwrap();
    stage.phase("idle");
    stage.bench.hear("oye trex cómo va mangi");
    let setup = stage.wait("voice://tool", |tool| tool["name"] == "voice_setup");
    voice.answer_tool(setup["id"].as_str().unwrap(), json!({ "coordinate": true, "compact": true, "idleMinutes": 0 }));
    (stage, voice)
}

#[test]
fn a_call_talks_asks_for_tools_survives_a_cut_and_says_goodbye() {
    let (told, seen) = std::sync::mpsc::channel::<Value>();
    let endpoint = gemini(move |count, asked, mut socket| { let told = told.clone(); async move {
        assert_eq!(asked, format!("/live?key={KEY}"));
        let setup = next(&mut socket).await;
        told.send(setup).unwrap();
        send(&mut socket, json!({ "setupComplete": {} })).await;
        if count == 1 {
            assert_eq!(important(&mut socket).await, json!({ "realtimeInput": { "text": "cómo va mangi" } }));
            send(&mut socket, json!({ "sessionResumptionUpdate": { "resumable": true, "newHandle": "h-1" } })).await;
            send(&mut socket, json!({ "toolCall": { "functionCalls": [{ "id": "c1", "name": "get_status", "args": {} }] } })).await;
            let answer = important(&mut socket).await;
            assert_eq!(answer["toolResponse"]["functionResponses"][0], json!({ "id": "c1", "name": "get_status", "response": { "proyectos": ["mangi"] } }));
            use base64::Engine;
            let voice = base64::engine::general_purpose::STANDARD.encode(vec![1u8; 4800]);
            send(&mut socket, json!({ "serverContent": { "modelTurn": { "parts": [{ "inlineData": { "data": voice } }] }, "outputTranscription": { "text": "Va bien." } } })).await;
            // El micrófono sigue llegando.
            while next(&mut socket).await["realtimeInput"]["audio"]["mimeType"] != "audio/pcm;rate=16000" {}
            drop(socket);
        } else {
            send(&mut socket, json!({ "toolCall": { "functionCalls": [{ "id": "c2", "name": "interrupt", "args": { "session": "s1" } }, { "id": "c2", "name": "interrupt", "args": { "session": "s1" } }] } })).await;
            let (one, two) = (important(&mut socket).await, important(&mut socket).await);
            let wrong = [&one, &two].into_iter().filter(|answer| answer["toolResponse"]["functionResponses"][0]["response"]["error"].as_str().is_some_and(|why| why.contains("repetida"))).count();
            assert_eq!(wrong, 1, "una orden repetida no se ejecuta dos veces: {one} {two}");
            send(&mut socket, json!({ "toolCall": { "functionCalls": [{ "id": "c3", "name": "end_call", "args": {} }] } })).await;
            while let Some(Ok(message)) = socket.next().await { if message.is_close() { break; } }
        }
    } });
    let (stage, voice) = call(&endpoint);
    let first = seen.recv_timeout(WAIT).unwrap();
    assert_eq!(first["setup"]["generationConfig"]["speechConfig"]["voiceConfig"]["prebuiltVoiceConfig"]["voiceName"], "Puck");
    assert_eq!(first["setup"]["sessionResumption"], json!({}));
    let asked = stage.wait("voice://tool", |tool| tool["name"] == "get_status");
    assert!(voice.start_dictation("chat-1".into(), "d-1".into()).unwrap_err().contains("llamada en curso"));
    voice.answer_tool(asked["id"].as_str().unwrap(), json!({ "proyectos": ["mangi"] }));
    assert_eq!(seen.recv_timeout(WAIT).unwrap()["setup"]["sessionResumption"], json!({ "handle": "h-1" }), "se retoma la misma conversación");
    let asked = stage.wait("voice://tool", |tool| tool["name"] == "interrupt");
    voice.answer_tool(asked["id"].as_str().unwrap(), json!({ "ok": true }));
    let ended = stage.wait("voice://live", |live| live["state"] == "ended");
    assert_eq!((ended["reason"].as_str(), ended.get("error")), (Some("goodbye"), None));
    assert_eq!(stage.all("voice://tool").iter().filter(|tool| tool["name"] == "interrupt").count(), 1);
    assert!(stage.all("voice://live").iter().any(|live| live["kind"] == "said" && live["text"] == "Va bien."));
    assert!(stage.bench.log().contains(&"suena: 2400 muestras a 24000 Hz".to_string()), "{:?}", stage.bench.log());
    stage.phase("live");
    // Al colgar vuelve la escucha local.
    stage.bench.hear("oye trex");
    stage.wait("voice://tool", |tool| tool["name"] == "voice_setup" && tool["call"] == 2);
    voice.hang_up();
}

#[test]
fn a_rejected_key_says_why_without_showing_it() {
    use tokio_tungstenite::tungstenite::protocol::{frame::coding::CloseCode, CloseFrame};
    let endpoint = gemini(|_, _, mut socket| async move {
        next(&mut socket).await;
        socket.close(Some(CloseFrame { code: CloseCode::Policy, reason: "API key not valid".into() })).await.unwrap();
        while socket.next().await.is_some() {}
    });
    let (stage, _voice) = call(&endpoint);
    let ended = stage.wait("voice://live", |live| live["state"] == "ended");
    assert_eq!(ended["error"], "Gemini rechazó la conexión: API key not valid");
    assert!(!format!("{:?}", lock(&stage.events)).contains(KEY));
}

#[test]
fn progress_of_the_agents_is_told_when_nobody_speaks_and_orders_nothing() {
    let endpoint = gemini(|_, _, mut socket| async move {
        next(&mut socket).await;
        send(&mut socket, json!({ "setupComplete": {} })).await;
        important(&mut socket).await;
        let notice = important(&mut socket).await["realtimeInput"]["text"].as_str().unwrap().to_string();
        assert!(notice.starts_with("Aviso interno de progreso.") && notice.ends_with("codex #3 completed"), "{notice}");
        send(&mut socket, json!({ "toolCall": { "functionCalls": [{ "id": "c1", "name": "delegate_tasks", "args": {} }] } })).await;
        assert!(important(&mut socket).await["toolResponse"]["functionResponses"][0]["response"]["error"].as_str().unwrap().contains("no autoriza"));
        // En cuanto habla la persona, vuelve a mandar ella.
        send(&mut socket, json!({ "serverContent": { "inputTranscription": { "text": "adiós" } } })).await;
        send(&mut socket, json!({ "toolCall": { "functionCalls": [{ "id": "c2", "name": "end_call", "args": {} }] } })).await;
        while socket.next().await.is_some() {}
    });
    let (stage, voice) = call(&endpoint);
    stage.wait("voice://live", |live| live["state"] == "talking");
    voice.progress(1, "codex", "completed", 3);
    voice.progress(1, "intruso", "completed", 4);
    voice.progress(9, "codex", "failed", 5);
    stage.wait("voice://live", |live| live["kind"] == "notice");
    stage.wait("voice://live", |live| live["reason"] == "goodbye");
    assert!(!stage.all("voice://tool").iter().any(|tool| tool["name"] == "delegate_tasks"));
}
