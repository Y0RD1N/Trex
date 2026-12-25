# Navegador de pruebas de Trex

## Primera prueba

1. En Ajustes › Conexiones › Navegador, activa **Navegador de pruebas**. También puedes hacerlo desde el globo del panel lateral del chat. Se inicia apagado.
2. Abre un chat nuevo de Codex, Claude Code, Antigravity o Trex CLI para cargar las herramientas. Cada sesión de chat tiene su propio perfil temporal cuando se abre la primera página. Dos pestañas de un chat comparten datos.
3. Inicia el sitio que quieras probar y da al agente la dirección completa, con el puerto correcto. Para una maqueta HTML del proyecto basta con su ruta. No hace falta un servidor.

> Abre http://localhost:5173 en el navegador de pruebas. Reserva dos noches con datos ficticios. Comprueba que el precio total se conserva al volver del resumen. Haz una captura antes y otra después. Repite en móvil, revisa la calidad y explícame las diferencias.

Puedes escribir la dirección en el panel para abrir la página tú mismo. El selector muestra los chats abiertos del proyecto. Cambia la sesión que observas, sin transferir cookies ni tareas entre agentes.

## Durante la prueba

- **En vivo** pone el navegador bajo tu control, también mientras el agente espera una comprobación. Las siguientes llamadas del agente se rechazan hasta que pulses **Devolver control**. Una acción ya enviada puede terminar.
- Con el control puedes hacer clic, doble clic, clic derecho, arrastrar, usar la rueda, escribir, pegar con Ctrl+V y usar atajos como Ctrl+A o Ctrl+K. Copiar y cortar siguen siendo de tu equipo. Esc libera el teclado.
- **Diálogos**. Si la página pregunta algo, el panel muestra el mensaje y puedes aceptar, cancelar o escribir la respuesta.
- **Tamaño** ofrece móvil (390 × 844), tableta (820 × 1180), escritorio (1280 × 800) y pantalla ancha (1920 × 1080). La luna prueba el tema oscuro de la página.
- **Inspeccionar** permite señalar un elemento, consultar el selector CSS y comprobar si está visible.
- **Pruebas** distingue una acción ejecutada de una condición verificada. El contador corresponde a las comprobaciones registradas, incluidas las repeticiones. Repetir vuelve a evaluar la condición seleccionada en la página actual.
- **Consola** muestra los mensajes y excepciones con el archivo y la línea. **Red** muestra método, dirección, estado, duración y tamaño. Despliega una petición fallida para leer la respuesta del servidor. La lista enseña las últimas 80 peticiones y todas las fallidas que siguen en memoria.
- **Capturas** conserva las últimas cinco imágenes PNG. El icono de cámara guarda la vista. También puedes capturar la página completa hasta 12 megapíxeles. Al comparar dos, el panel dice qué porcentaje cambió y **Señalar cambios** marca las zonas. Descarga las que necesites antes de cerrar.
- **Calidad** revisa el contraste, los campos y botones sin nombre, las imágenes rotas y el contenido que se sale, en el tamaño actual y en móvil.
- **Contraer** suspende las imágenes. El navegador sigue disponible para el agente. **Cerrar sesión** detiene Chromium y descarta el perfil. Trex también lo cierra al cerrar el chat, al desactivar la función o al detectar 15 minutos sin uso. La vista en vivo cuenta como uso. La revisión de inactividad ocurre una vez por minuto.

## Conexión y límites

Trex busca un ejecutable local de Chromium, Chrome o un navegador compatible como Edge en Windows. Si está en otra ubicación, define `TREX_CHROMIUM_PATH` con la ruta absoluta al ejecutable antes de iniciar Trex. El panel y el motor se cargan bajo demanda. Se admiten hasta cuatro sesiones activas. Los tamaños, el dedo y el tema oscuro son una simulación en Chromium. No sustituyen una prueba en un teléfono o en Safari.

El puente MCP local comparte el transporte de la extensión. Ambos interruptores son independientes. La extensión se reserva para tus pestañas personales. Los agentes que se ejecutan dentro de WSL quedan fuera del puente local. Si el puerto del puente está ocupado, cámbialo en Ajustes y abre un chat nuevo.

Usa cuentas y datos de prueba. Las acciones sobre un servicio real tienen efectos reales. El agente y su proveedor pueden recibir texto de la web, mensajes de la consola, respuestas de peticiones fallidas y capturas. Las direcciones conservan sus parámetros, porque hacen falta para depurar. Los que por su nombre llevan credenciales, como `token` o `password`, se tapan con `***`. Las respuestas del servidor no se filtran.

El perfil separado aísla las sesiones del navegador. No restringe la red del equipo. Las descargas caen en el perfil temporal, con un máximo de 32 MB por archivo, y se borran con él. Las subidas del agente y las maquetas se limitan a archivos autorizados dentro del proyecto. Una maqueta se sirve solo en este equipo, con un nombre de host aleatorio.

## Herramientas de los agentes

El servidor `trex_chrome` anuncia las herramientas habilitadas. Trex CLI añade el prefijo `browser_`. Las acciones del agente respetan los permisos del chat. En planificación solo se permiten las herramientas de consulta de una sesión existente.

| Operación | Herramientas |
| --- | --- |
| Abrir una dirección o una maqueta, cambiar de pestaña y terminar | `lab_open`, `lab_switch`, `lab_close_tab`, `lab_close` |
| Tamaño, tema oscuro y menos movimiento | `lab_device` |
| Puntero, dedo, arrastre, formularios, atajos, navegación y diálogos | `lab_act`, `lab_upload` |
| Hasta 25 pasos en una llamada | `lab_run` |
| Consultar y verificar | `lab_tabs`, `lab_read`, `lab_check`, `lab_logs` |
| Calidad y aspecto | `lab_audit`, `lab_screenshot`, `lab_compare` |

`lab_read` da a cada control una referencia corta (`ref_12`) con su valor y su estado, también dentro de marcos y componentes. Si hay muchos, se piden por partes o se filtran. `lab_act` acepta la referencia, el nombre visible o un selector CSS. Tras cada acción responde con lo que cambió: texto nuevo, otra página, otra pestaña, un diálogo, errores o peticiones fallidas. Al rellenar comprueba el valor que quedó en el campo.

`lab_run` se detiene en el primer paso que falla. Una acción ejecutada no es una prueba superada. El agente debe comprobar el resultado con `lab_check`.

El contenido dibujado en un lienzo necesita una captura y coordenadas. La revisión de calidad mide lo que se puede calcular. El texto sobre imágenes o degradados se avisa como «sin medir».

## Validación local

Con un navegador compatible instalado, ejecuta desde la raíz del repositorio

```powershell
cargo test --manifest-path src-tauri/Cargo.toml --lib --locked -- lab:: browser_bridge::tests --include-ignored --test-threads=3
cargo test --manifest-path trex-cli/Cargo.toml --lib --locked chrome::tests
```

En Windows el binario de pruebas del backend necesita el manifiesto que crea `scripts/cargo-test-windows.ps1`. Ejecuta antes ese script una vez tras compilar.

Las pruebas `chromium_*` abren un navegador real contra páginas locales. `src-tauri/src/lab/fixture.html` reúne los casos difíciles: fechas, deslizadores, campos que rechazan texto, componentes, marcos, arrastre, diálogos y listas largas. Se excluyen de la ejecución normal para no exigir Chromium en todos los equipos de desarrollo.
