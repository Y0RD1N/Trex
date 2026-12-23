# Navegador de pruebas de Trex

## Primera prueba

1. En Ajustes › Conexiones › Navegador, activa **Navegador de pruebas**. También puedes hacerlo desde el globo del panel lateral del chat. Se inicia apagado.
2. Abre un chat nuevo de Codex, Claude Code, Antigravity o Trex CLI para cargar las herramientas. Cada sesión de chat tiene su propio perfil temporal cuando se abre la primera página. Dos pestañas de un chat comparten datos.
3. Inicia el sitio que quieras probar y da al agente la dirección completa, con el puerto correcto.

> Abre http://localhost:5173 en el navegador de pruebas. Reserva dos noches con datos ficticios. Comprueba que el precio total se conserva al volver del resumen. Haz una captura antes y otra después. Repite en móvil y explícame las diferencias.

Puedes escribir la dirección en el panel para abrir la página tú mismo. El selector muestra los chats abiertos del proyecto. Cambia la sesión que observas, sin transferir cookies ni tareas entre agentes.

## Durante la prueba

- **En vivo** pone el navegador bajo tu control. Las siguientes llamadas del agente se rechazan hasta que pulses **Devolver control**. Una acción ya enviada puede terminar. Pulsa sobre la página para usar el teclado, la rueda y el ratón. Esc libera el teclado.
- **Inspeccionar** permite señalar un elemento, consultar el selector CSS y comprobar si está visible.
- **Pruebas** distingue una acción ejecutada de una condición verificada. El contador corresponde a las comprobaciones registradas, incluidas las repeticiones. Repetir vuelve a evaluar la condición seleccionada en la página actual.
- **Consola** muestra los mensajes y excepciones. **Red** registra método, URL sin parámetros, estado, duración y tamaño. El panel conserva las últimas 80 entradas de cada lista en memoria.
- **Capturas** conserva las últimas cinco imágenes PNG. El icono de cámara guarda la vista. También puedes capturar la página completa hasta 12 megapíxeles y comparar dos imágenes consecutivas lado a lado. Descarga las que necesites antes de cerrar.
- **Contraer** suspende las imágenes. El navegador sigue disponible para el agente. **Cerrar sesión** detiene Chromium y descarta el perfil. Trex también lo cierra al cerrar el chat, al desactivar la función o al detectar 15 minutos sin uso. La vista en vivo cuenta como uso. La revisión de inactividad ocurre una vez por minuto.

## Conexión y límites

Trex busca un ejecutable local de Chromium, Chrome o un navegador compatible como Edge en Windows. Si está en otra ubicación, define `TREX_CHROMIUM_PATH` con la ruta absoluta al ejecutable antes de iniciar Trex. El panel y el motor se cargan bajo demanda. Se admiten hasta cuatro sesiones activas. La vista de escritorio usa 1280 × 800 y la móvil 390 × 844 con emulación táctil. Es una simulación en Chromium.

El puente MCP local comparte el transporte de la extensión. Ambos interruptores son independientes. La extensión se reserva para tus pestañas personales. Los agentes que se ejecutan dentro de WSL quedan fuera del puente local. Si el puerto del puente está ocupado, cámbialo en Ajustes y abre un chat nuevo.

Usa cuentas y datos de prueba. Las acciones sobre un servicio real tienen efectos reales. El agente y su proveedor pueden recibir texto de la web, mensajes de la consola y capturas. El perfil separado aísla las sesiones del navegador. No restringe la red del equipo. Las descargas iniciadas por páginas están desactivadas. Las subidas del agente se limitan a archivos autorizados dentro del proyecto.

## Herramientas de los agentes

El servidor `trex_chrome` anuncia las herramientas habilitadas. Trex CLI añade el prefijo `browser_`. Las acciones del agente respetan los permisos del chat. En planificación solo se permiten las herramientas de consulta de una sesión existente.

| Operación | Herramientas |
| --- | --- |
| Abrir, cambiar de pestaña y terminar | `lab_open`, `lab_switch`, `lab_close_tab`, `lab_close` |
| Cambiar de dispositivo | `lab_device` |
| Puntero, formularios, teclado, navegación y diálogos | `lab_act`, `lab_upload` |
| Consultar y verificar | `lab_tabs`, `lab_read`, `lab_check`, `lab_logs`, `lab_screenshot` |

Los selectores se resuelven en el documento principal. Los componentes dentro de marcos y el contenido dibujado en un lienzo pueden requerir una captura y coordenadas. Las comparaciones son visuales. El agente debe indicar qué condición verificó para considerar superada una prueba.

## Validación local

Con un navegador compatible instalado, ejecuta desde la raíz del repositorio

```powershell
cargo test --manifest-path src-tauri/Cargo.toml --lib --locked -- lab::tests browser_bridge::tests --include-ignored
cargo test --manifest-path trex-cli/Cargo.toml --lib --locked chrome::tests
```

La prueba `chromium_real` sirve una página local y utiliza dos perfiles temporales para verificar aislamiento, acciones, móvil, capturas, errores y limpieza. Se excluye de la ejecución normal para no exigir Chromium en todos los equipos de desarrollo.
