//! Comandos `/`, subagentes y skills. De `src/chatCommands.ts`.
//!
//! Solo datos y texto: qué disparador hay bajo el cursor (`@` archivos y subagentes, `/` comandos, `$`
//! skills), qué sugerir y cómo queda el mensaje al elegir. Las posiciones van en bytes, como se corta un `&str`.
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::format::compare_text;
use super::state::{AgentInfo, CommandInfo, SkillInfo};
use crate::json::{list, record, Fields, Json};
use crate::session::Provider;
use crate::text::{byte_at, is_space, len16, trim};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    /// `@`, `/` o `$`.
    pub char: char,
    pub query: String,
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SuggestionKind { File, Folder, Agent, Command, Skill }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub id: String,
    pub kind: SuggestionKind,
    pub label: String,
    pub detail: String,
    /// Texto que sustituye al disparador y su consulta.
    pub insert: String,
    /// Comando sin argumentos: al elegirlo se ejecuta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<bool>,
}

// --- Comandos -----------------------------------------------------------------

/// Nombre, descripción y argumentos de los comandos que resuelve el propio chat. En Claude Code sustituyen a los del CLI
/// con el mismo nombre; Codex no tiene comandos en modo servidor y estos son los suyos.
fn local(provider: Provider) -> &'static [(&'static str, &'static str, &'static str)] {
    match provider {
        Provider::Antigravity => &[
            ("new", "Empieza una conversación nueva", ""),
            ("model", "Elige un modelo de Antigravity", ""),
            ("effort", "Elige el esfuerzo disponible", ""),
            ("permissions", "Elige un modo de Antigravity", ""),
            ("status", "Estado del modelo y la conversación", ""),
        ],
        Provider::Trex => &[
            ("recover", "Confirma la revisión de una sesión interrumpida antes de continuar", ""),
            ("new", "Empieza una conversación nueva", ""),
            ("model", "Elige el modelo de la conexión API", ""),
            ("effort", "Elige el esfuerzo que admite el modelo", ""),
            ("permissions", "Cambia los permisos de Trex CLI", ""),
            ("status", "Modelo, esfuerzo, permisos y contexto usado", ""),
        ],
        Provider::Claude => &[
            ("clear", "Empieza una conversación nueva", ""),
            ("model", "Elige el modelo", ""),
            ("effort", "Elige el nivel de esfuerzo", ""),
            ("fast", "Activa o desactiva la velocidad rápida", ""),
            ("permissions", "Cambia lo que Claude puede hacer sin preguntar", ""),
        ],
        Provider::Codex => &[
            ("new", "Empieza una conversación nueva", ""),
            ("compact", "Resume la conversación para liberar contexto", ""),
            ("review", "Revisa los cambios sin confirmar y busca errores", "[qué revisar]"),
            ("init", "Crea un AGENTS.md con las instrucciones del proyecto", ""),
            ("model", "Elige el modelo", ""),
            ("effort", "Elige el nivel de esfuerzo", ""),
            ("fast", "Activa o desactiva la velocidad rápida", ""),
            ("permissions", "Cambia lo que Codex puede hacer sin preguntar", ""),
            ("status", "Modelo, esfuerzo, velocidad, modo y contexto usado", ""),
            ("mcp", "Servidores MCP y sus herramientas", ""),
        ],
    }
}

pub fn local_commands(provider: Provider) -> Vec<CommandInfo> {
    local(provider).iter().map(|(name, description, hint)| CommandInfo { name: name.to_string(), description: description.to_string(), hint: hint.to_string() }).collect()
}

/// Nombres que significan lo mismo en uno y otro asistente.
const SYNONYMS: [[&str; 2]; 2] = [["clear", "new"], ["permissions", "approvals"]];

/// Comando local que corresponde a lo escrito, con sus sinónimos.
pub fn local_command(provider: Provider, name: &str) -> Option<&'static str> {
    let names = || local(provider).iter().map(|(name, ..)| *name);
    match SYNONYMS.iter().find(|words| words.contains(&name)) {
        Some(words) => words.iter().find_map(|word| names().find(|known| known == word)),
        None => names().find(|known| *known == name),
    }
}

/// Comandos del CLI que no tienen sentido fuera de su terminal.
const TERMINAL_ONLY: [&str; 7] = ["color", "focus", "heapdump", "exit", "quit", "vim", "terminal-setup"];

fn starts_with_ignoring_case(value: &str, prefix: &str) -> bool { value.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix)) }

fn without_slash(name: &str) -> &str { name.strip_prefix('/').unwrap_or(name) }

/// Los objetos de una lista que tienen nombre.
fn named(raw: &Value) -> impl Iterator<Item = &Json> { list(raw).iter().filter_map(record).filter(|entry| !entry.text("name").is_empty()) }

/// Comandos que anuncia Claude Code en `initialize`.
pub fn parse_claude_commands(raw: &Value) -> Vec<CommandInfo> {
    named(raw)
        .map(|command| CommandInfo { name: without_slash(command.text("name")).into(), description: command.text("description").into(), hint: command.text("argumentHint").into() })
        .filter(|command| !command.name.starts_with("__") && !TERMINAL_ONLY.contains(&command.name.as_str())
            && !starts_with_ignoring_case(&command.description, "(removed)") && !starts_with_ignoring_case(&command.description, "Renamed to "))
        .collect()
}

pub fn parse_claude_agents(raw: &Value) -> Vec<AgentInfo> {
    named(raw).map(|agent| AgentInfo { name: agent.text("name").into(), description: agent.text("description").into() }).collect()
}

fn by_name(mut skills: Vec<SkillInfo>) -> Vec<SkillInfo> {
    skills.sort_by(|a, b| compare_text(&a.name, &b.name));
    skills
}

/// Catálogo de `reload_skills`: incluye skills del proyecto, de la cuenta y de los plugins.
pub fn parse_claude_skills(raw: &Value) -> Vec<SkillInfo> {
    let (mut seen, off) = (HashSet::new(), Value::Bool(false));
    by_name(named(raw).filter(|skill| {
        let name = without_slash(skill.text("name"));
        !name.is_empty() && !name.contains(is_space) && !name.starts_with("__") && *skill.field("enabled") != off && *skill.field("userInvocable") != off && seen.insert(name)
    }).map(|skill| SkillInfo { name: without_slash(skill.text("name")).into(), description: skill.text("description").into(), path: skill.text("path").into() }).collect())
}

/// Skills de `skills/list` (una entrada por carpeta), sin repetir nombres.
pub fn parse_codex_skills(raw: &Value) -> Vec<SkillInfo> {
    let mut seen = HashSet::new();
    by_name(list(raw).iter().flat_map(|entry| named(entry.field("skills"))).filter(|skill| *skill.field("enabled") != Value::Bool(false) && seen.insert(skill.text("name"))).map(|skill| {
        let descriptions = [skill.field("interface").text("shortDescription"), skill.text("shortDescription"), skill.text("description")];
        let description = descriptions.into_iter().find(|text| !text.is_empty()).unwrap_or("");
        SkillInfo { name: skill.text("name").into(), description: description.into(), path: skill.text("path").into() }
    }).collect())
}

/// Comandos del menú `/`: los locales primero y después los del CLI.
pub fn command_list(provider: Provider, cli_commands: &[CommandInfo]) -> Vec<CommandInfo> {
    let mut commands = local_commands(provider);
    commands.extend(cli_commands.iter().filter(|command| local_command(provider, &command.name).is_none()).cloned());
    commands
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCommand { pub name: String, pub args: String }

/// `/nombre argumentos` al principio del mensaje.
pub fn parse_command(value: &str) -> Option<ParsedCommand> {
    let value = trim(value).strip_prefix('/')?;
    let (name, rest) = value.split_at(value.find(|letter| letter == '/' || is_space(letter)).unwrap_or(value.len()));
    (!name.is_empty() && !rest.starts_with('/')).then(|| ParsedCommand { name: name.to_string(), args: trim(rest).to_string() })
}

/// Fragmentos de código: una variable escrita como ejemplo no cita una skill.
fn code_ranges(value: &str) -> Vec<Range<usize>> {
    let (bytes, mut ranges, mut index) = (value.as_bytes(), Vec::new(), 0);
    while let Some(step) = value[index..].find(['`', '~']) {
        let start = index + step;
        index = start + 1;
        if bytes[..start].iter().rev().take_while(|byte| **byte == b'\\').count() % 2 == 1 { continue; }
        let length = bytes[start..].iter().take_while(|byte| **byte == bytes[start]).count();
        index = start + length;
        let indent = &value[value[..start].rfind('\n').map_or(0, |at| at + 1)..start];
        if bytes[start] == b'~' && (length < 3 || indent.len() > 3 || indent.bytes().any(|byte| byte != b' ')) { continue; }
        let end = value[index..].find(&value[start..index]).map_or(value.len(), |at| index + at + length);
        ranges.push(start..end);
        index = end;
    }
    ranges
}

/// Lo que puede seguir al nombre de una skill para que la cita esté completa.
fn ends_name(rest: &str) -> bool {
    let mut letters = rest.chars();
    match letters.next() {
        Some(':') => letters.next().is_none_or(is_space),
        Some(letter) => is_space(letter) || ".,;!?)]}".contains(letter),
        None => true,
    }
}

/// Coincidencias completas, con prioridad para los nombres más largos (con espacio de nombres) y sin activar ejemplos de código.
fn skill_mentions<'a>(value: &str, skills: &'a [SkillInfo]) -> Vec<(Range<usize>, &'a SkillInfo)> {
    let mut names: Vec<&SkillInfo> = skills.iter().collect();
    names.sort_by_key(|skill| Reverse(len16(&skill.name)));
    let (code, mut mentions, mut index) = (code_ranges(value), Vec::new(), 0);
    while let Some(step) = value[index..].find('$') {
        let start = index + step;
        index = start + 1;
        if let Some(range) = code.iter().find(|range| range.contains(&start)) { index = range.end; continue; }
        if value[..start].chars().next_back().is_some_and(|before| !is_space(before)) { continue; }
        let rest = &value[index..];
        let Some(skill) = names.iter().find(|skill| rest.strip_prefix(skill.name.as_str()).is_some_and(ends_name)) else { continue };
        index += skill.name.len();
        mentions.push((start..index, *skill));
    }
    mentions
}

/// Skills citadas una sola vez, para adjuntarlas al protocolo de Codex.
pub fn mentioned_skills(value: &str, skills: &[SkillInfo]) -> Vec<SkillInfo> {
    let names: HashSet<&str> = skill_mentions(value, skills).into_iter().map(|(_, skill)| skill.name.as_str()).collect();
    skills.iter().filter(|skill| names.contains(skill.name.as_str())).cloned().collect()
}

/// Claude entiende `/skill` tanto al principio como dentro de la petición. El chat conserva `$skill`.
pub fn claude_skill_text(value: &str, skills: &[SkillInfo]) -> String {
    let mut result = value.to_string();
    for (range, skill) in skill_mentions(value, skills).into_iter().rev() {
        let glue = if result[range.end..].chars().next().is_some_and(|after| !is_space(after)) { " " } else { "" };
        result.replace_range(range, &format!("/{}{glue}", skill.name));
    }
    result
}

// --- Disparadores -------------------------------------------------------------

/// Lo que hay a cada lado del cursor; si cae dentro de una letra, cuenta el principio de esa letra.
pub(super) fn around(value: &str, caret: usize) -> (&str, &str) {
    value.split_at((0..=caret.min(value.len())).rev().find(|at| value.is_char_boundary(*at)).unwrap_or(0))
}

/// Disparador bajo el cursor, entre los de `chars`. `/` solo cuenta al principio del mensaje; `@` y `$`, al principio de
/// una palabra.
pub fn find_trigger(value: &str, caret: usize, chars: &str) -> Option<Trigger> {
    let (before, after) = around(value, caret);
    let end = before.len() + after.find(is_space).unwrap_or(after.len());
    let word = &before[before.rfind(is_space).map_or(0, |at| at + before[at..].chars().next().map_or(0, char::len_utf8))..];
    let start = before.len() - word.len();
    let char = word.chars().next().filter(|char| chars.contains(*char))?;
    let opens = match char {
        '/' => start == 0,
        '$' => !code_ranges(value).iter().any(|range| range.contains(&start)),
        _ => char == '@',
    };
    opens.then(|| Trigger { char, query: word[1..].to_string(), start, end })
}

/// Un mensaje sin enviar y dónde queda el cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft { pub text: String, pub caret: usize }

/// Escribe el disparador en el cursor sin consumir la palabra que sigue.
pub fn insert_trigger(text: &str, caret: usize, char: char) -> Draft {
    let same = || Draft { text: text.to_string(), caret };
    // Un comando puede ejecutarse al elegirlo: nunca se sustituye un borrador por uno.
    if char == '/' { return if trim(text).is_empty() { Draft { text: "/".into(), caret: 1 } } else { same() }; }
    if find_trigger(text, caret, char.encode_utf8(&mut [0; 4])).is_some() { return same(); }
    let (before, after) = around(text, caret);
    let glue = |next: Option<char>| if next.is_some_and(|letter| !is_space(letter)) { " " } else { "" };
    let prefix = format!("{before}{}{char}", glue(before.chars().next_back()));
    Draft { text: format!("{prefix}{}{after}", glue(after.chars().next())), caret: prefix.len() }
}

/// Mensaje tras elegir una sugerencia, con el cursor detrás de lo insertado.
pub fn apply_suggestion(value: &str, trigger: &Trigger, insert: &str) -> Draft {
    let (before, after) = (around(value, trigger.start).0, around(value, trigger.end).1);
    let after = if insert.ends_with(' ') { after.strip_prefix(' ').unwrap_or(after) } else { after };
    Draft { text: format!("{before}{insert}{after}"), caret: before.len() + insert.len() }
}

// --- Archivos -----------------------------------------------------------------

/// Carpetas que contienen los archivos (con `/` al final).
pub fn folder_paths(files: &[String]) -> Vec<String> {
    let folders: BTreeSet<&str> = files.iter().flat_map(|file| file.match_indices('/').map(move |(at, _)| &file[..=at])).collect();
    folders.into_iter().map(str::to_string).collect()
}

fn without_last_slash(path: &str) -> &str { path.strip_suffix('/').unwrap_or(path) }

fn base_name(path: &str) -> &str { without_last_slash(path).rsplit('/').next().unwrap_or("") }

/// Parecido entre la ruta y lo escrito; nada si no se parece.
pub fn path_score(path: &str, query: &str) -> Option<f64> {
    if query.is_empty() { return Some(0.0); }
    let (lower, wanted) = (path.to_lowercase(), query.to_lowercase());
    let base = base_name(&lower);
    let score = if base == wanted || base == without_last_slash(&wanted) { 1200 }
        else if base.starts_with(&wanted) { 1000 }
        else if base.contains(&wanted) { 800 }
        else if lower.starts_with(&wanted) { 700 }
        else if lower.contains(&wanted) { 600 }
        else {
            // Letras en orden aunque no estén juntas («chtv» → ChatView).
            let (mut rest, mut gaps) = (lower.as_str(), 0);
            for letter in wanted.chars() {
                let found = rest.find(letter)?;
                gaps += len16(&rest[..found]);
                rest = &rest[found + letter.len_utf8()..];
            }
            300 - gaps.min(250)
        };
    Some(score as f64 - len16(path) as f64 * 0.4)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedPath { pub path: String, pub folder: bool }

/// Cuántas rutas se sugieren.
const PATH_LIMIT: usize = 40;

/// Archivos y carpetas que mejor encajan con lo escrito.
pub fn rank_paths(files: &[String], query: &str) -> Vec<RankedPath> {
    let folders = folder_paths(files);
    let all = || folders.iter().map(|path| (path, true)).chain(files.iter().map(|path| (path, false)));
    let first = |keep: &dyn Fn(&str) -> bool| -> Vec<RankedPath> {
        all().filter(|(path, _)| keep(path)).take(PATH_LIMIT).map(|(path, folder)| RankedPath { path: path.clone(), folder }).collect()
    };
    // Sin consulta: lo que hay en la raíz, carpetas primero.
    if query.is_empty() { return first(&|path| !without_last_slash(path).contains('/')); }
    // Una consulta que acaba en `/` lista el contenido de esa carpeta.
    if query.ends_with('/') {
        let (wanted, length) = (query.to_lowercase(), len16(query));
        let children = first(&|path| path.to_lowercase().starts_with(&wanted) && len16(path) > length && !without_last_slash(&path[byte_at(path, length)..]).contains('/'));
        if !children.is_empty() { return children; }
    }
    let mut scored: Vec<(f64, &String, bool)> = all().filter_map(|(path, folder)| Some((path_score(path, query)? + if folder { 5.0 } else { 0.0 }, path, folder))).collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| compare_text(a.1, b.1)));
    scored.into_iter().take(PATH_LIMIT).map(|(_, path, folder)| RankedPath { path: path.clone(), folder }).collect()
}

// --- Sugerencias --------------------------------------------------------------

/// Los que contienen lo escrito; primero los que empiezan por ello.
fn by_match<'a, T>(items: &'a [T], name: impl Fn(&T) -> &str, query: &str) -> Vec<&'a T> {
    let wanted = query.to_lowercase();
    let mut found: Vec<(bool, &T)> = items.iter().filter_map(|item| {
        let name = name(item).to_lowercase();
        name.contains(&wanted).then(|| (name.starts_with(&wanted), item))
    }).collect();
    found.sort_by_key(|(starts, _)| Reverse(*starts));
    found.into_iter().map(|(_, item)| item).collect()
}

/// De dónde salen las sugerencias de un chat.
#[derive(Debug, Clone, Copy)]
pub struct SuggestionSources<'a> {
    pub provider: Provider,
    pub files: &'a [String],
    pub agents: &'a [AgentInfo],
    pub commands: &'a [CommandInfo],
    pub skills: &'a [SkillInfo],
}

pub fn build_suggestions(trigger: &Trigger, sources: &SuggestionSources) -> Vec<Suggestion> {
    let query = trigger.query.as_str();
    let skills = || by_match(sources.skills, |skill| &skill.name, query).into_iter().map(skill_suggestion);
    if trigger.char == '$' { return skills().take(60).collect(); }
    if trigger.char == '/' {
        let mut suggestions: Vec<Suggestion> = by_match(&command_list(sources.provider, sources.commands), |command| &command.name, query).into_iter().map(command_suggestion).collect();
        // En Codex las skills también se ofrecen aquí, como en su terminal.
        if sources.provider == Provider::Codex { suggestions.extend(skills()); }
        suggestions.truncate(60);
        return suggestions;
    }
    let agent_query = if starts_with_ignoring_case(query, "agent-") { &query[6..] } else { query };
    let agents = by_match(sources.agents, |agent| &agent.name, agent_query).into_iter().take(8).map(|agent| Suggestion {
        id: format!("a:{}", agent.name), kind: SuggestionKind::Agent, label: agent.name.clone(), detail: agent.description.clone(), insert: format!("@agent-{} ", agent.name), run: None });
    agents.chain(rank_paths(sources.files, query).into_iter().map(path_suggestion)).collect()
}

fn command_suggestion(command: &CommandInfo) -> Suggestion {
    let detail: Vec<&str> = [command.hint.as_str(), &command.description].into_iter().filter(|part| !part.is_empty()).collect();
    Suggestion { id: format!("c:{}", command.name), kind: SuggestionKind::Command, label: format!("/{}", command.name), detail: detail.join(" · "),
        insert: format!("/{} ", command.name), run: Some(command.hint.is_empty()) }
}

fn skill_suggestion(skill: &SkillInfo) -> Suggestion {
    Suggestion { id: format!("s:{}", skill.name), kind: SuggestionKind::Skill, label: format!("${}", skill.name), detail: skill.description.clone(), insert: format!("${} ", skill.name), run: None }
}

fn path_suggestion(RankedPath { path, folder }: RankedPath) -> Suggestion {
    let (base, slash) = (base_name(&path), if folder { "/" } else { "" });
    Suggestion {
        id: format!("{}:{path}", if folder { "d" } else { "f" }),
        kind: if folder { SuggestionKind::Folder } else { SuggestionKind::File },
        label: format!("{base}{slash}"),
        detail: path[..path.len() - base.len() - slash.len()].to_string(),
        insert: format!("@{path}{}", if folder { "" } else { " " }),
        run: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn files() -> Vec<String> {
        ["README.md", "package.json", "src/App.tsx", "src/components/ChatView.tsx", "src/components/chat/ModelMenu.tsx", "src/chatState.ts"].map(String::from).to_vec()
    }
    fn skill(name: &str, description: &str, path: &str) -> SkillInfo { SkillInfo { name: name.into(), description: description.into(), path: path.into() } }
    fn trigger(char: char, query: &str, start: usize, end: usize) -> Trigger { Trigger { char, query: query.into(), start, end } }
    fn draft(text: &str, caret: usize) -> Draft { Draft { text: text.into(), caret } }
    fn paths(files: &[String], query: &str) -> Vec<String> { rank_paths(files, query).into_iter().map(|entry| entry.path).collect() }
    fn sources(provider: Provider) -> SuggestionSources<'static> { SuggestionSources { provider, files: &[], agents: &[], commands: &[], skills: &[] } }
    fn labels(suggestions: &[Suggestion]) -> Vec<&str> { suggestions.iter().map(|suggestion| suggestion.label.as_str()).collect() }

    #[test]
    fn slash_only_opens_at_the_start_and_the_others_at_the_start_of_a_word() {
        assert_eq!(find_trigger("/com", 4, "@/"), Some(trigger('/', "com", 0, 4)));
        assert_eq!(find_trigger("hola /com", 9, "@/"), None, "una barra en mitad del texto no es un comando");
        assert_eq!(find_trigger("mira @src/co y dime", 12, "@/"), Some(trigger('@', "src/co", 5, 12)));
        assert_eq!(find_trigger("mira @src/coXX", 12, "@/"), Some(trigger('@', "src/co", 5, 14)), "sustituye la palabra entera");
        assert_eq!(find_trigger("correo a@b.com", 14, "@/"), None, "una arroba dentro de una palabra no abre nada");
        assert_eq!(find_trigger("usa $pdf", 8, "@/"), None, "el disparador respeta los caracteres habilitados");
        assert_eq!(find_trigger("usa $pd", 7, "@/$"), Some(trigger('$', "pd", 4, 7)));
        assert_eq!(find_trigger("hola ", 5, "@/$"), None);
        assert_eq!(find_trigger("año\u{a0}@ñu", 9, "@"), Some(trigger('@', "ñ", 6, 10)));
        assert_eq!(find_trigger("año\u{a0}@ñu", 8, "@"), Some(trigger('@', "", 6, 10)), "un cursor dentro de una letra no rompe nada");
        assert_eq!(find_trigger("/com", 99, "/"), Some(trigger('/', "com", 0, 4)));
    }

    #[test]
    fn the_plus_menu_keeps_the_draft() {
        assert_eq!(insert_trigger("", 0, '/'), draft("/", 1));
        assert_eq!(insert_trigger("hola", 2, '/'), draft("hola", 2));
        assert_eq!(insert_trigger("usa $pd", 7, '$'), draft("usa $pd", 7));
        assert_eq!(insert_trigger("usa ", 4, '$'), draft("usa $", 5));
        let next = insert_trigger("mira esto", 5, '@');
        let opened = find_trigger(&next.text, next.caret, "@/$").unwrap();
        assert_eq!(apply_suggestion(&next.text, &opened, "@README.md ").text, "mira @README.md esto");
        assert_eq!(insert_trigger("hola", 4, '@'), draft("hola @", 6));
    }

    #[test]
    fn claude_lists_its_real_skills_without_duplicates() {
        let skills = parse_claude_skills(&json!([
            { "name": "code-review", "description": "Revisa el código", "argumentHint": "", "builtin": true },
            { "name": "plugin:pdf", "description": "Lee PDF", "argumentHint": "<archivo>" },
            { "name": "plugin:pdf", "description": "duplicada" },
            { "name": "off", "enabled": false }, { "name": "private", "userInvocable": false }, { "name": "__internal" }, { "name": "con espacio" }, { "name": "/" }, null,
        ]));
        assert_eq!(skills, [skill("code-review", "Revisa el código", ""), skill("plugin:pdf", "Lee PDF", "")]);
        let choices = build_suggestions(&trigger('$', "pd", 4, 7), &SuggestionSources { skills: &skills, ..sources(Provider::Claude) });
        assert_eq!((choices[0].label.as_str(), choices[0].run), ("$plugin:pdf", None), "elegir una skill no envía ni ejecuta el mensaje");
        let opened = find_trigger("usa $pd aquí", 7, "@/$").unwrap();
        assert_eq!(apply_suggestion("usa $pd aquí", &opened, &choices[0].insert), draft("usa $plugin:pdf aquí", 16));
    }

    #[test]
    fn claude_translates_only_real_skill_citations() {
        let skills = [skill("pdf", "PDF", ""), skill("plugin:pdf", "PDF", ""), skill("docx", "Word", "")];
        assert_eq!(claude_skill_text("$pdf revisa este archivo", &skills), "/pdf revisa este archivo");
        assert_eq!(claude_skill_text("Utiliza $plugin:pdf,\ny $docx. Conserva $pdfx y $100.", &skills), "Utiliza /plugin:pdf ,\ny /docx . Conserva $pdfx y $100.");
        assert_eq!(claude_skill_text("usa $pdf y $pdf otra vez", &skills), "usa /pdf y /pdf otra vez");
        assert_eq!(claude_skill_text("usa $pdf: así, no $pdf:x", &skills), "usa /pdf : así, no $pdf:x");
        assert_eq!(mentioned_skills("$plugin:pdf y $pdf", &skills), [skills[0].clone(), skills[1].clone()]);
        assert_eq!(claude_skill_text("Sin skills: $pdf", &[]), "Sin skills: $pdf");
    }

    #[test]
    fn dollars_in_code_escaped_text_and_partial_names_are_not_citations() {
        let skills = [skill("pdf", "PDF", "/s/pdf/SKILL.md")];
        let value = "Ejemplo: `echo $pdf`\n```bash\necho $pdf\n```\n~~~sh\necho $pdf\n~~~\nUsa \\$pdf y a$pdf, después $pdf.";
        assert_eq!(mentioned_skills(value, &skills).len(), 1);
        assert_eq!(claude_skill_text(value, &skills), format!("{}/pdf .", &value[..value.len() - 5]));
        assert_eq!(mentioned_skills("`$pdf` ```\n$pdf\n```", &skills), []);
        assert_eq!(find_trigger("ejemplo `usa $pd", 15, "@/$"), None);
        assert_eq!(find_trigger("```sh\n$pd", 9, "@/$"), None);
        assert_eq!(find_trigger("usa \\$pd", 8, "@/$"), None);
        assert_eq!(mentioned_skills("~aprox~ $pdf", &skills).len(), 1, "una virgulilla suelta no abre código");
        assert_eq!(mentioned_skills("\\`$pdf` $pdf", &skills), [], "la segunda comilla sí lo abre");
    }

    #[test]
    fn shared_skills_appear_in_every_picker_and_do_not_become_native_attachments() {
        let native = [skill("panel", "Otra", "/native/SKILL.md")];
        let merged = [skill("trex:panel", "Revisar el panel", ""), skill("trex:forma", "Estilo", ""), native[0].clone()];
        let opened = find_trigger("$trex:pan", 9, "@/$").unwrap();
        for provider in [Provider::Codex, Provider::Claude, Provider::Antigravity, Provider::Trex] {
            let suggestions = build_suggestions(&opened, &SuggestionSources { skills: &merged, ..sources(provider) });
            assert_eq!(suggestions.iter().map(|suggestion| suggestion.insert.as_str()).collect::<Vec<_>>(), ["$trex:panel "]);
        }
        assert_eq!(mentioned_skills("$trex:panel", &native), []);
        assert_eq!(claude_skill_text("$trex:panel $panel", &native), "$trex:panel /panel");
    }

    #[test]
    fn choosing_a_suggestion_replaces_the_word() {
        let value = "revisa @src/co por favor";
        let opened = find_trigger(value, 14, "@/").unwrap();
        assert_eq!(apply_suggestion(value, &opened, "@src/components/ChatView.tsx "), draft("revisa @src/components/ChatView.tsx por favor", 36));
        assert_eq!(apply_suggestion("@sr", &find_trigger("@sr", 3, "@/").unwrap(), "@src/"), draft("@src/", 5), "una carpeta sigue abierta");
    }

    #[test]
    fn paths_rank_by_name_and_folders_open_with_a_trailing_slash() {
        let files = files();
        assert_eq!(folder_paths(&files), ["src/", "src/components/", "src/components/chat/"]);
        assert_eq!(paths(&files, ""), ["src/", "README.md", "package.json"]);
        assert_eq!(paths(&files, "chatview")[0], "src/components/ChatView.tsx");
        assert_eq!(paths(&files, "model")[0], "src/components/chat/ModelMenu.tsx");
        assert_eq!(paths(&files, "src/components/"), ["src/components/chat/", "src/components/ChatView.tsx"]);
        assert_eq!(paths(&files, "chtvw")[0], "src/components/ChatView.tsx", "coincidencia por letras sueltas");
        assert!(paths(&files, "zzz").is_empty());
        assert_eq!(path_score("src/App.tsx", "app"), Some(1000.0 - 11.0 * 0.4));
        assert_eq!((path_score("a", ""), path_score("src/App.tsx", "xyz")), (Some(0.0), None));
        let many: Vec<String> = (0..100).map(|index| format!("archivo{index}.txt")).collect();
        assert_eq!((paths(&many, "").len(), paths(&many, "archivo").len()), (40, 40));
        assert_eq!(paths(&many, "archivo")[..3], ["archivo0.txt", "archivo1.txt", "archivo2.txt"], "a igual parecido, por orden alfabético");
    }

    #[test]
    fn subagents_come_before_the_files() {
        let files = files();
        let agents = [AgentInfo { name: "Explore".into(), description: "Busca en el código".into() }, AgentInfo { name: "Plan".into(), description: "Planifica".into() }];
        let sources = SuggestionSources { files: &files, agents: &agents, ..sources(Provider::Claude) };
        let all = build_suggestions(&trigger('@', "", 0, 1), &sources);
        assert_eq!(all[..3].iter().map(|item| (item.kind, item.label.as_str())).collect::<Vec<_>>(),
            [(SuggestionKind::Agent, "Explore"), (SuggestionKind::Agent, "Plan"), (SuggestionKind::Folder, "src/")]);
        assert_eq!(all[0].insert, "@agent-Explore ");
        let typed = build_suggestions(&trigger('@', "agent-pla", 0, 10), &sources);
        assert_eq!(typed.iter().filter(|item| item.kind == SuggestionKind::Agent).map(|item| item.label.as_str()).collect::<Vec<_>>(), ["Plan"]);
        let file = &build_suggestions(&trigger('@', "appts", 0, 6), &SuggestionSources { agents: &[], provider: Provider::Codex, ..sources })[0];
        assert_eq!((file.kind, file.label.as_str(), file.detail.as_str(), file.insert.as_str()), (SuggestionKind::File, "App.tsx", "src/", "@src/App.tsx "));
        assert_eq!(serde_json::to_value(file).unwrap(), json!({ "id": "f:src/App.tsx", "kind": "file", "label": "App.tsx", "detail": "src/", "insert": "@src/App.tsx " }));
        assert_eq!(all[2].detail, "");
    }

    #[test]
    fn the_chat_commands_come_first_and_the_cli_ones_after() {
        let cli = parse_claude_commands(&json!([
            { "name": "compact", "description": "Free up context", "argumentHint": "<instructions>" },
            { "name": "/clear", "description": "Start a new session" },
            { "name": "context", "description": "Show current context usage", "argumentHint": "" },
            { "name": "color", "description": "Set the prompt bar color" },
            { "name": "__remote-workflow", "description": "internal" },
            { "name": "agents", "description": "(removed) Ask Claude" },
            { "name": "extra-usage", "description": "Renamed to /usage-credits" },
        ]));
        assert_eq!(cli.iter().map(|command| command.name.as_str()).collect::<Vec<_>>(), ["compact", "clear", "context"]);
        let list = build_suggestions(&trigger('/', "", 0, 1), &SuggestionSources { commands: &cli, ..sources(Provider::Claude) });
        assert_eq!(labels(&list), ["/clear", "/model", "/effort", "/fast", "/permissions", "/compact", "/context"]);
        assert_eq!((list[5].run, list[5].detail.as_str(), list[6].run), (Some(false), "<instructions> · Free up context", Some(true)), "con argumentos se inserta para escribirlos");
        let skills = [skill("review-agent", "Busca errores", "/s/review/SKILL.md")];
        let codex = build_suggestions(&trigger('/', "re", 0, 3), &SuggestionSources { skills: &skills, ..sources(Provider::Codex) });
        assert_eq!(codex.iter().map(|item| (item.kind, item.label.as_str())).collect::<Vec<_>>(), [(SuggestionKind::Command, "/review"), (SuggestionKind::Skill, "$review-agent")]);
    }

    #[test]
    fn commands_parse_at_the_start_and_synonyms_map_to_each_assistant() {
        let parsed = |value: &str| parse_command(value).map(|command| (command.name, command.args));
        assert_eq!(parsed("/review  solo el backend "), Some(("review".into(), "solo el backend".into())));
        assert_eq!(parsed("/compact"), Some(("compact".into(), String::new())));
        assert_eq!(parsed(" /plan\nuna\ncosa"), Some(("plan".into(), "una\ncosa".into())));
        assert_eq!([parsed("hola /compact"), parsed("/ruta/de/archivo"), parsed("/"), parsed("/ x")], [None, None, None, None], "una ruta no es un comando");
        assert_eq!(local_command(Provider::Claude, "new"), Some("clear"));
        assert_eq!(local_command(Provider::Codex, "clear"), Some("new"));
        assert_eq!(local_command(Provider::Codex, "approvals"), Some("permissions"));
        assert_eq!(local_command(Provider::Claude, "compact"), None, "Claude Code resuelve /compact por su cuenta");
        assert_eq!(local_command(Provider::Codex, "compact"), Some("compact"));
    }

    #[test]
    fn codex_skills_are_listed_once_and_disabled_ones_are_hidden() {
        let skills = parse_codex_skills(&json!([
            { "cwd": "/a", "skills": [{ "name": "pdf", "description": "PDF largo", "interface": { "shortDescription": "Lee PDF" }, "path": "/s/pdf/SKILL.md", "enabled": true },
                { "name": "off", "description": "x", "path": "/s/off", "enabled": false }] },
            { "cwd": "/b", "skills": [{ "name": "pdf", "description": "otra", "path": "/otra", "enabled": true }, { "name": "docx", "description": "Word", "path": "/s/docx", "enabled": true }] },
        ]));
        assert_eq!(skills, [skill("docx", "Word", "/s/docx"), skill("pdf", "Lee PDF", "/s/pdf/SKILL.md")]);
        assert_eq!(mentioned_skills("usa $pdf, y no $pdfx ni a$docx", &skills), [skills[1].clone()]);
    }

    #[test]
    fn claude_subagents_need_a_name() {
        let agents = parse_claude_agents(&json!([{ "name": "Explore", "description": "Busca" }, { "name": "" }, { "description": "x" }, 3]));
        assert_eq!(agents, [AgentInfo { name: "Explore".into(), description: "Busca".into() }]);
    }
}
