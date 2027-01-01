/**
 * El reparto guardado de un equipo, simulado con las reglas de `crates/trex-core/src/agent_team.rs`: qué tarea se puede
 * empezar, qué pasa con todas al parar y cuáles caen con la que falla. En Rust es `tests/support/team.rs`.
 */
const LOST = ["failed", "cancelled", "uncertain"];
const isActive = task => ["queued", "claimed", "running"].includes(task.status);
const isIssued = task => ["claimed", "running"].includes(task.status);

/** `saved`: cómo estaba al empezar el caso; sin nada, el equipo aún no se ha abierto nunca. */
export function createJournal(saved, clock) {
  let state = saved && { heartbeat: 0, plan: [], ...saved, tasks: [] }, writers = new Set(), signature = null, issued = 0;
  const now = () => clock.now();
  const add = (tasks = []) => {
    for (const task of tasks) state.tasks.push({ id: `task-${++issued}`, epoch: state.epoch, status: "queued", report: null, createdAt: now(), updatedAt: now(), ...task });
  };
  const close = (task, status, report) => Object.assign(task, { status, report, updatedAt: now() });
  const pause = () => {
    state.phase = "paused";
    for (const task of state.tasks.filter(isActive))
      close(task, task.status === "queued" ? "cancelled" : "uncertain", "Tarea detenida. Revisa el historial y los archivos; no se volverá a ejecutar automáticamente.");
  };
  /** De qué tareas depende otra. Un plan que no lo dice va en orden. */
  const needs = key => {
    const at = state.plan.findIndex(step => step.taskKey === key);
    return at < 0 ? [] : state.plan[at].dependsOn ?? (at ? [state.plan[at - 1].taskKey] : []);
  };
  const dropBlocked = () => {
    const lost = key => state.tasks.some(task => task.key === key && LOST.includes(task.status));
    for (let blocked; (blocked = state.tasks.filter(task => task.epoch === state.epoch && task.status === "queued" && needs(task.key).some(lost))).length;)
      for (const task of blocked) close(task, "cancelled", "No se ejecutó: una dependencia no terminó correctamente.");
  };
  const runnable = task => {
    const own = state.tasks.filter(other => other.epoch === state.epoch), working = own.filter(isIssued), step = state.plan.find(step => step.taskKey === task.key);
    if (working.length >= 4 || working.some(other => other.memberId === task.memberId)) return false;
    if (working.length && [task, ...working].some(other => writers.has(other.memberId))) return false;
    if (!step) return !working.length && !own.slice(0, own.indexOf(task)).some(isActive);
    return !(step.dependsOn === undefined && working.length) && needs(task.key).every(key => state.tasks.some(other => other.key === key && other.status === "completed"));
  };
  const check = ({ epoch }) => { if (state?.epoch !== epoch) throw "Esta generación del equipo ya no está activa."; };
  const live = args => {
    check(args);
    if (state.phase !== "running" || now() - state.heartbeat > 15000) throw "El equipo está pausado o desconectado. Revisa su estado antes de continuar.";
  };

  const commands = {
    open({ id, epoch, resume, members, coordinatorCanWrite }) {
      const next = JSON.stringify([members, coordinatorCanWrite]);
      if (state && next !== (signature ?? next)) throw "Los participantes y el proyecto de un equipo existente son inmutables.";
      if (!state) state = { id, epoch, phase: "running", tasks: [], plan: [] };
      else if (state.epoch !== epoch || state.phase !== "running") {
        if (!resume) throw "Este equipo requiere revisión y reanudación explícita.";
        pause();
        Object.assign(state, { epoch, phase: "running" });
      } else if (resume) throw "Para reanudar usa una generación nueva.";
      signature = next;
      writers = new Set(members.filter(member => member.canWrite).map(member => member.id));
      state.heartbeat = now();
    },
    snapshot() { if (!state) throw "No hay ningún reparto guardado."; },
    poll(args) { check(args); state.heartbeat = now(); },
    pause(args) { check(args); pause(); },
    claim(args) {
      live(args);
      dropBlocked();
      const task = state.tasks.find(task => task.epoch === state.epoch && task.status === "queued" && (!args.taskId || task.id === args.taskId) && runnable(task));
      if (task) Object.assign(task, { status: "claimed", updatedAt: now() });
    },
    finish({ taskId, status, report, usage, ...args }) {
      live(args);
      const task = state.tasks.find(task => task.id === taskId && task.epoch === state.epoch);
      if (!task) throw "La tarea no pertenece a este equipo.";
      if (!isIssued(task)) throw "La tarea ya no está pendiente.";
      if (status === "running" && task.status !== "claimed") throw "El envío de esta tarea ya se había iniciado.";
      close(task, status, report);
      if (usage) task.usage = usage;
      dropBlocked();
    },
  };
  if (state) add(saved.tasks);
  return {
    run(command, args) { commands[command](args); return state; },
    /** Lo que hacen las herramientas del principal u otra ventana: publicar el plan, delegar, cambiar una tarea o pausar. */
    change({ plan, tasks, update, ...fields }) {
      Object.assign(state, fields, plan && { plan });
      add(tasks);
      for (const { id, ...values } of update ?? []) Object.assign(state.tasks.find(task => task.id === id), values);
    },
  };
}
