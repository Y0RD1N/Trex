//! Lo que Ajustes cuenta de Blender y de HyperFrames: qué hay detectado, qué falta y qué se puede hacer. El trabajo lo hace
//! `trex-agent`; aquí solo se traduce su estado. De `src/blenderBridge.ts` y `src/hyperframesStatus.ts`.
use serde::{Deserialize, Deserializer};

/// Cómo está un programa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone { Loading, Idle, Ready, Attention, Missing }

/// El programa puede callar un dato o mandarlo vacío: las dos cosas son lo mismo.
fn some<'a, D: Deserializer<'a>, T: Deserialize<'a> + Default>(from: D) -> Result<T, D::Error> { Ok(Option::deserialize(from)?.unwrap_or_default()) }

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Blender { pub found: bool, #[serde(default)] pub version: Option<String> }

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Addon { pub installed: bool, pub enabled: bool, pub up_to_date: bool }

/// Un Blender abierto que responde.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct BlenderSession { pub version: Option<String>, pub file: Option<String>, pub dirty: bool, pub paused: bool }

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlenderBridge { pub blender: Blender, #[serde(default)] pub addon: Option<Addon>, #[serde(default, deserialize_with = "some")] pub sessions: Vec<BlenderSession> }

/// `install` es lo que dice el botón de instalar; no lo hay si no se detectó Blender.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeSummary { pub tone: Tone, pub label: &'static str, pub lines: Vec<String>, pub install: Option<&'static str>, pub uninstall: bool, pub open: bool }

impl BlenderSession {
    pub fn describe(&self) -> String {
        let file = self.file.as_deref().map_or("sin guardar", |path| path.split(['/', '\\']).rfind(|part| !part.is_empty()).unwrap_or(path));
        let mut parts = vec![format!("Blender {}", self.version.as_deref().unwrap_or_default()).trim().to_string(), file.to_string()];
        if self.dirty { parts.push("con cambios sin guardar".into()); }
        if self.paused { parts.push("en pausa".into()); }
        parts.join(" · ")
    }
}

pub fn describe_bridge(status: Option<&BlenderBridge>) -> BridgeSummary {
    let nothing = |tone, label, lines| BridgeSummary { tone, label, lines, install: None, uninstall: false, open: false };
    let Some(status) = status else { return nothing(Tone::Loading, "Comprobando…", Vec::new()) };
    if !status.blender.found { return nothing(Tone::Missing, "Blender no detectado", vec!["Instala Blender y vuelve a comprobar.".into()]); }
    let addon = status.addon.clone().unwrap_or_default();
    let (install, state) = match (addon.installed, addon.enabled, addon.up_to_date) {
        (false, ..) => ("Instalar el puente en mi Blender", "El puente no está instalado: Trex abre Blender con él cuando un agente lo necesita."),
        (_, false, _) => ("Actualizar el puente", "El puente está instalado pero desactivado en Blender (Preferencias → Add-ons → Trex Bridge)."),
        (.., false) => ("Actualizar el puente", "El puente instalado es de una versión anterior de Trex."),
        _ => ("Reinstalar el puente", "El puente está instalado: se activa solo en cada Blender que abras."),
    };
    let (tone, label, lines) = if status.sessions.is_empty() {
        let version = status.blender.version.as_deref().filter(|version| !version.is_empty());
        (Tone::Idle, "Listo para abrir", vec![version.map_or("Blender detectado.".into(), |version| format!("Blender {version} detectado.")), state.into()])
    } else { (Tone::Ready, "Conectado", status.sessions.iter().map(BlenderSession::describe).collect()) };
    BridgeSummary { tone, label, lines, install: Some(install), uninstall: addon.installed, open: true }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HyperframesSkills { pub current: u32, pub outdated: u32, pub missing: u32, pub core_missing: u32 }

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Hyperframes {
    pub found: bool,
    pub version: Option<String>,
    pub latest_version: Option<String>,
    pub update_available: Option<bool>,
    /// Lo obligatorio que falla: FFmpeg, Node, el navegador que dibuja…
    #[serde(deserialize_with = "some")]
    pub problems: Vec<String>,
    #[serde(deserialize_with = "some")]
    pub optional: Vec<String>,
    pub doctor_ran: Option<bool>,
    pub skills: Option<HyperframesSkills>,
}

/// `skills` es lo que dice el botón de las skills; no lo hay si no se puede.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HyperframesSummary { pub tone: Tone, pub label: &'static str, pub lines: Vec<String>, pub skills: Option<&'static str> }

fn plural(count: u32, one: &str, many: &str) -> String { format!("{count} {}", if count == 1 { one } else { many }) }

pub fn describe_hyperframes(status: Option<&Hyperframes>, project: bool) -> HyperframesSummary {
    let nothing = |tone, label, lines| HyperframesSummary { tone, label, lines, skills: None };
    if !project { return nothing(Tone::Idle, "Sin proyecto", vec!["Abre un proyecto para comprobar HyperFrames.".into()]); }
    let Some(status) = status else { return nothing(Tone::Loading, "Comprobando…", Vec::new()) };
    if !status.found { return nothing(Tone::Missing, "No detectado", vec!["Instala HyperFrames con «npm install -g hyperframes» y vuelve a comprobar. Trex no lo instala.".into()]); }
    let known = |version: &Option<String>| version.clone().filter(|version| !version.is_empty());
    let mut first = known(&status.version).map_or("HyperFrames detectado".into(), |version| format!("HyperFrames {version}"));
    if let (Some(true), Some(latest)) = (status.update_available, known(&status.latest_version)) { first += &format!(" · hay una versión nueva ({latest}); la actualizas tú con «hyperframes upgrade»"); }
    let mut lines = vec![first];
    if !status.problems.is_empty() {
        // «FFmpeg: Not found (apt install ffmpeg)» → «FFmpeg».
        let short = |problem: &String| Some(problem.split(':').next().unwrap_or_default().trim()).filter(|short| !short.is_empty()).unwrap_or(problem).to_string();
        let named: Vec<String> = status.problems.iter().take(4).map(short).collect();
        lines.push(format!("Falta o falla: {}{}. Los agentes lo verán con hyperframes_doctor.", named.join(", "), if status.problems.len() > 4 { "…" } else { "" }));
    } else if status.doctor_ran == Some(false) { lines.push("No se pudo ejecutar la comprobación del entorno (hyperframes doctor).".into()); }
    if !status.optional.is_empty() { lines.push(format!("{} (voz o música locales).", plural(status.optional.len() as u32, "extra opcional sin instalar", "extras opcionales sin instalar"))); }
    let mut button = "Instalar las skills";
    match &status.skills {
        None => lines.push("No se pudo comprobar el estado de las skills.".into()),
        Some(skills) => {
            lines.push(if skills.core_missing > 0 { "Faltan skills principales de HyperFrames para tus agentes: sin ellas los modelos no conocen sus reglas de composición.".into() }
                else if skills.outdated > 0 { format!("{}.", plural(skills.outdated, "skill desactualizada", "skills desactualizadas")) }
                else { format!("{}{}.", plural(skills.current, "skill al día", "skills al día"), if skills.missing > 0 { format!(" ({} más disponibles bajo demanda)", skills.missing) } else { String::new() }) });
            if skills.core_missing == 0 && skills.current > 0 { button = if skills.outdated > 0 { "Actualizar las skills" } else { "Reinstalar las skills" }; }
        }
    }
    let bad = !status.problems.is_empty();
    HyperframesSummary { tone: if bad { Tone::Attention } else { Tone::Ready }, label: if bad { "Revisar entorno" } else { "Listo" }, lines, skills: Some(button) }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    fn bridge(addon: Value, sessions: Value) -> BridgeSummary {
        describe_bridge(Some(&serde_json::from_value(json!({ "blender": { "found": true, "version": "5.2.2 LTS", "kind": "binary" }, "addon": addon, "sessions": sessions })).unwrap()))
    }

    #[test]
    fn without_blender_there_is_nothing_to_press() {
        let missing: BlenderBridge = serde_json::from_value(json!({ "blender": { "found": false }, "addon": null, "sessions": [] })).unwrap();
        for (summary, tone) in [(describe_bridge(None), Tone::Loading), (describe_bridge(Some(&missing)), Tone::Missing)] { assert_eq!((summary.tone, summary.open, summary.uninstall, summary.install), (tone, false, false, None)); }
        assert!(describe_bridge(Some(&missing)).lines[0].contains("Instala Blender"));
    }

    #[test]
    fn each_open_blender_is_told_apart() {
        let addon = json!({ "installed": true, "enabled": true, "upToDate": true });
        let open = bridge(addon, json!([{ "pid": 1, "version": "5.2.2 LTS", "file": "/home/ana/cafe.blend", "dirty": true, "paused": false }, { "pid": 2, "version": null, "file": null, "dirty": false, "paused": true }, { "pid": 3, "version": "4.2", "file": "C:\\obras\\sala.blend" }]));
        assert_eq!((open.tone, open.label), (Tone::Ready, "Conectado"));
        assert_eq!(open.lines, ["Blender 5.2.2 LTS · cafe.blend · con cambios sin guardar", "Blender · sin guardar · en pausa", "Blender 4.2 · sala.blend"]);
    }

    #[test]
    fn the_bridge_button_says_what_it_will_do() {
        let of = |addon: Value| { let summary = bridge(addon, json!([])); (summary.install.unwrap(), summary.uninstall, summary.open, summary.lines[1].clone()) };
        let on = |enabled: bool, fresh: bool| json!({ "installed": true, "enabled": enabled, "upToDate": fresh });
        for (addon, button, uninstall, said) in [
            (json!(null), "Instalar el puente en mi Blender", false, "Trex abre Blender con él"), (json!({ "installed": false, "enabled": false, "upToDate": false }), "Instalar el puente en mi Blender", false, "Trex abre"),
            (on(true, true), "Reinstalar el puente", true, "se activa solo"), (on(true, false), "Actualizar el puente", true, "versión anterior"), (on(false, true), "Actualizar el puente", true, "desactivado en Blender"),
        ] {
            let told = of(addon);
            assert_eq!((told.0, told.1, told.2), (button, uninstall, true));
            assert!(told.3.contains(said), "{}", told.3);
        }
    }

    fn frames(change: Value) -> HyperframesSummary {
        let mut status = json!({ "found": true, "version": "0.9.10", "latestVersion": "0.9.32", "updateAvailable": true, "problems": [], "optional": [], "doctorRan": true, "skills": { "location": "/x", "current": 4, "outdated": 0, "missing": 5, "coreMissing": 0 } });
        for (key, value) in change.as_object().unwrap() { if key == "skills" && value.is_object() { for (key, value) in value.as_object().unwrap() { status["skills"][key] = value.clone(); } } else { status[key] = value.clone(); } }
        describe_hyperframes(Some(&serde_json::from_value(status).unwrap()), true)
    }

    #[test]
    fn hyperframes_is_never_installed_by_trex() {
        assert_eq!((describe_hyperframes(None, false).tone, describe_hyperframes(None, true).tone), (Tone::Idle, Tone::Loading));
        let missing = describe_hyperframes(Some(&Hyperframes::default()), true);
        assert_eq!((missing.tone, missing.skills), (Tone::Missing, None));
        assert!(missing.lines[0].contains("Trex no lo instala"));
        assert_eq!(frames(json!({})).lines[0], "HyperFrames 0.9.10 · hay una versión nueva (0.9.32); la actualizas tú con «hyperframes upgrade»");
        assert_eq!(frames(json!({ "updateAvailable": null, "problems": null })).lines[0], "HyperFrames 0.9.10");
    }

    #[test]
    fn what_blocks_rendering_is_named_and_the_extras_are_counted() {
        let bad = frames(json!({ "problems": ["FFmpeg: Not found (apt install ffmpeg)", "Chrome: missing"], "optional": ["TTS (Kokoro): x", "BGM: y"] }));
        assert_eq!((bad.tone, bad.label), (Tone::Attention, "Revisar entorno"));
        assert!(bad.lines[1].starts_with("Falta o falla: FFmpeg, Chrome. ") && bad.lines[2].starts_with("2 extras opcionales sin instalar"));
        assert!(frames(json!({ "problems": ["A: 1", "B: 2", "C: 3", "D: 4", "E: 5"] })).lines[1].contains("A, B, C, D…"));
        assert!(frames(json!({ "doctorRan": false })).lines[1].contains("No se pudo ejecutar la comprobación"));
    }

    #[test]
    fn the_skills_button_says_what_it_will_do() {
        for (skills, button, said) in [
            (json!({}), "Reinstalar las skills", "4 skills al día (5 más disponibles bajo demanda)."), (json!({ "outdated": 1 }), "Actualizar las skills", "1 skill desactualizada."),
            (json!({ "coreMissing": 1, "current": 3 }), "Instalar las skills", "Faltan skills principales"), (json!({ "current": 0, "missing": 9 }), "Instalar las skills", "0 skills al día"), (json!(null), "Instalar las skills", "No se pudo comprobar"),
        ] {
            let told = frames(json!({ "skills": skills }));
            assert_eq!(told.skills, Some(button));
            assert!(told.lines[1].starts_with(said), "{:?}", told.lines);
        }
    }
}
