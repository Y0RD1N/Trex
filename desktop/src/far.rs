//! Lo que es de otro equipo. A lo que llega de un servidor de fuera (sus proyectos, sus chats, sus rutas) se le pone delante de quién es,
//! `trex://clave/…`, y cualquier vista lo usa como lo de aquí: al pedir algo con ello, la conexión mira la marca, la quita y se lo
//! manda a quien toca. Lo que no lleva marca es de este equipo.
use serde_json::{Map, Value};
use trex_engine::chat::references::local_file_path;

const MARK: &str = "trex://";

/// Lo que dice de quién es una petición, por orden. Basta con lo primero que venga: una lista puede llevar cosas de varios.
const WHOSE: [&str; 9] = ["chat", "project", "cwd", "session", "terminal", "path", "id", "profile", "from"];

/// Los campos de una respuesta que llevan una ruta entera.
const PATHS: [&str; 7] = ["path", "preview", "cwd", "folder", "directory", "workspace", "root"];

/// La clave del equipo y lo que va detrás, tal como lo conoce él.
pub fn split(value: &str) -> (Option<&str>, &str) {
    let Some((key, rest)) = value.strip_prefix(MARK).and_then(|marked| marked.split_once('/')) else { return (None, value) };
    if key.len() == 8 && key.bytes().all(|letter| letter.is_ascii_hexdigit()) { (Some(key), rest) } else { (None, value) }
}

pub fn server_of(value: &str) -> Option<&str> { split(value).0 }

/// Como lo conoce su equipo, para enseñarlo.
pub fn bare(value: &str) -> &str { split(value).1 }

pub fn tag(key: Option<&str>, value: &str) -> String { key.map_or_else(|| value.into(), |key| format!("{MARK}{key}/{value}")) }

/// Algo que se nombra junto a `near` es de su mismo equipo.
pub fn beside(near: &str, value: &str) -> String { if server_of(value).is_some() { value.into() } else { tag(server_of(near), value) } }

/// La ruta de un enlace de un chat que trabaja en `cwd`, en el equipo que toque.
pub fn linked(href: &str, cwd: &str) -> Option<String> { let (key, here) = split(cwd); local_file_path(href, here).map(|path| tag(key, &path)) }

/// Una ruta como la quiere su equipo: aquí se le pudo añadir algo con la barra de Windows.
fn plain(path: &str) -> String { if path.starts_with('/') { path.replace('\\', "/") } else { path.into() } }

fn first_marked(value: &Value) -> Option<&str> {
    match value { Value::String(text) => server_of(text), Value::Array(list) => list.iter().find_map(first_marked), Value::Object(fields) => fields.values().find_map(first_marked), _ => None }
}

/// A quién va una petición: la clave de su servidor, o nada si es el de este equipo.
pub fn route(params: &Value) -> Option<String> {
    let args = params.get("args").filter(|args| args.is_object()).unwrap_or(params);
    WHOSE.iter().find_map(|name| args.get(*name)?.as_str()).map_or_else(|| first_marked(args), server_of).map(String::from)
}

/// Deja una petición como la entiende el servidor `to`: sin sus marcas y, en las listas, sin lo que es de otros.
pub fn settle(value: &mut Value, to: Option<&str>) {
    match value {
        Value::String(text) => if let (Some(key), rest) = split(text) { if Some(key) == to { *text = plain(rest); } },
        Value::Array(list) => {
            list.retain(|one| one.as_str().and_then(server_of).is_none_or(|key| Some(key) == to));
            for one in list { settle(one, to); }
        }
        Value::Object(fields) => for one in fields.values_mut() { settle(one, to); },
        _ => {}
    }
}

fn mark(value: &mut Value, key: &str) { if let Value::String(text) = value { if !text.is_empty() { *text = tag(Some(key), text); } } }

fn mark_all(fields: &mut Value, names: &[&str], key: &str) { for name in names { if let Some(field) = fields.get_mut(*name) { mark(field, key); } } }

fn whole(path: &str) -> bool { path.starts_with('/') || path.starts_with("~/") || matches!(path.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic()) }

fn mark_paths(value: &mut Value, key: &str) {
    match value {
        Value::Array(list) => for one in list { mark_paths(one, key); },
        Value::Object(fields) => for (name, field) in fields {
            if PATHS.contains(&name.as_str()) && field.as_str().is_some_and(whole) { mark(field, key); } else { mark_paths(field, key); }
        },
        _ => {}
    }
}

/// Pone la marca a lo que contesta un servidor de fuera.
pub fn answered(method: &str, command: Option<&str>, mut answer: Value, key: &str) -> Value {
    match (method, command) {
        ("chat.new" | "terminal.new" | "chat.plan" | "chat.handoff", _) | ("desk.run", Some("attach_file_part")) => mark(&mut answer, key),
        ("project.add", _) => mark_all(&mut answer, &["id", "path"], key),
        ("chat.find" | "chat.files", _) => for found in answer.as_array_mut().into_iter().flatten() {
            if let Some(place) = found.get_mut("location") { mark_all(place, &["projectId", "profileId", "sessionId", "cwd"], key); }
            if let Some(file) = found.get_mut("file") { mark_all(file, &["path"], key); }
        },
        ("desk.run", Some("project_requests_snapshot")) => for one in answer.as_array_mut().into_iter().flatten() { mark_all(one, &["id", "fromSession", "toSession", "answerSession", "fromProject", "toProject", "toProjectId"], key); },
        ("desk.run" | "desk.images", _) => mark_paths(&mut answer, key),
        _ => {}
    }
    answer
}

/// Y a los cambios de un chat.
pub fn heard(mut patch: Map<String, Value>, key: Option<&str>) -> Map<String, Value> {
    if let (Some(key), Some(chat)) = (key, patch.get_mut("chat")) { mark(chat, key); }
    patch
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PI: &str = "0a1b2c3d";
    const OTHER: &str = "99999999";

    fn sent(params: Value) -> (Option<String>, Value) { let (to, mut params) = (route(&params), params); settle(&mut params, to.as_deref()); (to, params) }
    fn pi(value: &str) -> String { tag(Some(PI), value) }

    #[test]
    fn a_request_goes_to_whoever_owns_what_it_names() {
        assert_eq!(sent(json!({ "chat": pi("a"), "action": { "do": "write", "message": { "text": "hola", "files": [pi("/home/pi/x.txt")] } } })),
            (Some(PI.into()), json!({ "chat": "a", "action": { "do": "write", "message": { "text": "hola", "files": ["/home/pi/x.txt"] } } })));
        assert_eq!(sent(json!({ "command": "git_branch", "args": { "cwd": format!("{}\\src\\web", pi("/home/pi/tienda")) } })).1["args"]["cwd"], "/home/pi/tienda/src/web");
        assert_eq!(sent(json!({ "command": "file_info", "args": { "paths": [pi("/a")] } })), (Some(PI.into()), json!({ "command": "file_info", "args": { "paths": ["/a"] } })));
        assert_eq!(sent(json!({ "chat": "b" })), (None, json!({ "chat": "b" })));
    }

    /// Lo que identifica la petición manda; lo de otros equipos que venga en una lista no le dice nada a quien la recibe.
    #[test]
    fn a_list_with_things_of_several_computers_does_not_send_it_to_the_wrong_one() {
        let open = json!(["C:/tienda", pi("/home/pi/tienda"), tag(Some(OTHER), "/srv")]);
        assert_eq!(sent(json!({ "command": "worktree_list", "args": { "project": "C:/tienda", "openPaths": open } })), (None, json!({ "command": "worktree_list", "args": { "project": "C:/tienda", "openPaths": ["C:/tienda"] } })));
        let (to, params) = sent(json!({ "command": "worktree_list", "args": { "project": pi("/home/pi/tienda"), "openPaths": open } }));
        assert_eq!((to.as_deref(), &params["args"]["openPaths"]), (Some(PI), &json!(["C:/tienda", "/home/pi/tienda"])));
    }

    #[test]
    fn a_written_text_is_never_taken_for_a_mark() {
        for text in ["trex://", "trex://algo/otro", "trex://0a1b2c3d", "TREX://0a1b2c3d/x", "mira trex://0a1b2c3d/x"] { assert_eq!(split(text), (None, text)); }
    }

    #[test]
    fn what_comes_back_keeps_working_as_if_it_were_here() {
        assert_eq!(answered("chat.new", None, json!("a"), PI), json!(pi("a")));
        let found = answered("chat.find", None, json!([{ "location": { "projectId": "p", "profileId": "c", "sessionId": "", "cwd": "/w", "conversationId": "k" }, "file": { "path": "/w/a.pdf", "label": "a" } }]), PI);
        assert_eq!(found[0], json!({ "location": { "projectId": pi("p"), "profileId": pi("c"), "sessionId": "", "cwd": pi("/w"), "conversationId": "k" }, "file": { "path": pi("/w/a.pdf"), "label": "a" } }));
        // Las rutas de Git son relativas a su carpeta: se quedan como están.
        let status = answered("desk.run", Some("git_project_status"), json!({ "files": [{ "path": "src/a.rs" }], "root": "/w" }), PI);
        assert_eq!(status, json!({ "files": [{ "path": "src/a.rs" }], "root": pi("/w") }));
        assert_eq!(heard(json!({ "chat": "a" }).as_object().unwrap().clone(), Some(PI))["chat"], pi("a"));
        assert_eq!(heard(json!({ "chat": "a" }).as_object().unwrap().clone(), None)["chat"], "a");
    }

    #[test]
    fn a_link_of_a_chat_opens_in_its_computer() {
        assert_eq!(linked("src/app.ts:4", &pi("/home/pi/tienda")).as_deref(), Some(pi("/home/pi/tienda/src/app.ts").as_str()));
        assert_eq!(linked("/etc/hosts", &pi("/home/pi/tienda")).as_deref(), Some(pi("/etc/hosts").as_str()));
        assert_eq!(linked("src/app.ts", "C:/tienda").as_deref(), Some("C:/tienda/src/app.ts"));
        assert_eq!((beside(&pi("a"), "/x"), beside("a", "/x"), beside("a", &pi("/x"))), (pi("/x"), "/x".into(), pi("/x")));
    }
}
