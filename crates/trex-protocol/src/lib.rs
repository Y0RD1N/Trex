//! Lo que se dicen el servidor de Trex y quien lo maneja desde el mismo equipo: la interfaz de
//! terminal, las órdenes sueltas (`trex-server status`) y, por SSH, Trex desktop.
//!
//! Viaja por un socket local (Unix o tubería con nombre de Windows), un JSON por línea. Quien llama
//! manda un [`Request`]; el servidor contesta con un [`Reply`] del mismo `id` y, a quien se apunta,
//! le manda [`Notice`] cuando algo cambia. Cada petición es un tipo que implementa [`Call`], así
//! que el nombre, los argumentos y la respuesta no se pueden desparejar.
use std::net::Ipv4Addr;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(feature = "client")]
pub mod client;
#[cfg(feature = "client")]
mod lines;
#[cfg(feature = "client")]
pub mod local;
#[cfg(feature = "client")]
pub mod server;

#[cfg(feature = "client")]
pub use client::Client;

/// Sube cuando un cambio deja fuera a clientes anteriores.
pub const PROTOCOL: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Reply {
    Done { id: u64, result: Value },
    Failed { id: u64, error: String },
}

/// Algo cambió. No lleva los datos nuevos: quien los muestre los vuelve a pedir.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    pub notice: Topic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Topic { Status, Remote, Sessions, Projects, Log }

/// Datos que el servidor manda a una conexión sin que los pida cada vez, en el orden en que salieron.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Push {
    /// Qué es: [`CHAT`], [`TERMINAL`], [`IMAGES`], [`ALERT`] o [`ASK`].
    pub push: String,
    pub data: Value,
}

/// Cómo va un chat que se sigue con [`FollowChat`]: primero entero y después solo lo que cambia.
pub const CHAT: &str = "chat";
/// Algo que el servidor le pide a la ventana que está a cargo: un [`Ask`], que se contesta con [`AnswerDesk`].
pub const ASK: &str = "ask";

/// Con esto en una línea avisa `trex-server bridge` de que lo siguiente ya es del servidor.
pub const BRIDGE: &str = "TREX-PUENTE";

/// Se abrió Trex otra vez con una ventana ya en marcha: que se ponga delante.
pub const SHOW: &str = "show";

/// Algo de un chat que merece la atención de la persona: un [`Alert`]. Lo recibe quien haya pedido [`GetHome`].
pub const ALERT: &str = "alert";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert { pub chat: String, pub kind: AlertKind }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AlertKind {
    /// Terminó su trabajo.
    Ready,
    /// Pide permiso o hace una pregunta.
    Attention,
    /// Le llegó algo de otro proyecto y espera a que la persona escriba.
    Answer,
    Error,
}

/// Las imágenes de un chat cambiaron: su id. Se vuelven a pedir con [`AskImages`].
pub const IMAGES: &str = "images";

/// Lo que sale de una terminal que se sigue con [`FollowTerminal`]: un [`Output`].
pub const TERMINAL: &str = "terminal";

/// Un trozo de lo que escribió una terminal, en orden y sin huecos.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Output {
    pub terminal: String,
    /// El del seguimiento que lo pidió.
    pub stream: u64,
    /// Cuántos envíos van con este. Se devuelve con [`SeenTerminal`] después de dibujarlo.
    pub seen: u64,
    /// Va sobre una pantalla vacía: es el primero, el proceso es otro o la ventana se quedó tan atrás que se le manda lo que hay.
    pub fresh: bool,
    /// El tamaño con el que se escribió. El último que llega es el que tiene ahora.
    pub cols: u16,
    pub rows: u16,
    /// Los bytes tal como salieron: un carácter puede quedar a medias y seguir en el siguiente.
    #[serde(with = "bytes")]
    pub data: Vec<u8>,
    /// Lo que pregunte el programa aquí lo contesta esta ventana. En lo ya pasado, o si hay otra usándola, no contesta nadie.
    pub answers: bool,
    /// Cómo está ahora, si cambió. Va siempre detrás de todo lo que escribió antes.
    pub state: Option<TerminalState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "camelCase")]
pub enum TerminalState {
    Starting,
    Running,
    /// Terminó, con el código que dio.
    Exited { code: i64 },
    /// No se pudo iniciar, y por qué.
    Failed { error: String },
}

mod bytes {
    use base64::{prelude::BASE64_STANDARD, Engine};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], to: S) -> Result<S::Ok, S::Error> { to.serialize_str(&BASE64_STANDARD.encode(bytes)) }

    pub fn deserialize<'a, D: Deserializer<'a>>(from: D) -> Result<Vec<u8>, D::Error> {
        BASE64_STANDARD.decode(String::deserialize(from)?).map_err(serde::de::Error::custom)
    }
}

/// Un comando del núcleo que tiene que atender la ventana: es ella quien tiene el navegador y los móviles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask { pub id: u64, pub command: String, pub args: Value }

/// Una petición: su nombre, lo que lleva y lo que devuelve.
pub trait Call: Serialize + DeserializeOwned + Send {
    const METHOD: &'static str;
    type Answer: Serialize + DeserializeOwned + Send;
}

/// Declara peticiones. Los campos son los argumentos: `RevokeDevice { id: String } => "device.revoke" -> ()`.
macro_rules! calls {
    ($($(#[$doc:meta])* $name:ident { $($(#[$field_doc:meta])* $field:ident: $ty:ty),* $(,)? } => $method:literal -> $answer:ty;)*) => { $(
        $(#[$doc])*
        #[derive(Debug, Clone, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub struct $name { $($(#[$field_doc])* pub $field: $ty),* }
        impl Call for $name { const METHOD: &'static str = $method; type Answer = $answer; }
    )*
        /// El nombre de todas las peticiones, para comprobar que se atienden.
        pub const METHODS: &[&str] = &[$($method),*];
    };
}

calls! {
    /// Primer mensaje de cada conexión. El servidor contesta aunque la versión no coincida.
    Hello { protocol: u32, client: String } => "hello" -> Welcome;
    /// Recibir [`Notice`] en esta conexión.
    Watch { topics: Vec<Topic> } => "watch" -> ();
    GetStatus {} => "status" -> ServerStatus;
    /// Últimas líneas del registro, de la más antigua a la más reciente.
    GetLog { lines: usize } => "log" -> Vec<LogLine>;
    /// Termina el servidor. Con `wait`, espera a que ningún chat esté trabajando. Contesta cuando ya
    /// está todo recogido; si quien lo pidió cierra la conexión antes, deja de esperarse y sigue.
    Stop { wait: bool } => "stop" -> ();

    GetRemote {} => "remote" -> RemoteStatus;
    ConfigureRemote { settings: RemoteSettings } => "remote.configure" -> RemoteStatus;
    /// Código de un solo uso para vincular un dispositivo.
    StartPairing {} => "pairing.start" -> PairingCode;
    CancelPairing {} => "pairing.cancel" -> ();
    RevokeDevice { id: String } => "device.revoke" -> ();

    GetProjects {} => "projects" -> Vec<ProjectSummary>;
    /// `name` vacío usa el nombre de la carpeta.
    AddProject { path: String, name: Option<String> } => "project.add" -> ProjectSummary;
    /// Quita el proyecto de la lista. Nunca borra la carpeta.
    RemoveProject { id: String } => "project.remove" -> ();
    /// Cambia el nombre con el que se ve o si es favorito. Lo que no viene se queda como está.
    ChangeProject { id: String, #[serde(default)] name: Option<String>, #[serde(default)] favorite: Option<bool> } => "desk.project.change" -> ();
    /// Lo pone antes o después de otro. Los favoritos y los demás se ordenan por separado.
    MoveProject { id: String, beside: String, after: bool } => "desk.project.move" -> ();
    /// Pone delante las ventanas abiertas. Contesta si había alguna.
    ShowDesk {} => "desk.show" -> bool;
    /// Si la persona tiene esta ventana delante. Mientras sea así, lo que pasa en los chats no se avisa a sus móviles.
    FaceDesk { front: bool } => "desk.front" -> ();
    GetSessions {} => "sessions" -> Vec<SessionSummary>;
    /// Qué asistentes hay instalados y listos en este equipo.
    GetAssistants {} => "assistants" -> Vec<Assistant>;

    /// La ventana de Trex se pone a cargo: mientras dure esta conexión decide ella cuándo se entrega la cola,
    /// qué pasa entre agentes y quién atiende a los móviles. `config` es su `config.json`. Al cortarse la
    /// conexión, por lo que sea, el servidor vuelve a hacerlo todo.
    AttendDesk { config: Value } => "desk.attend" -> Desk;
    /// Los proyectos, los perfiles o los ajustes de la ventana cambiaron.
    SyncDesk { config: Value } => "desk.sync" -> ();
    /// Los chats que hay y lo que hicieron los móviles mientras no había ventana. Lo segundo se cuenta una vez.
    ReviewDesk {} => "desk.review" -> Away;
    /// La persona cambió la memoria de un proyecto o, sin `project`, la activó o la apagó.
    ForgetMemory { project: Option<String> } => "desk.memory" -> ();
    /// El puente con el navegador de la ventana se abrió, se cerró o cambió de ajustes.
    BrowserDesk {} => "desk.browser" -> ();
    /// La respuesta a un [`Ask`]. `error` tal como lo dio el comando.
    AnswerDesk { id: u64, result: Value, error: Option<Value> } => "desk.answer" -> ();

    /// Un comando `images_*` sobre las imágenes de un chat de aquí: el servidor es quien las crea y sabe cómo van.
    AskImages { command: String, args: Value } => "desk.images" -> Value;

    /// Lo que hace falta para dibujar la ventana. Se vuelve a pedir con cada aviso de [`Topic::Sessions`].
    GetHome {} => "desk.home" -> Home;
    /// Cambia los ajustes que vienen en `changes`, con sus nombres de `config.json`. Los demás se quedan como están.
    ChangeSettings { changes: Value } => "desk.settings" -> ();
    /// Un comando del núcleo de los que usa una ventana (archivos, Git, memoria…), en el equipo del servidor.
    RunCommand { command: String, args: Value } => "desk.run" -> Value;

    /// Abre un chat nuevo o retoma una conversación (su id y su título). Contesta con su id. Lo que no se elige es lo
    /// último que se usó con ese asistente.
    StartChat { project: String, profile: String, #[serde(default)] conversation: Option<(String, String)>, #[serde(default)] model: Option<String>,
        #[serde(default)] effort: Option<String>, #[serde(default)] fast: Option<bool>, #[serde(default)] mode: Option<String> } => "chat.new" -> String;
    /// Las conversaciones de un proyecto que guarda un perfil, para retomar una con [`StartChat`]. La más reciente, primero.
    PastChats { project: String, profile: String } => "chat.past" -> Vec<PastChat>;
    /// Los mensajes que contienen un texto, en los chats de Trex y en el historial de Claude Code y Codex.
    FindText { query: String } => "chat.find" -> Vec<Found>;
    /// Los archivos que se han entregado en los chats de un proyecto, los últimos primero.
    FindFiles { project: String } => "chat.files" -> Vec<Found>;
    /// Abre un chat con lo que la ventana guarda de él (un `PersistedTab`), o vuelve al que ya está en marcha.
    /// `project` es el suyo, que puede ser más nuevo que la última configuración; `fast`, la velocidad elegida al
    /// abrirlo, que no se guarda.
    OpenChat { tab: Value, project: Option<Value>, fast: Option<bool> } => "chat.open" -> ();
    CloseChat { chat: String } => "chat.close" -> ();
    /// Abre un chat de varios agentes, o convierte en uno `chat`, que conserva su sitio y su conversación. `plan` es un `Plan`
    /// del motor. Contesta con su id; quien seguía el chat convertido lo sigue desde el principio.
    PlanChat { project: String, #[serde(default)] chat: Option<String>, plan: Value } => "chat.plan" -> String;
    /// Guarda lo hablado en un chat y el estado de sus archivos para seguirlo con otra cuenta: un `Packed` del motor.
    PackChat { chat: String } => "chat.pack" -> Value;
    /// Sigue un chat en otro nuevo, con otra cuenta y lo que guardó [`PackChat`]. Contesta con el id del nuevo.
    HandOffChat { chat: String, package: String, profile: String, #[serde(default)] model: Option<String>, #[serde(default)] instruction: String } => "chat.handoff" -> String;
    /// Lo pone antes o después de otro chat de su proyecto.
    MoveChat { chat: String, beside: String, after: bool } => "chat.move" -> ();
    /// Recibir por [`CHAT`] cómo va. `stream` vuelve en cada envío: así se distingue de otro seguimiento anterior.
    FollowChat { chat: String, stream: u64 } => "chat.follow" -> ();
    UnfollowChat { chat: String, stream: u64 } => "chat.unfollow" -> ();
    /// Una acción sobre el chat, o sobre uno de los agentes de una sala o de un equipo: un `ChatAction` del motor.
    /// Contesta cuando se le entregó al asistente.
    ActOnChat { chat: String, member: Option<String>, action: Value } => "chat.act" -> Acted;

    /// Una terminal nueva en la carpeta del proyecto. Contesta con su id y ya sale en [`Home::chats`]: se cierra, se mueve
    /// y cambia de nombre como un chat. Su proceso empieza cuando alguien la mira por primera vez, ya con su tamaño.
    NewTerminal { project: String } => "terminal.new" -> String;
    /// Recibir por [`TERMINAL`] lo que hay en su pantalla y lo que vaya saliendo. La usa la última ventana que la siguió,
    /// escribió en ella o le cambió el tamaño: la terminal tiene el tamaño de esa.
    FollowTerminal { terminal: String, stream: u64, cols: u16, rows: u16 } => "terminal.follow" -> ();
    UnfollowTerminal { terminal: String, stream: u64 } => "terminal.unfollow" -> ();
    /// Ya se dibujaron los envíos hasta `seen`. Con unos pocos sin confirmar se deja de mandar: una ventana lenta no
    /// acumula nada ni hace esperar a las demás.
    SeenTerminal { terminal: String, stream: u64, seen: u64 } => "terminal.seen" -> ();
    /// Lo que se teclea o se pega, tal como lo espera el programa.
    WriteTerminal { terminal: String, data: String } => "terminal.write" -> ();
    ResizeTerminal { terminal: String, cols: u16, rows: u16 } => "terminal.resize" -> ();
    /// Vuelve a abrir una que terminó o que no se pudo iniciar, con la pantalla vacía. Si está en marcha no hace nada.
    RestartTerminal { terminal: String } => "terminal.restart" -> ();
}

/// Los proyectos (General, el primero), los perfiles que se pueden abrir en ese equipo, los ajustes y lo que se guarda de
/// la ventana, con la forma que tienen en `config.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Home { pub projects: Vec<Value>, pub profiles: Vec<Value>, pub settings: Value, pub ui: Value, pub chats: Vec<HomeChat> }

/// Un chat o una terminal abiertos: lo que se guarda (un `PersistedTab`) y cómo va.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeChat {
    pub tab: Value,
    /// Cómo se llama ahora y quién lo atiende: `claude`, `codex`, `antigravity`, `trex` o, si es una terminal, `shell`.
    pub title: String,
    pub provider: String,
    pub status: SessionStatus,
    /// Lo que espera de la persona o lo que está haciendo, en una línea.
    pub activity: Option<String>,
    /// Qué espera de la persona: `permission`, `question` o `plan`.
    #[serde(default)]
    pub waits: Option<String>,
    pub updated_at: u64,
    /// Sus subagentes, con su nombre y cómo van.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<Value>,
}

/// Lo que devolvió una acción y cuántos envíos de [`CHAT`] hay que haber recibido para ver ya su efecto (0 si la
/// ventana no sigue ese chat).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Acted { pub result: Value, pub seen: u64 }

/// Lo que encuentra la ventana al ponerse a cargo.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Desk {
    /// Accesos al navegador que ya usan los chats en marcha: siguen valiendo cuando lo atiende la ventana.
    pub grants: Vec<Value>,
    /// Chats que están trabajando o esperando una respuesta.
    pub working: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Away {
    /// Los que hay ahora en el servidor, como `PersistedTab`: su nombre o su conversación pueden ser otros, y
    /// alguno pudo abrirse desde el móvil.
    pub chats: Vec<Value>,
    /// De esos, los que están trabajando o esperando una respuesta.
    pub working: Vec<String>,
    /// Los que se cerraron desde el móvil.
    pub closed: Vec<String>,
    /// Proyectos marcados o desmarcados como favoritos.
    pub favorites: std::collections::BTreeMap<String, bool>,
    /// Los que creó un chat a petición de otro, con la forma de `config.json`.
    pub projects: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Welcome { pub protocol: u32, pub version: String }

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServerStatus {
    pub version: String,
    /// Nombre del equipo, el que ven los móviles.
    pub host: String,
    /// `linux`, `windows` o `macos`, y la arquitectura (`aarch64`, `x86_64`).
    pub platform: String,
    pub arch: String,
    pub pid: u32,
    /// El programa que está en marcha: puede haber más de una copia en el equipo.
    pub program: String,
    /// Momento del arranque (ms desde epoch).
    pub started_at: u64,
    pub data_dir: String,
    pub sessions: SessionCounts,
    pub memory: Memory,
    /// Arranca solo.
    pub installed: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionCounts { pub working: u32, pub needs: u32, pub idle: u32, pub exited: u32 }

/// En bytes; 0 cuando el sistema no lo dice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Memory { pub server: u64, pub agents: u64, pub free: u64, pub total: u64 }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine { pub at: u64, pub level: LogLevel, pub text: String }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LogLevel { Info, Warn, Error }

/// Lo que se elige para que entren los móviles. Los mismos nombres que `remote_configure`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteSettings {
    pub enabled: bool,
    /// IPv4 en la que escucha: la de WireGuard, Tailscale o la red local. Nunca todas.
    pub address: String,
    pub port: u16,
    /// Además escucha en 127.0.0.1 y publica el puerto con `tailscale serve` (HTTPS).
    pub tailscale_serve: bool,
}

impl RemoteSettings {
    /// Lo que no se acepta venga de donde venga: un puerto reservado o escuchar en todas las redes.
    pub fn check(&self) -> Result<(), String> {
        if self.port < 1024 { return Err("Usa un puerto entre 1024 y 65535.".into()); }
        if !self.enabled && self.address.is_empty() { return Ok(()); }
        match self.address.parse::<Ipv4Addr>() {
            Ok(address) if address.is_unspecified() || address.is_broadcast() || address.is_multicast() => {
                Err("Elige una red concreta: escuchar en todas no está permitido.".into())
            }
            Ok(_) => Ok(()),
            Err(_) => Err("Elige en qué red escucha el control remoto.".into()),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteStatus {
    #[serde(flatten)]
    pub settings: RemoteSettings,
    pub running: bool,
    pub error: Option<String>,
    /// Direcciones que se abren desde el móvil.
    pub urls: Vec<String>,
    pub networks: Vec<Network>,
    pub devices: Vec<Device>,
    pub tailscale: Tailscale,
}

/// Lo que se sabe de Tailscale en ese equipo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tailscale { pub installed: bool, pub running: bool, pub dns_name: Option<String> }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    pub name: String,
    pub address: String,
    /// `wireguard`, `tailscale`, `lan` u `other`.
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device { pub id: String, pub name: String, pub created_at: u64, pub last_seen: u64, pub connected: bool }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingCode {
    pub code: String,
    /// Cuándo deja de valer (ms desde epoch).
    pub expires_at: u64,
    /// Lo que lleva el QR: la dirección con el código.
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary { pub id: String, pub name: String, pub path: String, pub favorite: bool, pub sessions: u32 }

/// Un mensaje encontrado, o un archivo que se entregó en él.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub location: FoundIn,
    pub item_id: String,
    /// Quién lo dijo: `user`, `text` o `tool`.
    pub role: String,
    pub snippet: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<FoundFile>,
}

/// La conversación en la que está.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundIn { pub project_id: String, pub project_name: String, pub profile_id: String, pub conversation_id: String, #[serde(default)] pub session_id: String, #[serde(default)] pub cwd: String, pub title: String }

/// `capture`: no es un archivo, sino una captura de la sesión.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoundFile { pub path: String, pub label: String, #[serde(default)] pub capture: bool }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PastChat { pub id: String, pub title: String, pub updated_at: f64 }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub project: String,
    pub provider: String,
    pub model: Option<String>,
    pub status: SessionStatus,
    /// Lo que espera de la persona o lo que está haciendo, en una línea.
    pub activity: Option<String>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionStatus { Needs, Working, Idle, Exited }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Assistant {
    /// `claude`, `codex`, `antigravity` o `trex`.
    pub provider: String,
    pub name: String,
    pub installed: bool,
    pub version: Option<String>,
    /// Qué falta para usarlo, si falta algo.
    pub problem: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_reply_tells_success_from_failure() {
        let done: Reply = serde_json::from_value(json!({ "id": 1, "result": null })).unwrap();
        assert!(matches!(done, Reply::Done { id: 1, .. }), "un resultado vacío también es un resultado");
        let failed: Reply = serde_json::from_value(json!({ "id": 2, "error": "no" })).unwrap();
        assert!(matches!(failed, Reply::Failed { id: 2, .. }));
    }

    #[test]
    fn remote_status_keeps_the_settings_at_the_same_level() {
        let status = RemoteStatus { settings: RemoteSettings { enabled: true, port: 7340, ..Default::default() }, ..Default::default() };
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!((json["enabled"].clone(), json["port"].clone(), json["tailscaleServe"].clone()), (json!(true), json!(7340), json!(false)));
        let back: RemoteStatus = serde_json::from_value(json).unwrap();
        assert_eq!(back.settings, status.settings);
    }

    #[test]
    fn only_one_concrete_network_is_accepted() {
        let settings = |enabled, address: &str, port| RemoteSettings { enabled, address: address.into(), port, tailscale_serve: false };
        assert_eq!(settings(true, "10.8.0.1", 7340).check(), Ok(()));
        assert_eq!(settings(false, "", 7340).check(), Ok(()), "apagado puede no haber red elegida");
        for (address, port) in [("0.0.0.0", 7340), ("255.255.255.255", 7340), ("", 7340), ("::", 7340), ("pi.local", 7340), ("10.8.0.1", 80)] {
            assert!(settings(true, address, port).check().is_err(), "{address}:{port}");
        }
        assert!(settings(false, "0.0.0.0", 7340).check().is_err(), "tampoco se deja guardado para luego");
    }

    #[test]
    fn what_a_terminal_writes_travels_whole() {
        let output = Output { terminal: "t-1".into(), data: vec![0x1b, b'[', 0xc3], state: Some(TerminalState::Exited { code: 3_221_225_786 }), ..Default::default() };
        let json = serde_json::to_value(&output).unwrap();
        assert_eq!((json["data"].clone(), json["state"].clone()), (json!("G1vD"), json!({ "is": "exited", "code": 3_221_225_786_u32 })));
        assert_eq!(serde_json::from_value::<Output>(json).unwrap(), output);
    }

    #[test]
    fn calls_travel_with_their_fields_as_arguments() {
        assert_eq!(serde_json::to_value(RevokeDevice { id: "a".into() }).unwrap(), json!({ "id": "a" }));
        assert_eq!(serde_json::to_value(GetStatus {}).unwrap(), json!({}));
        assert_eq!(AddProject::METHOD, "project.add");
    }
}
