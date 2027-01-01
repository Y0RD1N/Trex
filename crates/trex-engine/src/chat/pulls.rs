//! Las solicitudes de cambios de GitHub vinculadas a un chat: las que crea el agente y las que añade la persona.
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chat::{ChatItem, ToolStatus};
use crate::text::{script_regex, trim};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestRef { pub repo: String, pub number: u32 }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequest {
    pub number: u32, pub title: String, pub state: String, #[serde(default)] pub is_draft: bool,
    pub head_ref_name: String, pub base_ref_name: String,
    #[serde(default)] pub review_decision: Option<String>, #[serde(default)] pub merged_at: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checks { pub passing: u32, pub failing: u32, pub pending: u32 }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestSnapshot { #[serde(flatten)] pub pull: PullRequest, #[serde(default)] pub mergeable: Option<String>, pub checks: Checks }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchPullRequests { pub repo: String, pub pulls: Vec<PullRequest> }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkSource { Agent, Manual }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestLink {
    #[serde(flatten)] pub at: PullRequestRef, pub source: LinkSource,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub snapshot: Option<PullRequestSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub checked_at: Option<u64>,
}

impl PullRequestRef {
    pub fn new(repo: &str, number: u64) -> Option<Self> {
        let part = |part: &str| (1..=100).contains(&part.len()) && part != "." && part != ".." && part.bytes().all(|letter| letter.is_ascii_alphanumeric() || b"_.-".contains(&letter));
        let (owner, name) = repo.split_once('/')?;
        let number = u32::try_from(number).ok().filter(|number| (1..=0x7fff_ffff).contains(number))?;
        (part(owner) && part(name)).then(|| Self { repo: repo.into(), number })
    }

    pub fn parse(value: &str) -> Option<Self> {
        static ADDRESS: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?i)^https://github\.com/([^/?#]+/[^/?#]+)/pull/([1-9][0-9]*)(?:/(?:files|commits|checks|changes))?/?(?:[?#][^\s]*)?$"));
        let found = ADDRESS.captures(trim(value))?;
        Self::new(&found[1], found[2].parse().ok()?)
    }

    pub fn key(&self) -> String { format!("{}#{}", self.repo.to_lowercase(), self.number) }
    pub fn url(&self) -> String { format!("https://github.com/{}/pull/{}", self.repo, self.number) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullTone { Open, Draft, Merged, Closed }

impl PullRequest {
    pub fn standing(&self) -> (String, PullTone) {
        match self.state.as_str() {
            "MERGED" => (format!("Fusionada en {}", self.base_ref_name), PullTone::Merged),
            "CLOSED" => ("Cerrada sin fusionar".into(), PullTone::Closed),
            "OPEN" if self.is_draft => ("Borrador".into(), PullTone::Draft),
            "OPEN" => ("Abierta".into(), PullTone::Open),
            _ => ("Estado sin confirmar".into(), PullTone::Draft),
        }
    }
}

/// Lo que hizo el chat con las solicitudes: las que creó y la última herramienta que cambió alguna.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullRequestActivity { pub created: Vec<PullRequestRef>, pub updated: String }

/// Las órdenes `gh pr …` que ejecuta de verdad una línea de terminal (no las citadas ni las de prueba).
fn gh_pr_actions(command: &str) -> Vec<String> {
    static MENTIONED: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?i)(?-u:\b)gh(?:\.exe)?(?-u:\b)"));
    static WORDS: LazyLock<Regex> = LazyLock::new(|| script_regex(r#""(?:\\.|`.|[^"\\`])*"|'(?:''|[^'])*'|#[^\r\n]*|&&|\|\||[;|\r\n]|[^\s"';|]+"#));
    static PROGRAM: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?i)(?:^|[/\\])gh(?:\.exe)?$"));
    if !MENTIONED.is_match(command) { return Vec::new(); }
    let words: Vec<&str> = WORDS.find_iter(command).map(|word| word.as_str()).collect();
    words.split(|word| matches!(*word, "&&" | "||" | ";" | "|" | "\r" | "\n")).filter_map(|segment| {
        let segment = segment.strip_prefix(&["&"]).unwrap_or(segment);
        let [program, "pr", action, ..] = segment else { return None };
        let program = program.strip_prefix(['\'', '"']).unwrap_or(program);
        if !PROGRAM.is_match(program.strip_suffix(['\'', '"']).unwrap_or(program)) { return None; }
        (*action != "create" || !segment.contains(&"--dry-run")).then(|| action.to_string())
    }).collect()
}

pub fn pull_request_activity<'a>(items: impl IntoIterator<Item = &'a ChatItem>) -> PullRequestActivity {
    static TOOL: LazyLock<Regex> = LazyLock::new(|| script_regex(r"^(?:mcp__trex_apps__|mcp_trex_apps_|trex_apps[/:.])?github_pr_(create|merge)$"));
    static CREATED: LazyLock<Regex> = LazyLock::new(|| script_regex(r"(?m)^Pull request created: (https://[^\s]+)\s*$"));
    let mut found = PullRequestActivity::default();
    for tool in items.into_iter().filter_map(ChatItem::as_tool).filter(|tool| tool.status == ToolStatus::Done) {
        let Some(output) = tool.output.as_deref().filter(|output| !output.is_empty()) else { continue };
        let input = |name: &str| tool.input.get(name).and_then(Value::as_str);
        let raw = || Some(output).filter(|output| output.starts_with('{')).and_then(|output| serde_json::from_str::<Value>(output).ok());
        let pull = match TOOL.captures(&tool.name).map(|name| name[1].to_string()).as_deref() {
            Some("merge") => { found.updated = tool.id.clone(); continue; }
            Some(_) => {
                let raw = raw().unwrap_or_default();
                if raw["isError"] == true { continue; }
                let summary = CREATED.captures(output).map(|line| line[1].to_string());
                raw["structuredContent"]["url"].as_str().or(raw["url"].as_str()).or(summary.as_deref()).and_then(PullRequestRef::parse)
                    .filter(|pull| input("repository").is_some_and(|repo| repo.eq_ignore_ascii_case(&pull.repo)))
            }
            None if tool.name == "Bash" => {
                let actions = gh_pr_actions(input("command").unwrap_or_default());
                if actions.iter().any(|action| ["merge", "close", "reopen", "ready", "edit"].contains(&action.as_str())) { found.updated = tool.id.clone(); }
                if actions != ["create"] { continue; }
                let raw = raw().unwrap_or_default();
                if raw["isError"] == true || raw["success"] == false || raw["exitCode"].as_f64().is_some_and(|code| code != 0.) { continue; }
                let mut made: Vec<PullRequestRef> = Vec::new();
                for pull in raw["stdout"].as_str().unwrap_or(output).lines().filter_map(PullRequestRef::parse) {
                    if made.iter().all(|known| known.key() != pull.key()) { made.push(pull); }
                }
                if made.len() == 1 { made.pop() } else { None }
            }
            None => None,
        };
        let Some(pull) = pull else { continue };
        found.updated = tool.id.clone();
        match found.created.iter_mut().find(|known| known.key() == pull.key()) { Some(known) => *known = pull, None => found.created.push(pull) }
    }
    found
}

/// Añade vínculos sin repetirlos y se queda con el estado leído más tarde. Dice si cambió algo.
pub fn merge_pull_request_links(links: &mut Vec<PullRequestLink>, additions: impl IntoIterator<Item = PullRequestLink>) -> bool {
    let mut changed = false;
    for link in additions {
        let Some(before) = links.iter_mut().find(|known| known.at.key() == link.at.key()) else { links.push(link); changed = true; continue };
        let source = if before.source == LinkSource::Agent { before.source } else { link.source };
        let newer = link.snapshot.is_some() && link.checked_at > before.checked_at;
        if source == before.source && !newer { continue; }
        if newer { *before = link; }
        before.source = source;
        changed = true;
    }
    changed
}

/// Los vínculos guardados; lo que no se entienda se pasa por alto, y un estado a medias deja el vínculo sin estado.
pub fn read_pull_request_links(saved: &Value) -> Vec<PullRequestLink> {
    let mut links = Vec::new();
    merge_pull_request_links(&mut links, saved.as_array().into_iter().flatten().filter_map(|entry| {
        let at = PullRequestRef::new(entry["repo"].as_str()?, entry["number"].as_u64()?)?;
        let source = serde_json::from_value(entry["source"].clone()).ok()?;
        let snapshot = serde_json::from_value::<PullRequestSnapshot>(entry["snapshot"].clone()).ok().filter(|snapshot| snapshot.pull.number == at.number);
        let (snapshot, checked_at) = snapshot.zip(entry["checkedAt"].as_u64()).unzip();
        Some(PullRequestLink { at, source, snapshot, checked_at })
    }));
    links
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::ToolItem;
    use serde_json::json;

    const URL: &str = "https://github.com/Owner/Trex/pull/42";
    fn at() -> PullRequestRef { PullRequestRef { repo: "Owner/Trex".into(), number: 42 } }
    fn tool(name: &str, input: Value, output: &str, status: ToolStatus) -> ChatItem {
        ChatItem::Tool(ToolItem { id: "tool-1".into(), name: name.into(), input: input.as_object().cloned().unwrap(), status, output: Some(output.into()),
            patch: None, change_stats: None, artifacts: None, a11y_events: None, at: None })
    }
    fn created(name: &str, input: Value, output: &str) -> Vec<PullRequestRef> { pull_request_activity(&[tool(name, input, output, ToolStatus::Done)]).created }
    fn snapshot() -> PullRequestSnapshot {
        serde_json::from_value(json!({ "title": "Actualizar el panel", "number": 42, "state": "OPEN", "isDraft": false, "headRefName": "fix", "baseRefName": "main",
            "mergedAt": null, "reviewDecision": "REVIEW_REQUIRED", "mergeable": "MERGEABLE", "checks": { "passing": 2, "failing": 0, "pending": 1 } })).unwrap()
    }

    #[test]
    fn a_pull_request_the_agent_creates_is_linked_by_repository_and_number() {
        let input = || json!({ "repository": "owner/trex" });
        let line = format!("Pull request created: {URL}");
        for (name, output) in [("mcp__trex_apps__github_pr_create", line.clone()), ("trex_apps/github_pr_create", json!({ "url": URL }).to_string()),
            ("github_pr_create", json!({ "structuredContent": { "url": URL }, "isError": false }).to_string())] {
            assert_eq!(pull_request_activity(&[tool(name, input(), &output, ToolStatus::Done)]), PullRequestActivity { created: vec![at()], updated: "tool-1".into() }, "{name}");
        }
        assert!(created("mcp__other__github_pr_create", input(), &line).is_empty());
        assert!(created("github_pr_create", json!({ "repository": "other/trex" }), &line).is_empty());
        assert!(created("github_pr_create", input(), &format!("Check GitHub before retrying: {URL}")).is_empty());
        for status in [ToolStatus::Error, ToolStatus::Running] { assert!(pull_request_activity(&[tool("github_pr_create", input(), &line, status)]).created.is_empty()); }
    }

    #[test]
    fn only_a_real_gh_command_creates_a_link() {
        for command in ["gh pr create --title 'Fix it'", "git push && gh pr create --body \"Two; changes\"", "& \"X:\\Tools\\GitHub CLI\\gh.exe\" pr create"] {
            assert_eq!(created("Bash", json!({ "command": command }), &format!("\n{URL}\r\n")), [at()], "{command}");
        }
        assert_eq!(created("Bash", json!({ "command": "gh pr create" }), &json!({ "exitCode": 0, "success": true, "stdout": format!("{URL}\n") }).to_string()), [at()]);
        for command in ["gh pr view", "echo \"gh pr create\"", "echo # ; gh pr create", "gh pr create --dry-run", "gh pr create && gh pr view"] {
            assert!(created("Bash", json!({ "command": command }), URL).is_empty(), "{command}");
        }
        assert!(created("Bash", json!({ "command": "gh pr create" }), &json!({ "exitCode": 1, "stdout": URL }).to_string()).is_empty());
        assert_eq!(pull_request_activity(&[tool("Bash", json!({ "command": "gh pr merge 42" }), "queued", ToolStatus::Done)]), PullRequestActivity { created: vec![], updated: "tool-1".into() });
    }

    #[test]
    fn links_keep_the_latest_state_and_survive_being_saved() {
        let mut merged = snapshot();
        merged.pull.state = "MERGED".into();
        let mut links = vec![PullRequestLink { at: at(), source: LinkSource::Manual, snapshot: Some(merged), checked_at: Some(3) }];
        let seen = PullRequestLink { at: PullRequestRef { repo: "owner/trex".into(), number: 42 }, source: LinkSource::Agent, snapshot: Some(snapshot()), checked_at: Some(1) };
        assert!(merge_pull_request_links(&mut links, [seen]));
        assert_eq!((links.len(), links[0].source, links[0].snapshot.as_ref().unwrap().pull.state.as_str()), (1, LinkSource::Agent, "MERGED"));
        assert_eq!(read_pull_request_links(&serde_json::to_value(&links).unwrap()), links);
        assert!(!merge_pull_request_links(&mut links, [PullRequestLink { at: at(), source: LinkSource::Manual, snapshot: None, checked_at: None }]));
        assert_eq!(read_pull_request_links(&json!([{ "repo": "a/b", "number": 1, "source": "manual", "snapshot": { "number": 1 } }, { "repo": "x" }, 7])).len(), 1);
    }

    #[test]
    fn an_address_typed_by_hand_has_to_be_of_github() {
        assert_eq!(PullRequestRef::parse(&format!(" {URL}/files#diff-123 ")), Some(at()));
        for address in ["https://github.com.evil.test/owner/repo/pull/42", "https://github.com@evil.test/owner/repo/pull/42", "https://github.com/../repo/pull/42",
            "https://github.com/owner/repo/issues/42", "https://github.com/owner/repo/pull/0"] { assert_eq!(PullRequestRef::parse(address), None, "{address}"); }
        let mut pull = snapshot().pull;
        assert_eq!(pull.standing(), ("Abierta".into(), PullTone::Open));
        pull.is_draft = true;
        assert_eq!(pull.standing().0, "Borrador");
        pull.state = "CLOSED".into();
        assert_eq!(pull.standing().0, "Cerrada sin fusionar");
        (pull.state, pull.base_ref_name) = ("MERGED".into(), "release".into());
        assert_eq!(pull.standing().0, "Fusionada en release");
    }
}
