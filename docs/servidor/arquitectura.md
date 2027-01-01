# El servidor de Trex por dentro

Trex se divide en un **servidor** que hace el trabajo y **pantallas** que se conectan a él. El servidor
lanza los asistentes, lleva los chats, los permisos, la cola y las terminales, y sigue en marcha aunque
no haya ninguna pantalla abierta. Todo lo nuevo está en `crates/`, en Rust y sin ventana.

| Crate | Qué es |
|---|---|
| `trex-core` | El backend que antes vivía en `src-tauri`: Git, archivos, memoria, cola, terminales, procesos, vinculación de móviles. |
| `trex-engine` | El motor de los chats: habla con Claude, Codex y los demás, y lleva el estado de cada conversación. |
| `trex-protocol` | Lo que se dicen el servidor y quien lo maneja desde el mismo equipo. |
| `trex-ssh` | Entrar por SSH en el servidor de otro equipo, e instalarlo si falta. Lo usa la ventana en Rust. |
| `trex-tui` | La interfaz de terminal. Es un cliente más: cerrarla no para nada. |
| `trex-server` | El programa que se instala. Une los anteriores. |
| `trex-macros` | El atributo `#[command]`. |

La app de escritorio (`src-tauri`) usa `trex-core` por ruta y conserva solo lo que necesita una ventana:
voz, bandeja, portapapeles, material de la ventana y permisos del sistema.

## Las tres fronteras

**`Host`** (`trex-core/src/core.rs`) es lo que el núcleo necesita de quien lo aloja: dónde están las
carpetas y a quién se avisa. El escritorio lo cumple con Tauri y el servidor con sus propias carpetas.

**La tabla de comandos** (`trex-core/src/commands.rs`) es lo que se le puede pedir al núcleo. Una función
con `#[command]` se llama por su nombre con argumentos en JSON, desde la ventana (`invoke`), desde el
servidor o desde el motor. Los argumentos van en camelCase.

**`Backend`** (`trex-engine/src/backend.rs`) es lo que el motor necesita del resto: ejecutar un comando por
su nombre y lanzar procesos. Es la misma frontera que había entre React y Rust, y por eso el motor nuevo
se puede comparar paso a paso con el anterior.

## La ventana y el servidor de su PC

Con «Los chats siguen al cerrar trex» (`settings.localServer`, apagado por defecto), todos los chats, las salas y los
equipos viven en el servidor y la ventana los enseña. Los dos usan los datos del escritorio; el servidor solo tiene aparte
su socket, su registro y sus copias, en `<datos del escritorio>/server`.

| Pieza | Qué hace |
|---|---|
| `src-tauri/src/engine.rs` | Arranca `trex-server start --for-window`, mantiene la conexión y la retoma si se corta |
| `src/engine.ts`, `src/serverChat.ts` | Abren y siguen los chats, y aplican lo que cambia sobre lo que ya se veía |
| `src/hooks/useServerChat.ts` | Da a `ChatView` lo mismo que el motor en TypeScript |
| `src/hooks/useServerGroup.ts`, `useServerRoom.ts`, `useServerTeam.ts` | Lo mismo para una sala y un equipo, con el dibujo de siempre |
| `trex-server/src/window.rs` | Atiende a la ventana y hace el relevo cuando se va |
| `trex-server/src/relay.rs` | Le pide a ella lo que solo ella tiene mientras está |
| `trex-engine/src/chats/` | Los chats, qué cambió en cada uno (`mirror.rs`), los archivos que Git vio cambiar en cada respuesta (`observed.rs`) y lo que se les puede pedir (`actions.rs`) |

**El relevo.** Mientras la ventana está conectada, es ella quien escucha a los móviles y al navegador. Si su conexión
se corta, el servidor espera 1,5 segundos por si vuelve y abre los mismos puertos, con los mismos móviles vinculados
y los mismos accesos al navegador. Cuando vuelve, los suelta antes de contestarle.

**Quién decide.** Con la ventana delante, ella inicia los turnos que nadie escribió: despertar al chat por un mensaje
de otra sesión o entregarle una respuesta. Sin ella, el servidor. Hay cuatro cosas que son siempre del servidor, haya
ventana o no: coordinar una sala o un equipo, contestar lo que pregunta otro proyecto, crear imágenes y mantener a los
agentes de un grupo en el registro del proyecto. Dos encargados a la vez harían el trabajo dos veces.

**Salas y equipos** (`trex-engine/src/room`, `team`). Un grupo es una sesión que junta otras: cumple `ChatSession`
como un chat cualquiera y además `GroupSession` (`group.rs`), que dice quiénes son sus agentes, qué se guarda, qué se
ve y qué se le puede pedir. Los elementos de su hilo se llaman `<agente>::<id>`, y así se sabe a quién contestar.
Quien lee el estado con `ChatSession::read` tiene el candado del grupo puesto: dentro no se le pregunta nada más.

**Avisos al móvil** (`trex-core/src/push.rs`). Web Push con la clave de este equipo, cifrado de extremo a extremo. Los
manda quien está a cargo, y no salen si la persona tiene Trex delante en el PC o en ese móvil. Solo se admiten las
direcciones de los cuatro servicios conocidos: así un móvil vinculado no puede usarlo para llamar a la red de casa.
La ventana en Rust dice si está delante con `desk.front`, a todos los servidores con los que está conectada.

**Seguir un chat.** El primer envío lleva el chat entero y los siguientes solo lo que cambió. Cada seguimiento tiene
un número que no se repite, tampoco al recargar la ventana, y cada envío va contado: quien pide algo sabe qué envío
tiene que haber visto para ver su efecto.

**El orden.** Lo que pide la persona se ejecuta en el orden en que lo pidió: un mensaje no adelanta al cambio de
permisos que iba delante. Por eso `server_call` no es un comando de Tauri como los demás.

## La ventana en Rust y los demás servidores

La ventana nueva no lleva nada: arranca `trex-server start --desktop com.trex.app --own` y todo es del servidor. Con `--own` no hay
relevo: los móviles, el navegador y los turnos que nadie escribió son siempre suyos, esté la ventana o no.

En otro equipo entra con `ssh equipo trex-server bridge`, que une la entrada y la salida de SSH con el socket del servidor y lo arranca
si estaba parado. Por ahí va el mismo protocolo que aquí, así que ese equipo no abre ningún puerto. El servidor escribe una señal
(`BRIDGE`) antes de empezar: lo que salude antes el intérprete de la persona se ignora. Si el programa falta, la ventana manda el
paquete de su misma versión por la propia conexión y ejecuta `trex-server service install`. Los archivos cruzan en partes de 4 MB
(`read_file_part`, `attach_file_part`), y de vuelta solo se escribe en la carpeta de adjuntos.

## Las terminales de la ventana en Rust

En la app de hoy las terminales son de la ventana. En la nueva (`desktop/`) son del servidor, y siguen aunque se cierre o se corte la
conexión. El proceso lo lleva `trex-core/src/pty.rs`, como siempre; quiénes son, en qué orden y con qué nombre, `trex-engine/src/chats`, junto
a los chats y en el mismo `lastTabs` (`kind: "shell"`); y lo que escriben y quién las mira, `trex-server/src/terminals.rs`.

| Llamada | Qué hace |
|---|---|
| `terminal.new {project}` | Abre una y contesta con su id. Sale en `Home.chats` con `provider: "shell"`; una ventana que no lo conozca no la enseña |
| `terminal.follow {terminal, stream, cols, rows}` | Empieza a verla. Si no estaba en marcha, la arranca. `terminal.unfollow` deja de verla |
| `terminal.write {terminal, data}`, `terminal.resize {terminal, cols, rows}` | Teclear y cambiar el tamaño |
| `terminal.seen {terminal, stream, seen}` | Lo recibido ya está dibujado: puede venir más |
| `terminal.restart {terminal}` | La vuelve a arrancar. El historial empieza de cero |

Lo que escribe llega en avisos `terminal` (`Output`), en base64: un carácter puede venir partido entre dos. Cerrar, mover y renombrar son
`chat.close`, `chat.move` y `chat.act` con `title`. Solo se piden desde el mismo equipo o por SSH: ni el móvil ni la red llegan a ellas.

- **El historial.** Se guarda el último mega de cada una (`history.rs`). De lo que se tira queda la pantalla como estaba, para que lo que
  sigue se entienda. No se guarda en disco: al reiniciar el servidor, las terminales vuelven a arrancar vacías.
- **Una ventana lenta** no hace esperar a nadie. Tiene como mucho cuatro envíos sin dibujar; si se queda más atrás de lo que se guarda,
  recibe la pantalla como está (`fresh`).
- **Varias ventanas** ven lo mismo. El tamaño es el de la última que la usó, y solo esa contesta a lo que pregunta el programa.
- **Al terminar** se queda, con su código, hasta que alguien la cierra o la reinicia. Con una en marcha el servidor no se para por falta de uso.

## Cómo se comprueba el motor nuevo

El motor anterior (TypeScript, `src/hooks` y los módulos que usa) es la referencia. `scripts/motor/`
lo ejecuta sin ventana con un asistente simulado y guarda, para cada paso de un guion, qué comandos
pidió y en qué estado quedó el chat. Las pruebas de `trex-engine` repiten el guion con el motor de Rust y
tienen que obtener lo mismo. Los identificadores se comparan por orden de aparición y un campo `null`
cuenta igual que uno ausente.

## Cómo se comprueba el servidor

| Prueba | Qué cubre |
|---|---|
| `cargo test --manifest-path crates/Cargo.toml --workspace` | Todo lo anterior, con asistentes simulados (`trex-server/examples/asistente.rs`) |
| `cargo test -p trex-server --test ventana` | El relevo: la ventana se cierra a mitad de una respuesta, de una sala o de un equipo, el móvil sigue y la ventana lo encuentra al volver |
| `cargo test -p trex-server --test terminales` | Las terminales: el historial al volver, dos ventanas y una lenta, el código al terminar y el reinicio del servidor |
| `node --test scripts/server-room.test.mjs scripts/server-team.test.mjs` | Que una sala y un equipo se dibujan igual desde el servidor que desde la ventana, con los mismos guiones |
| `node --test scripts/server-chat.test.mjs` | Que la ventana reconstruye el chat a partir de los cambios. Comparte con Rust `trex-engine/tests/reference/mirror.json` |
| `scripts/server/check.sh <programa>` | Que un paquete arranca, contesta y se para. La integración continua lo pasa en Debian 11 y 13, en ARM64 y x64 |
| `node scripts/server.e2e.mjs` | Una Raspberry Pi de mentira con systemd y SSH: instalar, vincular, aprobar un permiso con SSH cerrado, apagón, actualizar y desinstalar |

Los paquetes se hacen con `node scripts/build-server.mjs --linux arm64` (o `x64`), desde cualquier equipo con
Podman o Docker. Antes prepara la página del móvil (`crates/trex-web`), que va dentro del programa. Se compilan en Debian 11 para que sirvan en cualquier Linux desde entonces.

## Reglas

- Entre dos esperas, el estado de un chat se cambia con su candado puesto; nunca se espera con él puesto.
- El estado del chat se escribe en JSON con los mismos nombres que en `src/chatState.ts`. Lo leen la
  interfaz actual y el móvil.
- El servidor nunca corre como root ni escucha en todas las redes. Quien está vinculado puede ejecutar
  órdenes con el usuario del servidor.
