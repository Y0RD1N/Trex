//! El reparto guardado de un equipo, simulado con las reglas de `crates/trex-core/src/agent_team.rs`: qué tarea se puede
//! empezar, qué pasa con todas al parar y cuáles caen con la que falla. En JavaScript es `scripts/motor/reparto.mjs`.
use serde_json::{json, Value};

const STOPPED: &str = "Tarea detenida. Revisa el historial y los archivos; no se volverá a ejecutar automáticamente.";
const BLOCKED: &str = "No se ejecutó: una dependencia no terminó correctamente.";

/// `state` es `null` mientras el equipo no se haya abierto nunca.
#[derive(Default)]
pub struct Journal { state: Value, members: Value, writers: Vec<Value>, issued: usize }

fn all(value: &Value) -> impl Iterator<Item = &Value> { value.as_array().into_iter().flatten() }
fn tasks(state: &mut Value) -> &mut Vec<Value> { state["tasks"].as_array_mut().expect("tareas") }
fn is(task: &Value, statuses: &[&str]) -> bool { task["status"].as_str().is_some_and(|status| statuses.contains(&status)) }
fn is_active(task: &Value) -> bool { is(task, &["queued", "claimed", "running"]) }
fn is_issued(task: &Value) -> bool { is(task, &["claimed", "running"]) }

fn close(task: &mut Value, status: &str, report: Value, now: u64) {
    for (key, value) in [("status", json!(status)), ("report", report), ("updatedAt", json!(now))] { task[key] = value; }
}

impl Journal {
    /// `saved`: cómo estaba al empezar el caso.
    pub fn new(saved: &Value, now: u64) -> Self {
        let mut journal = Self::default();
        if saved.is_null() { return journal; }
        journal.state = json!({ "heartbeat": 0, "plan": [] });
        for (key, value) in saved.as_object().into_iter().flatten() { journal.state[key] = value.clone(); }
        journal.state["tasks"] = json!([]);
        journal.add(&saved["tasks"], now);
        journal
    }

    fn add(&mut self, added: &Value, now: u64) {
        for task in all(added) {
            self.issued += 1;
            let mut next = json!({ "id": format!("task-{}", self.issued), "epoch": self.state["epoch"], "status": "queued", "report": null, "createdAt": now, "updatedAt": now });
            for (key, value) in task.as_object().into_iter().flatten() { next[key] = value.clone(); }
            tasks(&mut self.state).push(next);
        }
    }

    /// Lo que hacen las herramientas del principal u otra ventana: publicar el plan, delegar, cambiar una tarea o pausar.
    pub fn change(&mut self, step: &Value, now: u64) {
        for (key, value) in step.as_object().into_iter().flatten().filter(|(key, _)| *key != "tasks" && *key != "update") { self.state[key] = value.clone(); }
        self.add(&step["tasks"], now);
        for change in all(&step["update"]) {
            let task = tasks(&mut self.state).iter_mut().find(|task| task["id"] == change["id"]).expect("tarea");
            for (key, value) in change.as_object().into_iter().flatten() { task[key] = value.clone(); }
        }
    }

    fn pause(&mut self, now: u64) {
        self.state["phase"] = json!("paused");
        for task in tasks(&mut self.state).iter_mut().filter(|task| is_active(task)) {
            let status = if task["status"] == "queued" { "cancelled" } else { "uncertain" };
            close(task, status, json!(STOPPED), now);
        }
    }

    /// De qué tareas depende otra. Un plan que no lo dice va en orden.
    fn needs(&self, key: &Value) -> Vec<Value> {
        let plan: Vec<&Value> = all(&self.state["plan"]).collect();
        let Some(at) = plan.iter().position(|step| step["taskKey"] == *key) else { return Vec::new() };
        match &plan[at]["dependsOn"] { Value::Array(keys) => keys.clone(), _ => at.checked_sub(1).map(|before| plan[before]["taskKey"].clone()).into_iter().collect() }
    }

    fn some(&self, key: &Value, statuses: &[&str]) -> bool { all(&self.state["tasks"]).any(|task| task["key"] == *key && is(task, statuses)) }

    fn drop_blocked(&mut self, now: u64) {
        loop {
            let lost = |task: &&Value| task["epoch"] == self.state["epoch"] && task["status"] == "queued"
                && self.needs(&task["key"]).iter().any(|key| self.some(key, &["failed", "cancelled", "uncertain"]));
            let blocked: Vec<Value> = all(&self.state["tasks"]).filter(lost).map(|task| task["id"].clone()).collect();
            if blocked.is_empty() { return; }
            for task in tasks(&mut self.state).iter_mut().filter(|task| blocked.contains(&task["id"])) { close(task, "cancelled", json!(BLOCKED), now); }
        }
    }

    fn runnable(&self, task: &Value) -> bool {
        let own: Vec<&Value> = all(&self.state["tasks"]).filter(|other| other["epoch"] == self.state["epoch"]).collect();
        let working: Vec<&Value> = own.iter().copied().filter(|other| is_issued(other)).collect();
        if working.len() >= 4 || working.iter().any(|other| other["memberId"] == task["memberId"]) { return false; }
        if !working.is_empty() && working.iter().copied().chain([task]).any(|other| self.writers.contains(&other["memberId"])) { return false; }
        let Some(step) = all(&self.state["plan"]).find(|step| step["taskKey"] == task["key"]) else {
            return working.is_empty() && !own.iter().take_while(|other| other["id"] != task["id"]).any(|other| is_active(other));
        };
        (step["dependsOn"].is_array() || working.is_empty()) && self.needs(&task["key"]).iter().all(|key| self.some(key, &["completed"]))
    }

    fn check(&self, args: &Value) -> Result<(), String> {
        if self.state.is_null() || self.state["epoch"] != args["epoch"] { Err("Esta generación del equipo ya no está activa.".into()) } else { Ok(()) }
    }

    fn live(&self, args: &Value, now: u64) -> Result<(), String> {
        self.check(args)?;
        let late = now.saturating_sub(self.state["heartbeat"].as_u64().unwrap_or_default()) > 15_000;
        if self.state["phase"] != "running" || late { Err("El equipo está pausado o desconectado. Revisa su estado antes de continuar.".into()) } else { Ok(()) }
    }

    fn open(&mut self, args: &Value, now: u64) -> Result<(), String> {
        let members = json!([args["members"], args["coordinatorCanWrite"]]);
        if self.state.is_null() {
            self.state = json!({ "id": args["id"], "epoch": args["epoch"], "phase": "running", "tasks": [], "plan": [] });
        } else if !self.members.is_null() && self.members != members {
            return Err("Los participantes y el proyecto de un equipo existente son inmutables.".into());
        } else if self.state["epoch"] != args["epoch"] || self.state["phase"] != "running" {
            if args["resume"] != true { return Err("Este equipo requiere revisión y reanudación explícita.".into()); }
            self.pause(now);
            (self.state["epoch"], self.state["phase"]) = (args["epoch"].clone(), json!("running"));
        } else if args["resume"] == true {
            return Err("Para reanudar usa una generación nueva.".into());
        }
        self.members = members;
        self.writers = all(&args["members"]).filter(|member| member["canWrite"] == true).map(|member| member["id"].clone()).collect();
        self.state["heartbeat"] = json!(now);
        Ok(())
    }

    fn claim(&mut self, args: &Value, now: u64) -> Result<(), String> {
        self.live(args, now)?;
        self.drop_blocked(now);
        let waits = |task: &&Value| task["epoch"] == self.state["epoch"] && task["status"] == "queued" && (args["taskId"].is_null() || task["id"] == args["taskId"]) && self.runnable(task);
        let claimed = all(&self.state["tasks"]).find(waits).map(|task| task["id"].clone());
        for task in tasks(&mut self.state).iter_mut().filter(|task| Some(&task["id"]) == claimed.as_ref()) { (task["status"], task["updatedAt"]) = (json!("claimed"), json!(now)); }
        Ok(())
    }

    fn finish(&mut self, args: &Value, now: u64) -> Result<(), String> {
        self.live(args, now)?;
        let epoch = self.state["epoch"].clone();
        let task = tasks(&mut self.state).iter_mut().find(|task| task["id"] == args["taskId"] && task["epoch"] == epoch).ok_or("La tarea no pertenece a este equipo.")?;
        if !is_issued(task) { return Err("La tarea ya no está pendiente.".into()); }
        if args["status"] == "running" && task["status"] != "claimed" { return Err("El envío de esta tarea ya se había iniciado.".into()); }
        close(task, args["status"].as_str().unwrap_or_default(), args["report"].clone(), now);
        if args["usage"].is_object() { task["usage"] = args["usage"].clone(); }
        self.drop_blocked(now);
        Ok(())
    }

    pub fn run(&mut self, command: &str, args: &Value, now: u64) -> Result<Value, String> {
        match command {
            "open" => self.open(args, now)?,
            "snapshot" => if self.state.is_null() { return Err("No hay ningún reparto guardado.".into()); },
            "poll" => { self.check(args)?; self.state["heartbeat"] = json!(now); }
            "pause" => { self.check(args)?; self.pause(now); }
            "claim" => self.claim(args, now)?,
            "finish" => self.finish(args, now)?,
            other => return Err(format!("El reparto no tiene «{other}».")),
        }
        Ok(self.state.clone())
    }
}
