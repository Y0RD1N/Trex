# La ventana en Rust

`desktop/` es la ventana de Trex hecha con GPUI. Sustituye, vista a vista, a la de `src/` (web). Es solo una cara: no guarda
nada ni habla con los asistentes; todo se lo pide al servidor (`trex-server`), esté en este equipo o en otro.

## Las piezas

| Archivo | Qué es |
|---|---|
| `link.rs` | La conexión. Desde cualquier vista, `link::run(orden, argumentos, cx)` pide una de las órdenes de `COMMANDS` (`crates/trex-server/src/window.rs`, los mismos nombres y argumentos que en la app web) y `link::ask(método, parámetros, cx)` uno de los métodos de `trex-protocol`. Contestan por un `oneshot`; las novedades llegan por un canal (`News`). |
| `home.rs` | Lo que no es de un chat: proyectos, perfiles, ajustes y chats abiertos. Una `Entity<Home>` para toda la ventana. |
| `chat.rs` | Un chat visto desde fuera: aplica los cambios que cuenta el servidor (`Chat::hear`) y le pide cosas (`Chat::act`, `ask`, `run`). |
| `shell.rs` | La ventana: junta la barra lateral, la cabecera y lo que se mira, reparte lo que llega del servidor y atiende los atajos antes que cualquier campo. Desde fuera: `shell::settings(página, …)`, `shell::recover(proyecto, …)` y `shell::act(atajo, …)`. |
| `nav.rs` | En qué proyecto y chat se está (`Place`) y lo que se hace con ellos: ir, abrir, cerrar, renombrar, ordenar, añadir y quitar. Lo llaman la barra, la cabecera, la paleta y los atajos. |
| `shelf.rs` | Qué proyectos y chats se enseñan y en qué orden. No pinta nada. |
| `sidebar.rs`, `header.rs` | La barra lateral y la cabecera. Las dos se pueden esconder: asoman al acercar el puntero (`reveal.rs`). |
| `start.rs` | Lo que se ve sin un chat: el inicio del proyecto y la bienvenida. `framed` es el marco elegido en Ajustes › Ventana. |
| `palette.rs`, `launch.rs`, `recover.rs`, `notices.rs` | La paleta de comandos, el lanzador de proyectos, «Recuperar conversación» y los avisos. Una orden nueva de la paleta va en `palette::commands`. |
| `talk/` | El chat: `view.rs` lo junta, `thread.rs` es el hilo, `rows.rs` decide las filas, `items.rs`, `cards.rs` y `summary.rs` las pintan, `markdown.rs` y `diagram.rs` dan formato. `composer.rs` es donde se escribe, con sus menús (`menus.rs`), las sugerencias (`suggest.rs`), las preguntas (`question.rs`), el uso (`usage.rs`) y lo que espera encima (`waiting.rs`). `viewer.rs` es el visor de imágenes. |
| `talk/crew.rs`, `team.rs`, `seat.rs` | Los chats de varios agentes: lo que se sabe del grupo, su panel y el chat de uno de sus miembros. |
| `talk/child.rs`, `hello.rs` | Un subagente que lanzó el asistente por su cuenta, y el saludo de un chat vacío. |
| `talk/setup.rs`, `handoff.rs`, `stage.rs`, `tiers.rs` | «Planificar e implementar» y «Continuar con otro asistente», las tarjetas donde se elige cada agente y lo que se sugiere para cada función. |
| `talk/errands.rs`, `windows.rs` | Lo que va y viene entre proyectos, y las ventanas del equipo que ve un chat. |
| `talk/side.rs` | La barra derecha del chat. Cada pestaña es una vista propia: su caso en `Tab`, su nombre y su vista en `Side::page`. `tasks.rs` es el ejemplo. |
| `over.rs` | Lo que va por encima: avisos (`say`, `report`), confirmaciones (`confirm`), menús donde se pulsa (`menu`, `more`) o bajo un botón (`drops`) y ventanas grandes (`open`, `close`; `then` la cierra y hace algo después). |
| `settings/` | Ajustes. `mod.rs` es la ventana (secciones, buscador, barra de guardar), `pages.rs` qué páginas hay y qué se puede buscar, `draft.rs` lo que se está cambiando y `parts.rs` las piezas de las páginas. |
| `shortcuts.rs` | Los atajos del teclado: cuáles hay, cómo se escriben y cuál se pulsó. |
| `memo.rs` | Lo que recuerda esta ventana y no el servidor (lo que la app web guarda en `localStorage`). |
| `look.rs` | Los colores (`src/tokens.css`), las letras y los iconos. También se los manda a los móviles (`tell_phones`). |
| `ui.rs` | Medidas, botones, campos (`field`), selectores (`select`), interruptores, filas de menú y ayudas. |
| `files.rs` | Abrir, enseñar y guardar archivos. Los de otro equipo se traen o se mandan por partes (`bring`, `send`, `copy_to`). |
| `split.rs` | La ventana dividida: cómo se reparten los paneles de un proyecto y lo que se pinta alrededor. |
| `inbox.rs` | La bandeja de atención, la búsqueda en las conversaciones y los entregables. |
| `host.rs`, `tray.rs`, `chime.rs`, `updates.rs` | Lo del sistema: arrancar el servidor propio y que haya una sola ventana, la bandeja, el sonido de los avisos y las actualizaciones. |
| `voice.rs`, `voice/` | La voz: `whole(cx)` da la entidad con el estado, lo que oye, el dictado y la llamada. `call.rs` atiende lo que se pide de viva voz, `desk.rs` se lo pide a los servidores, `dictation.rs` es el dictado (el cuadro de texto lo usa en `talk/dictate.rs`), `indicator.rs` el micrófono de la cabecera y `orb.rs` la esfera, que es otra ventana. |
| `far.rs` | Las marcas `trex://clave/…` de lo que es de otro equipo. |
| `visit.rs` | Cada servidor de otro equipo: entrar por SSH (`crates/trex-ssh`), instalarlo si falta y volver a intentarlo si se corta. |
| `servers.rs`, `explore.rs`, `settings/servers.rs` | Lo que ve la persona de esos servidores: la lista, la ventana para añadir uno, elegir allí una carpeta y su página de Ajustes. |
| `terminal.rs`, `terminal/` | Una terminal del servidor. `Terminal::new(id, …)` llena el sitio que se le dé; `keys.rs` son las teclas y el ratón, `draw.rs` lo que se pinta y `boxes.rs` los marcos. |
| `console.rs` | La letra, el cursor y el historial de las terminales según los ajustes. |

La lógica que no pinta nada vive en `crates/trex-engine/src/chat/`: antes de escribir algo, se busca allí.

## Cómo se escribe

- **El diseño es el de la app web, sin cambios.** Las medidas salen de las hojas de estilo y se ponen con `u(píxeles)`: siguen al
  zoom de la interfaz. Los bordes de un píxel van en `px(1.)` (`border_1()`). `--sp-1` = 4, `--sp-2` = 8, `--sp-2-5` = 10, `--sp-3` = 12,
  `--sp-3-5` = 14, `--sp-4` = 16; `--fs-xs` = 11, `--fs-sm` = 12, `--fs-md` = 13; radios `--radius-sm` = 8, `md` = 12, `lg` = 16, `xl`/`card` = 18.
- Los colores se leen de `Look::of(cx)`, que se copia. Nunca un color suelto.
- **Una vista es una `Entity` con su `Render`.** Lo que lee de otra se pide con `cx.observe`; lo que quiere que haga otra se cuenta con
  `EventEmitter`. Nunca se lee una entidad mientras se está cambiando.
- Los fallos se enseñan siempre: junto a lo que falló o con `over::report`. Una respuesta del servidor no se tira.
- Lo que cambia ajustes va por `desk.settings {changes}`; el servidor avisa y `Home` se pone al día solo.
- Todo lo que se pulsa nace de `press`, `icon_button`, `button` u `option` (`ui.rs`): llevan nombre para los lectores de pantalla, foco
  con el teclado y puntero. Cada `id` es único en la ventana: dos iguales la cierran en depuración.
- La ayuda al pasar el ratón es `tip` (o `hint`, si no se pulsa): no sale con un menú abierto ni justo después de pulsar.
- Un icono hereda el color del texto que lo rodea; con `.text_color` se le da otro.
- `overflow_hidden` no recorta en redondo: el primer y el último hijo con fondo llevan su propio `rounded_t` o `rounded_b`.
- Nada de trabajo pesado al pintar: lo que cuesta se guarda (`Thread::used`, `Thread::formatted`) y se tira al cambiar.
- Lo que está en marcha usa `scratch` (diez dibujos por segundo), no `with_animation`, que repinta la ventana en cada fotograma.
- Textos en español, sin tecnicismos. Comentarios en español, solo donde el porqué no se ve.
- Los módulos de pruebas que hacen `use super::*` llevan antes `use core::prelude::v1::test;` (GPUI exporta otra `test`).

- Menús que salen de un botón: `Popover` con `Opener` y `floating` (ver `select`). Los que salen donde se pulsa: `over::menu`.
- Lo que no se ve no se pinta: una lista que puede ser larga va con `uniform_list` o `list`.
- Una tecla que ya usa un campo se intercepta con `capture_key_down` o `capture_action` y `cx.stop_propagation()`: las acciones van antes que las teclas.
- `role` y `aria_label` piden que el elemento tenga antes su `.id(..)`.
- `aria_selected` va siempre con `Role::Tab`, `ListItem`, `ListBoxOption` o `TreeItem`. En un botón, Windows deja de ofrecer cómo pulsarlo
  y los lectores de pantalla y el control por accesibilidad no pueden usarlo.
- Un clic de accesibilidad se da en el centro del elemento, como el del ratón: lo que tape un control se lleva su clic.

## Las terminales

Una terminal es un programa del equipo del servidor. Sale en `Home::chats` como un chat más: `Open::is_terminal()` la distingue (su
`provider` no dice nada) y `Open::mark()` es su icono. Se abre con `nav::create_terminal` y se cierra, se mueve y se renombra como un chat.

Lo que escribe no pasa por `News`: va de `link.rs` a su vista (`link::screen`), que se vuelve a enganchar sola en cada conexión nueva
(`link::turns`). La vista no decide el tamaño de la pantalla: pide el que le cabe y dibuja el que le llega, porque puede haber otra ventana
usándola. Al soltar la vista el programa sigue. Se prueba sin servidor con `link::Fake`. Copiar y pegar se comprueban así y no en vivo, que
cambiaría el portapapeles de la persona.

## Los servidores de otros equipos

Lo que llega de un servidor de fuera lleva delante `trex://clave/` en sus identificadores y sus rutas. Una vista no tiene que saber de
quién es lo que pinta: al pedir algo, `link` mira la marca, la quita y se lo manda a quien toca. Hay cuatro reglas:

- Para enseñar una ruta se usa `far::bare`. Para nombrar algo del mismo equipo que otra cosa, `far::beside(cerca, valor)`.
- Una petición que no nombra nada (buscar, saber qué hay en el equipo) va con `link::ask_near(cerca, …)`. Con `ask` iría a este.
- Los perfiles y los ajustes de un proyecto son los de su equipo: `home.agents_of(proyecto)`, `home.settings_of(id)`.
- Un archivo de allí no se abre con su ruta: antes se trae con `files::bring`. Lo que solo vale aquí (el explorador) no se enseña
  si `far::server_of(id).is_some()`.

Si se corta, lo último que se supo se sigue viendo y se vuelve a intentar cada vez más despacio, hasta una vez por minuto. Una
pregunta de `ssh` solo se enseña si la persona pidió entrar: nada abre una ventana por su cuenta.

## La voz

El micrófono, los altavoces y los modelos son siempre los del equipo de la ventana: los lleva `crates/trex-voice` en sus hilos, sin saber
de GPUI, y pide lo que necesita por el rasgo `Host` (`voice/host.rs`). Lo que no depende del micrófono (qué se le cuenta al modelo, las
herramientas de la llamada, los encargos, la memoria y cómo se mezcla lo dictado) está en `crates/trex-engine/src/voice/`. Cómo van los
chats lo resume cada servidor con la orden `voice_chats`.

Las DLL de sherpa-onnx se cargan cuando hacen falta: `build.rs` las enlaza con carga diferida y el motor las trae con los modelos, las
comprueba y las abre por su ruta. El instalador no las lleva. Cualquier programa que use `trex-voice` necesita ese `build.rs`.

Se prueba sin micrófono ni altavoces con `--features pruebas`: `TREX_VOZ=<carpeta>` oye las líneas que se añadan a `oye.txt` y apunta en
`sonado.txt` lo que sonaría, `TREX_VOZ_MODELOS=1` da los modelos por instalados y `TREX_VOZ_DESTINO=ws://127.0.0.1:…` es a quién se llama
en vez de a Google. `TREX_ESFERA=<carpeta>`, al pasar las pruebas, guarda los dibujos de la esfera. Sin `TREX_VOZ` esa compilación abriría el micrófono de verdad.

## Los chats de varios agentes

Una sala (planificador y ejecutor) y un equipo (un principal y sus subagentes) son un chat con `Chat::group`; lo que enseñan sale de
`Chat::crew()`. El panel es la pestaña «Equipo» de la barra derecha y todo lo que cambia va con `chat.request({"do": …})`, que el servidor
resuelve en `chats/actions.rs`. Abrir a un miembro no es abrir otro chat: `Wish::Member` pone encima un `Seat`, con su hilo y su compositor
sobre una copia de ese miembro (`Chat::of_member`) que se mantiene al día. «Enviar ahora» está en la cola también en un grupo; si no se
puede, `Crew::send_reason` dice por qué.

Los subagentes de cada chat salen debajo de él en la barra lateral. De los chats que no se están viendo solo se sabe lo que pinta la barra
(`Open::branches`: nombre, estado y de quién cuelga); lo que escriben llega al abrir el chat. Cuál se mira está en `Place::inside` y se cambia
con `nav::look` y `nav::leave`: uno de un equipo se ve en un `Seat` y uno que lanzó el asistente, en un `Child`, que solo se lee.

Para abrir los diálogos desde fuera: `talk::team::plan(proyecto, window, cx)` crea un grupo nuevo, `talk::setup::from_chat(chat, …)` convierte
un chat y `talk::handoff::open(chat, …)` lo pasa a otro asistente. Los tres guardan con una sola llamada (`chat.plan`; `chat.pack` y
`chat.handoff`) y van al resultado con `nav::expect`. Al convertir un chat se queda con su identificador y su sitio. El contexto lo entrega el
servidor una sola vez (`chats/carry.rs`), aunque la ventana se cierre.

Las preguntas, encargos y mensajes entre proyectos los reparte y contesta el servidor. `Errands` solo lee ese diario (cada 2 s, o cada 10 s si
la ventana no se está usando) para las pestañas «Peticiones» y «Encargos» de encima del compositor y para las tarjetas del hilo.

## Una página de Ajustes

Es una vista en su propio archivo (`settings/<tema>.rs`) que recibe `Entity<Draft>`, lo observa y se engancha en `settings::view`. Todo sale
de `parts.rs`: `surface`/`rows`/`block` son las superficies, `row`, `stacked`, `toggle`, `segments`, `stepper` y `folded` las filas, y `flag` y
`pick` las que leen y cambian un ajuste sin más. Lo que se cambia va al borrador (`draft.set`) y se guarda todo junto con «Guardar cambios»;
si algo no se puede guardar, `draft.fault(página, Some(por qué))`. Lo que se guarda por su cuenta (una conexión, la memoria) no pasa por el
borrador y avisa con `draft.busy`. Cada parte que encuentra el buscador va dentro de `spot("marca", …)`, con la marca de `pages.rs`.
Los valores de fábrica están en `draft::usual`.

## Varias personas a la vez

Todos compilan el mismo árbol. Cada una trabaja en sus archivos nuevos y toca los comunes solo para enganchar lo suyo, con el cambio
más corto posible y volviendo a leer el archivo antes. Si falla la compilación por un archivo de otra, se espera y se repite: no se arregla.
No se crean copias del repositorio ni ramas.

## Compilar y probar

Desde `desktop/`:

```sh
CARGO_BUILD_JOBS=8 cargo build --features pruebas
CARGO_BUILD_JOBS=8 cargo test --features pruebas
CARGO_BUILD_JOBS=8 cargo clippy --features pruebas --all-targets
```

Si se usa otra carpeta de compilación, `CARGO_TARGET_DIR` va con la ruta completa: con una relativa, la biblioteca de voz se descarga
fuera de sitio y el enlazado falla (`LNK1181 … sherpa-onnx-c-api.lib`).

Si se cambia el servidor, se compila aparte desde `crates/`: `CARGO_TARGET_DIR=D:/projects/trex/crates/target/motor CARGO_BUILD_JOBS=6 cargo build -p trex-server`.
Nunca en `crates/target/debug` ni en `src-tauri/target/debug`.

La versión final (`cargo build --release`) usa los datos de la app instalada. Para dejar probarla sin tocarlos se compila con otro identificador,
`TREX_APP_ID=com.trex.prueba cargo build --release`, y se pone en una carpeta con `trex-server` y `trex-agent` al lado.

La ventana se abre contra un servidor en marcha: `trex-desktop --data-dir <carpeta> [--chat <título>] [--focus no]`. Con la función
`pruebas` se deja manejar por su entrada (`GPUI_KIT_DRIVER=stdin`): `wait`, `find`, `click label:'…'`, `type`, `key`, `scroll`, `screenshot`.
