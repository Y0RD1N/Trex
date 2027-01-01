// El servidor de verdad en una Raspberry Pi de mentira: Debian con systemd y SSH dentro de un contenedor.
//
//   node scripts/server.e2e.mjs               lo compila, lo prueba y no deja nada
//   node scripts/server.e2e.mjs --no-build    prueba lo que ya está compilado
//   node scripts/server.e2e.mjs --keep        deja la máquina en marcha para mirarla
//
// Hace lo que haría una persona: copia el paquete por SSH, instala el servicio, activa las conexiones en la
// interfaz de terminal y vincula un móvil. Con SSH ya cerrado, el móvil abre un chat, aprueba un permiso y ve
// cómo termina. Después se va la luz y todo vuelve solo. Los asistentes son simulados: ni cuenta ni internet.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const { values: options } = parseArgs({ options: { "no-build": { type: "boolean" }, keep: { type: "boolean" }, jobs: { type: "string" } } });
const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const engine = ["podman", "docker"].find((name) => spawnSync(name, ["--version"]).status === 0);
if (!engine) throw new Error("Hace falta Podman o Docker.");
const MACHINE = "trex-server-e2e";
// Siempre la misma, como con WireGuard o con un router que no la cambia: Trex escucha en la que se elige.
const [NETWORK, ADDRESS] = ["10.77.0.0/24", "10.77.0.10"];
const TARGET = "x86_64-unknown-linux-gnu";
const PATIENCE = 30_000;
const folder = mkdtempSync(join(tmpdir(), "trex-e2e-"));
const [sshPort, phonePort] = [await freePort(), await freePort()];
const base = `http://127.0.0.1:${phonePort}`;

function run(command, args, { input, allowFailure = false } = {}) {
  const result = spawnSync(command, args, { cwd: root, input, encoding: "utf8", maxBuffer: 64 * 1024 * 1024, timeout: 1_800_000 });
  if (result.error) throw result.error;
  if (result.status !== 0 && !allowFailure) throw new Error(`${command} ${args.join(" ").slice(0, 300)}\nsalió con ${result.status}\n${result.stdout}\n${result.stderr}`);
  return allowFailure ? result : result.stdout;
}

/** Una orden con permisos de administración, desde fuera: no abre ninguna sesión de la persona. */
const admin = (command, extra) => run(engine, ["exec", "-i", MACHINE, "sh", "-ec", command], extra);

/** Lo que escribe la persona en su sesión SSH, que se cierra al terminar. */
const ssh = (command, extra) => run("ssh", ["-q", "-T", "-i", join(folder, "clave"), "-p", String(sshPort), "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no",
  "-o", `UserKnownHostsFile=${join(folder, "conocidos")}`, "pi@127.0.0.1", `bash -lc ${quote(command)}`], extra);

const quote = (text) => `'${text.replaceAll("'", `'\\''`)}'`;

async function freePort() {
  const server = createServer();
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const { port } = server.address();
  await new Promise((done) => server.close(done));
  return port;
}

async function until(what, check) {
  const end = Date.now() + PATIENCE;
  for (;;) {
    const answer = await check();
    if (answer) return answer;
    if (Date.now() > end) throw new Error(`No pasó: ${what}`);
    await sleep(150);
  }
}

/** La interfaz de terminal dentro de `tmux`, que hace de terminal: se le mandan teclas y se lee lo que pinta. */
const screen = {
  open: (columns, rows) => ssh(`tmux new-session -d -s trex -x ${columns} -y ${rows} trex-server`),
  keys: (...keys) => ssh(`tmux send-keys -t trex ${keys.map(quote).join(" ")}`),
  read: () => ssh("tmux capture-pane -p -t trex"),
  async shows(...texts) {
    let seen = "";
    try {
      return await until(texts.join(", "), () => { seen = this.read(); return texts.every((text) => seen.includes(text)) && seen; });
    } catch (error) { throw new Error(`${error.message}. En pantalla:\n${seen}`); }
  },
};

/** La app del móvil: guarda lo último que le mandaron y pide cosas. */
class Phone {
  sessions = []; catalog = null; detail = null; #requests = 0; #answers = new Map();

  static async pair(code) {
    const answer = await fetch(`${base}/api/pair`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ code, name: "iPhone de prueba" }) });
    const body = await answer.json();
    assert.ok(answer.ok, JSON.stringify(body));
    return body.token;
  }

  static async connect(token) {
    const phone = new Phone();
    phone.socket = new WebSocket(`${base.replace("http", "ws")}/api/ws`);
    await new Promise((done, fail) => { phone.socket.onopen = done; phone.socket.onerror = () => fail(new Error("El móvil no puede conectar.")); });
    phone.socket.onmessage = ({ data }) => phone.#received(JSON.parse(data));
    phone.#send({ type: "hello", token });
    await phone.until("el catálogo", () => phone.catalog);
    return phone;
  }

  #send(message) { this.socket.send(JSON.stringify(message)); }

  #received(message) {
    if (message.type === "denied") this.denied = message.error;
    if (message.type === "sessions") this.sessions = message.sessions;
    if (message.type === "catalog") this.catalog = message.catalog;
    if (message.type === "detail") this.detail = message.detail;
    if (message.type === "result") { this.#answers.get(message.req)?.(message); this.#answers.delete(message.req); }
  }

  until(what, ready) {
    return until(what, () => { assert.equal(this.denied, undefined); return ready(); })
      .catch((error) => { throw new Error(`${error.message}. El móvil ve: ${JSON.stringify({ sessions: this.sessions, detail: this.detail })}`); });
  }

  async #ask(message) {
    const req = ++this.#requests;
    const answer = new Promise((done) => this.#answers.set(req, done));
    this.#send({ ...message, req });
    const { ok, error, data } = await Promise.race([answer, sleep(PATIENCE).then(() => ({ ok: false, error: "sin respuesta" }))]);
    assert.ok(ok, `${JSON.stringify(message)}: ${error}`);
    return data;
  }

  request(action) { return this.#ask({ type: "request", action }); }
  command(session, action) { return this.#ask({ type: "command", session, action }); }

  async open(project, profile, text) {
    const { session, warning } = await this.request({ kind: "open", project, profile, text });
    assert.equal(warning, undefined);
    await this.watch(session);
    return session;
  }

  async watch(session) {
    this.detail = null;
    this.#send({ type: "watch", session });
    await this.until("el detalle del chat", () => this.detail?.id === session);
  }

  texts(kind) { return this.detail.items.filter((item) => item.kind === kind).map((item) => item.text); }
}

function build() {
  const jobs = options.jobs ? ["--jobs", options.jobs] : [];
  const built = spawnSync(process.execPath, ["scripts/build-server.mjs", "--linux", "x64", "--no-web", ...jobs], { cwd: root, stdio: "inherit" });
  if (built.status !== 0) process.exit(1);
  run(engine, ["run", "--rm", "--volume", `${root}:/trex:ro`, "--volume", `${join(root, "crates", "target", "package")}:/out`, "--volume", "trex-server-target:/target",
    "--volume", "trex-server-cargo:/usr/local/cargo/registry", "localhost/trex-server-build", "sh", "-ec",
    `cargo build --release --locked --manifest-path crates/Cargo.toml -p trex-server --example asistente --target ${TARGET} ${jobs.join(" ")}
     cp /target/${TARGET}/release/examples/asistente /out/asistente-linux-x64`]);
}

function clean() {
  run(engine, ["rm", "--force", MACHINE], { allowFailure: true });
  run(engine, ["network", "rm", MACHINE], { allowFailure: true });
}

function boot() {
  const recipe = join(root, "scripts", "server", "pi");
  run(engine, ["build", "--tag", "localhost/trex-prueba-pi", "--file", join(recipe, "Containerfile"), recipe]);
  clean();
  run(engine, ["network", "create", "--subnet", NETWORK, MACHINE]);
  run(engine, ["run", "--detach", "--name", MACHINE, ...(engine === "podman" ? ["--systemd=always"] : ["--privileged"]), "--network", MACHINE, "--ip", ADDRESS,
    "--publish", `127.0.0.1:${sshPort}:22`, "--publish", `127.0.0.1:${phonePort}:7340`, "localhost/trex-prueba-pi"]);
  run("ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-C", "prueba", "-f", join(folder, "clave")]);
  admin("install -d -m 700 -o pi -g pi /home/pi/.ssh && cat > /home/pi/.ssh/authorized_keys && chown pi:pi /home/pi/.ssh/authorized_keys && chmod 600 /home/pi/.ssh/authorized_keys",
    { input: readFileSync(join(folder, "clave.pub")) });
}

const step = (text) => console.log(`· ${text}`);

async function check() {
  await until("que arranque la máquina", () => ssh("true", { allowFailure: true }).status === 0);

  step("Se copia el paquete por SSH y se instala el servicio");
  const pack = (name) => readFileSync(join(root, "crates", "target", "package", name));
  ssh("mkdir -p ~/.local/bin ~/tienda && tar -xz -C ~/.local/bin", { input: pack("trex-server-linux-x64.tar.gz") });
  ssh("cat > ~/.local/bin/claude && chmod +x ~/.local/bin/claude && ln -s claude ~/.local/bin/codex", { input: pack("asistente-linux-x64") });
  console.log(ssh("trex-server service install").trimEnd());
  const status = () => JSON.parse(ssh("trex-server status --json"));
  const started = await until("que el servicio conteste", () => { const answer = ssh("trex-server status --json", { allowFailure: true }); return answer.status === 0 && JSON.parse(answer.stdout); });
  assert.equal(started.installed, true);
  assert.equal(ssh("systemctl --user is-active trex-server").trim(), "active");
  assert.equal(ssh('loginctl show-user "$USER" -p Linger').trim(), "Linger=yes");

  step("Se añade el proyecto y se activan las conexiones desde la interfaz de terminal");
  ssh("trex-server projects add ~/tienda");
  screen.open(100, 30);
  await screen.shows("Estado", "Conexiones", "Vincular");
  screen.keys("2");
  await screen.shows("Red local", "Activar las conexiones");
  screen.keys("Enter");
  await screen.shows("●");
  screen.keys("End");
  screen.keys("Enter");
  await screen.shows("Activadas en http://");
  screen.keys("3");
  await screen.shows("Crear un código");
  screen.keys("Enter");
  console.log(await screen.shows("Caduca en"));

  step("Se vincula el móvil y se cierra SSH");
  const { code } = JSON.parse(ssh("trex-server pair --json"));
  const token = await Phone.pair(code);
  screen.keys("4");
  await screen.shows("iPhone de prueba");
  screen.keys("q");
  await until("que se cierre la interfaz", () => ssh("tmux has-session -t trex", { allowFailure: true }).status !== 0);
  await until("que no quede nadie conectado", () => admin("loginctl list-sessions --no-legend | wc -l").trim() === "0");

  let phone = await Phone.connect(token);
  const project = phone.catalog.projects.find((entry) => entry.name === "tienda").id;
  assert.deepEqual(phone.catalog.profiles.map((profile) => profile.provider), ["claude", "codex"]);
  for (const profile of phone.catalog.profiles) {
    step(`Desde el móvil: un chat de ${profile.name} pide permiso, se aprueba y termina`);
    await phone.open(project, profile.id, "Pasa las pruebas, con permiso");
    await phone.until("que pida permiso", () => phone.detail.pending?.kind === "permission");
    await phone.command(phone.detail.id, { kind: "answer", item: phone.detail.pending.item, allowed: true });
    await phone.until("que termine", () => !phone.detail.running && phone.texts("text").includes("Las 112 pruebas pasan."));
  }

  step("Se va la luz mientras trabaja, y todo vuelve sin que nadie entre");
  const cut = await phone.open(project, "claude-default", "Esto tarda 600 segundos");
  await phone.until("que esté trabajando", () => phone.detail.running);
  await until("que se guarde", () => admin("cat /home/pi/.config/trex-server/config.json").includes('"working": true'));
  phone.socket.close();
  run(engine, ["kill", "--signal", "KILL", MACHINE]);
  run(engine, ["start", MACHINE]);
  phone = await until("que el móvil vuelva a entrar", () => Phone.connect(token).catch(() => null));
  assert.equal(phone.sessions.length, 3);
  await phone.watch(cut);
  await phone.until("el aviso de que se cortó", () => phone.texts("notice").some((text) => text.includes("se cerró mientras este chat trabajaba")));
  await phone.command(cut, { kind: "send", text: "¿Sigues ahí?", attachments: [] });
  await phone.until("que conteste", () => phone.texts("text").includes("Recibido: ¿Sigues ahí?"));

  step("Se actualiza como dice la guía, y el móvil vuelve a entrar");
  phone.socket.close();
  const before = status().pid;
  ssh("trex-server stop");
  ssh("tar -xz -C ~/.local/bin", { input: pack("trex-server-linux-x64.tar.gz") });
  ssh("trex-server service install");
  phone = await until("que el móvil vuelva a entrar", () => Phone.connect(token).catch(() => null));
  assert.notEqual(status().pid, before);
  assert.equal(phone.sessions.length, 3);

  step("Lo que ocupa y lo que cuenta");
  const { memory, sessions, version } = status();
  console.log(JSON.stringify({ version, memory, sessions }));
  console.log(ssh("trex-server logs -n 12").trimEnd());

  step("Se para y se desinstala; los datos se quedan");
  ssh("trex-server stop --now");
  await until("que pare", () => ssh("systemctl --user is-active trex-server", { allowFailure: true }).stdout.trim() === "inactive");
  assert.equal(admin("pgrep -u pi -f 'trex-server run|/claude|/codex' | wc -l", { allowFailure: true }).stdout.trim(), "0", "no queda nada en marcha");
  ssh("trex-server service uninstall");
  assert.equal(ssh("ls ~/.config/systemd/user/trex-server.service", { allowFailure: true }).status === 0, false);
  assert.ok(ssh("ls ~/.config/trex-server/config.json"));
}

try {
  if (!options["no-build"]) build();
  boot();
  await check();
  console.log("Todo bien.");
} catch (error) {
  console.error(run(engine, ["exec", MACHINE, "sh", "-c", "tail -n 40 /home/pi/.local/share/trex-server/server.log; journalctl --no-pager -n 40 _UID=1000"], { allowFailure: true }).stdout);
  throw error;
} finally {
  if (options.keep) console.log(`Sigue en marcha: ssh -i ${join(folder, "clave")} -p ${sshPort} pi@127.0.0.1`);
  else { clean(); rmSync(folder, { recursive: true, force: true }); }
}
process.exit(0);
