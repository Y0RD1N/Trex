# El motor de los chats, sin ventana

Ejecuta el motor de TypeScript (`src/hooks/useClaudeChat.ts`, `useCodexChat.ts`, `useTrexChat.ts` y lo que usan) con un
asistente simulado que sigue un guion, y guarda qué comandos pide y en qué estado queda el chat. El motor de
Rust (`crates/trex-engine`) repite los mismos guiones y tiene que obtener lo mismo.

```sh
node scripts/motor/grabar.mjs [filtro]            # graba o actualiza `expected`
node --test scripts/motor-referencia.test.mjs     # lo grabado sigue siendo lo que hace TypeScript (va en `npm test`)
cd crates && cargo test -p trex-engine --test claude      # lo mismo, con Rust
CASO=permiso TRAZA=1 cargo test -p trex-engine --test claude -- --nocapture   # unos casos, con lo que hizo cada paso
```

La prueba de Rust de un asistente es una línea:

```rust
mod support;
#[test]
fn matches_the_reference() { support::run_all(Provider::Claude, |backend, options| ClaudeSession::new(Launcher::new(backend), options, support::events())); }
```

## Un caso

`crates/trex-engine/tests/reference/{claude,codex,trex}/<nombre>.json`. Se escribe todo menos `expected`.

| Campo | Qué es |
|---|---|
| `name`, `description` | El nombre del archivo y qué se comprueba. |
| `options` | `SessionOptions` con las que se abre el chat. |
| `backend` | Respuestas de Trex por comando: `{ "result": … }` o `{ "error": … }`, y `"delay": ms` si tarda. En una lista van en orden y la última se repite. |
| `assistant` | Respuestas automáticas del asistente por tipo de petición (`initialize`, `turn/start`…), igual que `backend`. `null` no contesta a ese tipo (dentro de una lista, a esa petición); `"assistant": false`, a ninguno. |
| `steps` | El guion. |
| `expected` | Por paso, solo lo que hubo: `calls`, `results` (lo que contestaron las acciones), `events` (arrancó o salió), `state` (los campos que cambiaron; de `items`, `{ "keep": 2, "then": […] }` conserva los dos primeros), `terminals` y `subagents` (enteros, si cambiaron). |

`defaults.json` tiene lo común a todos: reloj, opciones, comandos y un asistente que contesta a lo habitual.
Un caso cambia solo lo que nombra.

## Pasos

| Paso | Qué hace |
|---|---|
| `{ "show": true }` | Se ve el chat por primera vez: arranca. |
| `{ "line": {…} }`, `{ "lines": […] }`, `{ "raw": "…" }` | Una línea del asistente, varias, o una que no es JSON. |
| `{ "stderr": "…" }`, `{ "exit": 0 }` | Avisos y salida del proceso (`null`: lo cerraron). |
| `{ "reply": "initialize", "result": {…} }` (o `"error"`) | Contesta a la última petición de ese tipo. |
| `{ "do": "send", "text": "…", "images": [], "previews": [], "display": null }` | También `sendNow`, `steer`, `edit` (con `item`) y `enqueue` (con `delivery`). |
| `{ "do": "answer", "item": "…", "allowed": true, "remember": false, "choices": null }` | Responde a una tarjeta. En Codex su id es `<proceso>:<petición>`. |
| `{ "do": "setMode", "mode": "plan" }` | También `setModel`, `setEffort`, `setFast`, `configure` (con `options`), `notice` y `runCommand`. |
| `{ "do": "interrupt" }` | También `deliverQueued`, `start`, `reset`, `refreshSkills`, `recover` y `close`. |
| `{ "advance": 1500 }` | Pasa el tiempo y vencen los temporizadores. |

`"process": 1` dirige una línea a un proceso anterior (el primero es el 1). En los textos,
`${request:initialize}` es el id de la última petición de ese tipo; `${message:1}` y `${message:last}`, los de
los mensajes enviados, y `${session}`, la conversación que eligió Trex (`--session-id`).

En cada paso, los dos motores: avanzan el reloj 10 ms, hacen lo que dice, esperan a que no quede nada por hacer
y entonces el asistente contesta a lo pendiente, de una en una. Un proceso cerrado (`agent_kill`) termina igual.

## Salas y equipos

Un grupo (`tests/reference/{room,team}`) es su lógica de verdad con sesiones simuladas: `grupo.mjs` y `miembro.mjs`
aquí, `tests/support/group.rs` en Rust. Se graban con el mismo `grabar.mjs`. Lo común a los de cada tipo está en su
`defaults.json`, y un caso cambia solo lo que nombra, a cualquier profundidad (las listas, enteras).

```rust
#[test]
fn matches_the_reference() { support::group::run_all("room", RoomSession::new); }
```

| Campo | Qué es |
|---|---|
| `chat` | `sessionId`, `cwd`, proyecto, `title` y `settings`: con qué se abre la pestaña. |
| `saved` | Lo que guarda la pestaña (`agentRoom`, `agentTeam`). |
| `members` | Por miembro: `provider`, `state` (cómo empieza su estado; `reopened`, si se abre otra vez), `start: false` (no arranca al enseñarla), `extras` y `answers`. |
| `queues`, `handoffs` | Las colas (`t-<grupo>-<miembro>`) y las entregas ya guardadas. |
| `journal` | Solo en un equipo: su reparto como estaba (`epoch`, `phase`, `plan`, `tasks`), con las reglas de `trex-core/src/agent_team.rs` (`reparto.mjs` aquí, `tests/support/team.rs` en Rust). |
| `backend` | Como en los demás casos, pero las colas, las entregas y el reparto de un equipo ya funcionan solos. Con `delay` y sin `result`, contestan lo suyo más tarde. |

`answers` dice qué contesta cada método de un miembro: un valor, `{ "ok": … }` o `{ "error": … }`, con `"delay"` si
tarda, o una lista. Sin nada, todo sale bien. `send` y `sendNow` solo contestan `true` o `false`; con `true` el mensaje
entra en su hilo y ocupa el turno.

| Paso | Qué hace |
|---|---|
| `{ "member": "planner", "state": {…}, "items": […] }` | Cambia su estado; los elementos se añaden, o sustituyen al que tenga ese id. |
| `{ "member": "planner", "end": "completed" }` | Termina su turno (`failed`, `interrupted`). Se puede juntar con lo anterior. |
| `{ "member": "planner", "exit": 1 }`, `"running": true`, `"queue": {…}` | Se cae, vuelve a arrancar, o alguien cambió su cola desde fuera. |
| `{ "journal": { "plan": […], "tasks": […] } }` | Lo que hace el principal de un equipo con sus herramientas: publica un plan o delega tareas. `update` cambia tareas por su id; lo demás (`phase`), el reparto. |
| `{ "settings": {…} }`, `{ "rename": "…" }`, `{ "backend": {…} }` | Cambian los ajustes, el nombre del chat o lo que contesta Trex desde ahora. |
| `{ "do": "beforeSend", "text": "…" }` | Lo que escribe la persona, antes de tratarlo como en un chat cualquiera. |
| `{ "do": "request", "action": { "do": "resume" } }` | Una orden propia del grupo (`GroupSession::request`). |
| `{ "do": "sendQueued", "id": "planner::q1" }` | «Enviar ahora» en la cola. También `enqueue`, `remove`, `update`, `ackDirect`, `restoreDirect` y `reload`. |

Las demás acciones son las de un chat. En `expected`, además de `calls`, `results` y `events`: `members` (qué se pidió
a cada uno, en orden, con qué opciones se abrió), `said` (los avisos a la persona) y, de lo que se ve del grupo, solo lo
que cambió: `saved`, `state`, `queue`, `view` y `extras`. Lo propio de cada tipo de grupo en TypeScript está en `KINDS`.

`ventana.mjs` abre lo contrario: el gancho con el que la ventana muestra un grupo que vive en el servidor, con un servidor
de mentira. `scripts/server-room.test.mjs` y `scripts/server-team.test.mjs` repiten con él los casos de las salas y los equipos,
y comprueban que se dibujan igual y que cada botón pide lo mismo que aquí decide la ventana.

## Qué cuenta como igual

- Los identificadores generados se emparejan por orden de aparición; los que da el asistente son exactos.
- `null` es lo mismo que ausente y `3` que `3.0`. El orden de las claves solo cuenta dentro de los textos.
- `agent_spawn`, `agent_write` y `agent_kill` van en orden; el resto de comandos de un paso, no.
- La hora de «se restablece a las 14:30» no se compara: depende de la zona del equipo. El ejemplo de cómo adjuntar
  un archivo vale con la ruta de Windows o con la de Linux.
- Se admite un `agent_kill` repetido de un proceso ya cerrado: el motor de Rust remata el que terminó de lanzarse
  después de cerrar el chat, que en la ventana se quedaba vivo.
- Después de `close` solo se comparan los comandos y lo que contestan las acciones.

## Qué no cubre

- Las imágenes que genera Codex: la ventana las guarda fuera del estado.
- Leer la transcripción de un subagente, y leer, escribir o parar una terminal desde la interfaz.
- Lo que el chat guarda en el equipo (`localStorage`) y el puente con el móvil (`remote_*`).
- El tiempo real: las líneas llegan de una en una y el asistente contesta al momento.
- Una línea `null` en Claude: el motor de TypeScript falla con ella.

Los datos son inventados. No uses conversaciones reales.
