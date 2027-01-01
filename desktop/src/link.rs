//! La conexión con los servidores: el de este equipo y los de otros, a los que se entra por SSH ([`crate::visit`]). Vive en su propio
//! hilo y se rehace sola: la ventana solo pide cosas y recibe novedades. A quién va cada cosa lo dice ella misma ([`crate::far`]).
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{App, Global};
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, oneshot, watch};
use trex_protocol::client::LIMIT;
use trex_protocol::{Alert, Call as _, Client, FaceDesk, GetHome, Home, Output, Topic, ALERT, CHAT, IMAGES, SHOW, TERMINAL};

use crate::far;
use crate::host::Source;
use crate::visit::{Call, Visit, Visits};

/// Lo que se contesta a lo que se pide a otro equipo mientras no hay conexión con él.
pub const CUT: &str = "No hay conexión con ese equipo.";
const RETRY: Duration = Duration::from_millis(600);
/// Si no hay manera de arrancarlo, se insiste cada vez más despacio.
const LONGEST: Duration = Duration::from_secs(10);

/// Las órdenes que instalan o arrancan un programa o que preguntan fuera, que pueden tardar minutos, y cuánto se las espera: lo mismo
/// que en la app actual.
const SLOW: [&str; 12] = ["update_cli", "antigravity_install", "trex_cli_models", "trex_cli_save_profile", "blender_bridge", "hyperframes_admin", "images_check", "github_connection_status",
    "account_usage", "trex_desktop_status", "trex_a11y_status", "voice_think"];
const PATIENCE: Duration = Duration::from_secs(300);
/// Con otro equipo la red también cuenta.
const AFAR: Duration = Duration::from_secs(30);

/// Lo que cambia sin que la ventana lo pida.
pub enum News {
    /// Hay conexión. Los chats que se seguían hay que volver a seguirlos.
    On,
    Off(String),
    /// Los proyectos, los ajustes y los chats abiertos.
    Home(Box<Home>),
    /// Cambios de un chat, tal como los cuenta el servidor.
    Chat(Map<String, Value>),
    /// Cambiaron las imágenes que crea un chat.
    Images(String),
    /// Un chat merece la atención de la persona.
    Alert(Alert),
    /// Se abrió Trex otra vez: esta ventana se pone delante.
    Show,
    /// Cómo va la visita a otro equipo.
    Visit(String, Visit),
}

pub struct Order { method: &'static str, params: Value, back: oneshot::Sender<Result<Value, String>> }

impl Order { pub fn refuse(self, why: &str) { let _ = self.back.send(Err(why.into())); } }

/// Lo que escribe cada terminal que se está viendo, por su seguimiento. Va derecho a su vista: no pasa por la ventana ni la repinta.
pub type Screens = Arc<Mutex<HashMap<u64, mpsc::UnboundedSender<Output>>>>;

/// Lo que va a un servidor, y por qué conexión se va con él.
#[derive(Clone)]
struct Line { orders: mpsc::UnboundedSender<Order>, turn: watch::Receiver<u64> }

#[derive(Clone)]
pub struct Link { near: Line, far: Arc<Mutex<HashMap<String, Line>>>, screens: Screens, over: Arc<AtomicBool>, front: Arc<watch::Sender<bool>>, visits: Option<Visits> }

impl Link {
    /// Las peticiones salen en el orden en que se hacen, cada una hacia el servidor de lo que nombra.
    pub fn ask(&self, method: &'static str, params: Value) -> oneshot::Receiver<Result<Value, String>> { let to = far::route(&params); self.ask_to(to.as_deref(), method, params) }

    /// Le pide algo a un servidor en concreto: `None` es el de este equipo.
    pub fn ask_to(&self, server: Option<&str>, method: &'static str, mut params: Value) -> oneshot::Receiver<Result<Value, String>> {
        let (back, answer) = oneshot::channel();
        far::settle(&mut params, server);
        let order = Order { method, params, back };
        match server {
            None => { let _ = self.near.orders.send(order); }
            Some(key) => match self.far.lock().unwrap().get(key) { Some(line) => { let _ = line.orders.send(order); } None => order.refuse("Ese servidor ya no está en Trex.") },
        }
        answer
    }

    /// Empieza a visitar un servidor de otro equipo. Lo que pase llega como [`News::Visit`].
    pub fn visit(&self, key: &str, host: trex_ssh::Host, by_hand: bool) {
        let Some(visits) = &self.visits else { return };
        let ((orders, asked), (now, turn)) = (mpsc::unbounded_channel(), watch::channel(0));
        self.far.lock().unwrap().insert(key.into(), Line { orders, turn });
        visits.start(key, host, by_hand, asked, now, self.screens.clone());
    }

    /// Le dice algo a una visita: que vuelva a probar, que instale el servidor…
    pub fn call(&self, key: &str, call: Call) { if let Some(visits) = &self.visits { visits.call(key, call); } }

    /// Que se pueda entrar en ese equipo sin contraseña.
    pub fn admit(&self, key: &str) { if let Some(visits) = &self.visits { visits.admit(key); } }

    pub fn leave(&self, key: &str) { self.far.lock().unwrap().remove(key); if let Some(visits) = &self.visits { visits.stop(key); } }

    /// Si la persona tiene Trex delante. Lo saben todos los servidores, también los que se conecten después: así no la avisan en el móvil.
    pub fn face(&self, front: bool) { self.front.send_if_modified(|known| std::mem::replace(known, front) != front); }

    /// Trex se cierra: la próxima vez que se corte ya no se vuelve a arrancar el servidor.
    pub fn finish(&self) { self.over.store(true, Ordering::Relaxed); }

    /// Una conexión que no va a ninguna parte.
    #[cfg(test)]
    pub fn nowhere() -> Self { Self { near: Line { orders: mpsc::unbounded_channel().0, turn: watch::channel(0).1 }, far: Arc::default(), screens: Screens::default(), over: Arc::default(), front: Arc::new(watch::channel(false).0), visits: None } }
}

impl Global for Link {}

/// Un servidor de mentira, con la conexión ya hecha: guarda lo que se le pide y escribe en las terminales que se siguen.
#[cfg(test)]
pub struct Fake { asked: mpsc::UnboundedReceiver<Order>, screens: Screens, _turn: watch::Sender<u64> }

#[cfg(test)]
impl Fake {
    pub fn install(cx: &mut App) -> Self {
        let ((orders, asked), (now, turn), screens) = (mpsc::unbounded_channel(), watch::channel(1), Screens::default());
        cx.set_global(Link { near: Line { orders, turn }, far: Arc::default(), screens: screens.clone(), over: Arc::default(), front: Arc::new(watch::channel(false).0), visits: None });
        Self { asked, screens, _turn: now }
    }

    /// Lo que se le ha pedido desde la última vez. A todo dice que sí.
    pub fn asked(&mut self) -> Vec<(&'static str, Value)> {
        std::iter::from_fn(|| self.asked.try_recv().ok()).map(|order| { let _ = order.back.send(Ok(Value::Null)); (order.method, order.params) }).collect()
    }

    pub fn write(&self, output: Output) { let _ = self.screens.lock().unwrap()[&output.stream].send(output); }
}

/// Le pide algo al servidor desde cualquier vista. `method` es uno de los de `trex-protocol`.
pub fn ask(method: &'static str, params: Value, cx: &App) -> oneshot::Receiver<Result<Value, String>> { cx.global::<Link>().ask(method, params) }

/// Le pide algo que no nombra nada suyo al servidor de `near`, que es un chat, un proyecto o una ruta.
pub fn ask_near(near: &str, method: &'static str, params: Value, cx: &App) -> oneshot::Receiver<Result<Value, String>> { cx.global::<Link>().ask_to(far::server_of(near), method, params) }

/// Le pide una de las órdenes de `COMMANDS` (`crates/trex-server/src/window.rs`), con los mismos nombres y argumentos que en la app actual.
pub fn run(command: &str, args: Value, cx: &App) -> oneshot::Receiver<Result<Value, String>> { ask("desk.run", json!({ "command": command, "args": args }), cx) }

/// Donde llega lo que escriba una terminal. Se pide antes de seguirla con ese mismo número.
pub fn screen(stream: u64, cx: &App) -> mpsc::UnboundedReceiver<Output> {
    let (out, screen) = mpsc::unbounded_channel();
    let mut screens = cx.global::<Link>().screens.lock().unwrap();
    screens.retain(|_, screen| !screen.is_closed());
    screens.insert(stream, out);
    screen
}

/// Por qué conexión se va con el servidor de `near`, contando desde uno; cero mientras no la hay. Lo que se seguía en una no se sigue
/// en la siguiente.
pub fn turns(near: &str, cx: &App) -> watch::Receiver<u64> {
    let link = cx.global::<Link>();
    far::server_of(near).and_then(|key| link.far.lock().unwrap().get(key).map(|line| line.turn.clone())).unwrap_or_else(|| link.near.turn.clone())
}

pub fn start(source: Source) -> (Link, mpsc::UnboundedReceiver<News>) {
    let (orders, mut asked) = mpsc::unbounded_channel();
    let (news, fresh) = mpsc::unbounded_channel();
    let (now, turn) = watch::channel(0);
    let screens = Screens::default();
    let over = Arc::new(AtomicBool::new(false));
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("sin hilos para la conexión");
    let (front, facing) = watch::channel(false);
    let visits = Visits::new(runtime.handle().clone(), source.data().join("ssh"), news.clone(), facing.clone());
    let link = Link { near: Line { orders, turn }, far: Arc::default(), screens: screens.clone(), over: over.clone(), front: Arc::new(front), visits: Some(visits) };
    std::thread::Builder::new().name("servidor".into()).spawn(move || {
        runtime.block_on(async move {
            let (mut count, mut pause) = (0, RETRY);
            while !over.load(Ordering::Relaxed) {
                match source.connect().await {
                    Ok(client) => {
                        (count, pause) = (count + 1, RETRY);
                        now.send_replace(count);
                        if serve(client, None, &mut asked, &news, &screens, facing.clone()).await.is_none() { return; }
                        now.send_replace(0);
                    }
                    Err(why) => { if news.send(News::Off(why)).is_err() { return; } pause = (pause * 2).min(LONGEST); }
                }
                // Lo que se pidió sin conexión no se queda esperando.
                while let Ok(order) = asked.try_recv() { order.refuse("El servidor no está en marcha."); }
                tokio::time::sleep(pause).await;
            }
        });
    }).expect("sin hilo para la conexión");
    (link, fresh)
}

/// Atiende una conexión hasta que se corta. `key` es la clave de un servidor de otro equipo. `None` si ya no hay ventana.
pub async fn serve(client: Client, key: Option<&str>, asked: &mut mpsc::UnboundedReceiver<Order>, news: &mpsc::UnboundedSender<News>, screens: &Screens, mut facing: watch::Receiver<bool>) -> Option<()> {
    let mut pushes = client.pushes();
    let Ok(mut notices) = client.watch(&[Topic::Projects, Topic::Sessions]).await else { return Some(()) };
    news.send(match key { Some(key) => News::Visit(key.into(), Visit::On), None => News::On }).ok()?;
    home(&client, key, news).await?;
    facing.mark_changed();
    loop {
        tokio::select! {
            // Un servidor más antiguo no la conoce y contesta que no: avisa al móvil, como hacía.
            Ok(()) = facing.changed() => { let front = *facing.borrow_and_update(); let _ = client.post(FaceDesk::METHOD, json!({ "front": front }), LIMIT).await; }
            order = asked.recv() => {
                let Order { method, params, back } = order?;
                let command = params["command"].as_str().filter(|_| method == "desk.run").map(String::from);
                let limit = if command.as_deref().is_some_and(|command| SLOW.contains(&command)) { PATIENCE } else if key.is_some() { AFAR } else { LIMIT };
                match client.post(method, params, limit).await {
                    Ok(answer) => {
                        let key = key.map(String::from);
                        tokio::spawn(async move {
                            let answer = answer.await.map_err(|error| error.to_string());
                            let _ = back.send(match key { Some(key) => answer.map(|answer| far::answered(method, command.as_deref(), answer, &key)), None => answer });
                        });
                    }
                    Err(error) => { let _ = back.send(Err(error.to_string())); }
                }
            }
            push = pushes.recv() => match push {
                Some(push) if push.push == CHAT => if let Value::Object(patch) = push.data { news.send(News::Chat(far::heard(patch, key))).ok()?; },
                Some(push) if push.push == IMAGES => if let Value::String(chat) = push.data { news.send(News::Images(far::tag(key, &chat))).ok()?; },
                Some(push) if push.push == ALERT => if let Ok(Alert { chat, kind }) = serde_json::from_value(push.data) { news.send(News::Alert(Alert { chat: far::tag(key, &chat), kind })).ok()?; },
                // Que se abra Trex en otro equipo no es cosa de esta ventana.
                Some(push) if push.push == SHOW => if key.is_none() { news.send(News::Show).ok()?; },
                Some(push) if push.push == TERMINAL => if let Ok(output) = serde_json::from_value::<Output>(push.data) { if let Some(screen) = screens.lock().unwrap().get(&output.stream) { let _ = screen.send(output); } },
                Some(_) => {}
                None => { if key.is_none() { news.send(News::Off("Se cortó la conexión con el servidor.".into())).ok()?; } return Some(()); }
            },
            Some(_) = notices.recv() => {
                while notices.try_recv().is_ok() {}
                home(&client, key, news).await?;
            }
        }
    }
}

async fn home(client: &Client, key: Option<&str>, news: &mpsc::UnboundedSender<News>) -> Option<()> {
    if let Ok(home) = client.call(GetHome {}).await { let home = Box::new(home); news.send(match key { Some(key) => News::Visit(key.into(), Visit::Home(home)), None => News::Home(home) }).ok()?; }
    Some(())
}
