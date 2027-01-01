# El servidor de Trex: Raspberry Pi, Windows y macOS

`trex-server` es Trex sin ventana. Lo pones en marcha una vez, en una Raspberry Pi o en tu propio PC, y desde
entonces abres y diriges los chats desde el móvil. Siguen trabajando aunque cierres la terminal o la app de
escritorio, o aunque no haya nadie conectado.

> **En pruebas.** Lleva los chats de Claude Code, Codex, Antigravity y Trex CLI, las salas, los equipos, las
> imágenes y el navegador de pruebas. La app de escritorio instalada usa el de su propio PC; la ventana nueva, en
> Rust, entra también en los de otros equipos, como la Raspberry Pi, y será la que se instale más adelante.

- **Solo quieres que tus chats sigan al cerrar Trex en este PC**: lee «En tu PC, junto con la app» y olvida el resto.
- **Quieres un equipo aparte, sin ventana**: sigue desde «Qué hace falta».

## En tu PC, junto con la app

En Trex, abre **Ajustes → General → Inicio y cierre**, activa **«Los chats siguen al cerrar trex»** y guarda.
Nace apagado. No hay que instalar nada ni usar la terminal: la app arranca el servidor cuando lo necesita.

- **Mientras Trex está abierto** todo es como siempre: la app enseña los chats y atiende al móvil y al navegador.
- **Si lo cierras, o falla**, los chats siguen trabajando, también las salas y los equipos. El móvil vuelve a
  conectar solo, en uno o dos segundos y sin vincularse otra vez, y puedes seguir desde él.
- **Lo que un chat encarga a otro proyecto**, las imágenes que crea y sus pruebas en el navegador también siguen. Si
  una imagen necesita tu permiso, te lo pide en el móvil.
- **Al volver a abrirlo** encuentras los chats donde estén, con lo que hiciste desde el móvil.
- **Si no queda nada que hacer**, el servidor se cierra a los cinco minutos. Con las conexiones del móvil activadas
  se queda esperando.

Los chats que ya tenías abiertos al activarlo pasan al servidor la próxima vez que abras Trex. Si lo apagas, los que
están en él siguen ahí hasta que cierres Trex, y el servidor se va con él.

Si usas el móvil, **la primera vez cierra Trex estando delante del PC**: Windows puede preguntar si permite que
`trex-server` use la red, porque para él es un programa distinto de Trex. Hasta que lo aceptes, el móvil no entra con
Trex cerrado.

Lo que todavía no sigue con Trex cerrado:

- Las terminales que abres tú y las llamadas de voz: son de la ventana.
- Lo que el navegador de pruebas tuviera abierto: el chat puede volver a abrirlo.
- Un equipo o una sala cuyo servidor también se cierra, por ejemplo al apagar el PC, vuelve en pausa: nada se repite
  hasta que lo revisas.
- Con el PC apagado o suspendido no trabaja nadie.

Si ya tenías `trex-server` por su cuenta en este mismo PC, páralo antes con `trex-server stop`: con esta opción hay
un solo servidor, el de la app, con sus proyectos y sus móviles vinculados. Las órdenes de más abajo sirven igual.

## Qué hace falta

- **Raspberry Pi y Linux**: 64 bits con systemd, publicado desde 2021 (Debian 11 o posterior). Raspberry Pi OS
  de **64 bits** sirve; el de 32 bits no. Para saberlo: `uname -m` tiene que decir `aarch64`.
- **Windows** 10 o 11 de 64 bits. No hace falta ser administrador.
- **macOS** 11 o posterior con Apple Silicon. Compila, pero todavía no se ha probado en un Mac.
- Claude Code, Codex o los dos, instalados y con la sesión iniciada en ese mismo usuario. Antigravity también vale si
  está instalado. Trex CLI guarda sus claves en el llavero del sistema, que un Linux sin escritorio no suele tener:
  ahí todavía no funciona.
- Que el móvil llegue al equipo: la misma red de casa, WireGuard o Tailscale.

| | Raspberry Pi y Linux | Windows | macOS |
|---|---|---|---|
| Viene con la app de escritorio | Con el RPM de Fedora | Sí | Sí |
| También suelto, sin la app | Sí | Sí | Sí |
| Cuándo arranca solo | Con el equipo | Al iniciar sesión | Al iniciar sesión |
| Si cierras la sesión del sistema | Sigue | Se para | Se para |

Aunque venga con la app, no se pone en marcha hasta que tú lo activas.

## Conectar tu PC a una Raspberry Pi

> Está en la ventana nueva de Trex, la hecha en Rust, que todavía no es la que se instala.

Si ya entras en ese equipo con `ssh`, no tienes que copiar ni instalar nada a mano:

1. En Trex, abre **Ajustes → Servidores → Añadir servidor** y escribe lo mismo que pondrías detrás de `ssh`, por
   ejemplo `pi@raspberrypi.local`.
2. La primera vez, Trex te enseña la huella del equipo para que confirmes que es el tuyo, y te pide la contraseña.
   No la guarda.
3. Si le falta el servidor, lo dice y te ofrece **Instalar**. Va a la carpeta de tu usuario, sin permisos de
   administrador, y arranca con el equipo.
4. Acepta **Entrar sin contraseña** para que Trex vuelva a conectar solo. Si dices que no, te la pedirá cada vez que
   entre.

El equipo sale en la barra lateral, debajo de tus proyectos, con los suyos. Con **+** eliges una carpeta de allí. Sus
chats, terminales, archivos y Git se usan como los de este PC, y lo que adjuntas se copia al otro equipo, hasta 100 MB
por archivo.

- **Si cierras Trex o se corta la red**, los chats siguen trabajando allí. La ventana lo avisa, conserva lo que estabas
  escribiendo y vuelve a entrar sola. Lo que intentes enviar mientras tanto no sale: envíalo otra vez al volver.
- **No se abre ningún puerto nuevo**: todo va por SSH. El código y el QR de «Vincular el móvil» son solo para el móvil.
- **Los asistentes y sus cuentas son los de ese equipo.** Claude y Codex tienen que tener allí la sesión iniciada.
- **En el menú ⋯** del servidor puedes ponerlo al día, renombrarlo o quitarlo. Quitarlo de Trex no para nada en el
  otro equipo.

Para hacerlo a mano, o para usar solo el móvil, sigue con el apartado siguiente.

## Instalar en una Raspberry Pi o en Linux

Copia el paquete al equipo y entra por SSH con tu usuario de siempre, no con root:

```bash
scp trex-server-linux-arm64.tar.gz usuario@raspberry:
ssh usuario@raspberry
```

Ya dentro:

```bash
mkdir -p ~/.local/bin && tar -xzf trex-server-linux-arm64.tar.gz -C ~/.local/bin
~/.local/bin/trex-server service install
~/.local/bin/trex-server
```

La segunda orden lo pone en marcha y hace que arranque con el equipo. La tercera abre la interfaz.

- Si la segunda te pide `sudo loginctl enable-linger tu-usuario`, escríbela tal cual: es el permiso para
  que siga en marcha cuando cierras la sesión.
- `trex-server` a secas funciona al volver a entrar por SSH, cuando la terminal ya conoce `~/.local/bin`.
- El servicio recuerda dónde están `claude` y `codex` en el momento de instalarlo. Si luego los cambias de
  sitio, por ejemplo con otra versión de Node, para el servidor con `trex-server stop` y repite
  `trex-server service install`.

## Instalar en Windows

El instalador de Trex ya lo trae, en la misma carpeta que la app. Abre PowerShell y ponlo en marcha:

```powershell
cd "$env:LOCALAPPDATA\trex"
.\trex-server.exe service install
.\trex-server.exe
```

La segunda línea lo pone en marcha y hace que arranque al iniciar sesión, sin ventana. La tercera abre la
interfaz. Si solo quieres el servidor, sin la app, descomprime `trex-server-windows-x64.zip` donde quieras y
usa esas mismas órdenes en esa carpeta.

- La primera vez que actives las conexiones, Windows pregunta si permite que `trex-server` use la red. Acéptalo
  o el móvil no podrá entrar.
- Si Trex de escritorio ya tiene activadas sus conexiones, ocupa el puerto 7340. Elige otro para el servidor,
  por ejemplo 7350.
- Con el PC suspendido no trabaja nadie. Si quieres que siga, cambia la suspensión en la energía de Windows.

## Instalar en macOS

Trex lo trae dentro de la aplicación:

```bash
/Applications/trex.app/Contents/MacOS/trex-server service install
/Applications/trex.app/Contents/MacOS/trex-server
```

Suelto, descomprime `trex-server-macos-arm64.tar.gz` y, como no está firmado con una cuenta de Apple, quítale el
bloqueo de lo descargado con `xattr -d com.apple.quarantine trex-server`. Antes de tirar la app a la papelera,
ejecuta `trex-server service uninstall`.

## Vincular el móvil

En la interfaz te mueves con las flechas o con los números `1`-`8`:

1. **Proyectos** (`5`): añade la carpeta en la que quieres trabajar.
2. **Conexiones** (`2`): elige por qué red entra el móvil y activa las conexiones. Nacen apagadas.
3. **Vincular** (`3`): crea un código. Escanea el QR con el móvil o escribe la dirección y el código.

Sirve la app de Trex para iPhone, y también cualquier navegador en esa dirección. Si ya tenías tu PC en la
app, el servidor se añade al lado y cambias entre los dos.

Sal con `q`. Cerrar la interfaz no para nada.

### Avisos en el móvil

El móvil puede avisarte cuando un chat te necesita, termina o falla, aunque tengas la app cerrada. Nacen apagados:

1. Publica el servidor con HTTPS, que los avisos lo exigen. Con Tailscale en el equipo y en el móvil, activa
   **Publicar con HTTPS** en Conexiones (en Trex, Ajustes → Acceso remoto).
2. Abre en el móvil esa dirección `https://…ts.net`. En el iPhone hace falta iOS 16.4 o posterior y añadirla a la
   pantalla de inicio: Compartir → Añadir a pantalla de inicio.
3. Ábrela desde ahí y, en **Este móvil → Avisos**, toca **Activar avisos**. Recibes uno de prueba.

No te avisa si ya estás mirando Trex, en el móvil o en el PC. El aviso viaja cifrado por el servicio de tu navegador
(Apple, Google, Mozilla o Microsoft), que no puede leerlo. La app de Trex para iPhone no puede recibirlos: Apple los
reserva a las cuentas de pago.

### Quién puede entrar

**Quien se vincula puede dar órdenes con tu usuario en ese equipo.** Vincula solo tus dispositivos. Trex
escucha únicamente en la red que elijas; no abras su puerto en el router. Para entrar desde fuera de casa
usa WireGuard o Tailscale.

## Órdenes

| Orden | Qué hace |
|---|---|
| `trex-server` | Abre la interfaz |
| `trex-server status` | Qué hay en marcha, memoria y dirección |
| `trex-server pair` | Código y QR para vincular un móvil |
| `trex-server devices` · `revoke <id>` | Móviles vinculados y desvincular uno |
| `trex-server projects` · `projects add <carpeta>` · `projects remove <id>` | Proyectos. Quitar uno no borra su carpeta |
| `trex-server sessions` | Chats abiertos |
| `trex-server logs -n 50` | Lo último que apuntó el servidor |
| `trex-server stop` | Lo para cuando terminen los chats. Con `--now`, ya |
| `trex-server service install` · `uninstall` · `status` | Que arranque solo |

Con `--json`, cualquiera contesta para que la lea un programa. `trex-server --help` las explica todas.

## Actualizar y quitar

**En Windows, con el instalador de Trex**, no tienes que hacer nada: al actualizar, el servidor sigue con sus
chats y la versión nueva entra la próxima vez que arranque: al abrir Trex sin chats trabajando, o cuando tú lo pares. Al desinstalar Trex se para y
deja de arrancar solo.

**Suelto**, descomprime el paquete nuevo encima y repite la instalación del servicio:

```bash
trex-server stop
tar -xzf trex-server-linux-arm64.tar.gz -C ~/.local/bin
trex-server service install
```

Para quitarlo:

```bash
trex-server service uninstall
rm ~/.local/bin/trex-server
```

Tus datos se quedan en `~/.config/trex-server` y `~/.local/share/trex-server` (`%APPDATA%\trex-server` en
Windows, `~/Library/Application Support/trex-server` en macOS); bórralos si no piensas volver.
Las conversaciones son de Claude y de Codex, y siguen en sus carpetas.

## Si algo no va

| Qué pasa | Qué mirar |
|---|---|
| El móvil no conecta | `trex-server status` dice la dirección. Comprueba que el móvil está en esa red, o con la VPN activada. En Windows, mira también que el cortafuegos permita `trex-server` |
| Dice que el puerto está en uso | Lo tiene Trex de escritorio en ese mismo equipo. Elige otro en Conexiones |
| No llegan los avisos al móvil | Tienen que activarse desde la dirección https. En `trex-server logs` queda apuntado si el servicio los rechazó |
| Un chat dice que no hay servidor | Ajustes → General → Inicio y cierre dice por qué. `trex-server logs` tiene el detalle; en Windows está en `%LOCALAPPDATA%\trex` |
| Un asistente no aparece | Entra por SSH, comprueba que `claude --version` o `codex --version` contestan, y repite `trex-server stop` y `trex-server service install` |
| El servidor se para al salir de SSH | `trex-server service status`. Suele faltar el permiso de `loginctl enable-linger` |
| Otra cosa | `trex-server logs -n 100` y, en Linux, `journalctl --user -u trex-server` |

Cómo está hecho por dentro: [arquitectura.md](arquitectura.md).
