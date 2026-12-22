# Control rápido del escritorio en Windows

En **Ajustes → Integraciones → Control de computadora**, activa el control y marca **Modo rápido**. Abre un chat nuevo para que se aplique. Si ya hay una sesión en curso, conserva su configuración. El modo rápido viene apagado y por sí solo no permite leer la pantalla ni enviar entradas.

La aplicación pasa la preferencia a Codex, Claude y Antigravity mediante `trex-agent desktop-mcp --mode full --fast`. En una sesión nativa el cliente solicita `desktopEnabled` y `desktopFast` al iniciar `session/start`. El servidor confirma las dos opciones. El modo de planificación sigue siendo de solo lectura. El campo `fast` de `desktop_status` permite comprobar el modo efectivo en el proceso.

## Percepción local y órdenes por voz

El 14 de diciembre de 2026 se añadieron otras dos opciones para Windows. Ambas vienen desactivadas. Activa primero el modo rápido y después **Percepción local**. Abre una sesión nueva. Para el ejecutor MCP independiente usa `desktop-mcp --mode full --fast --assist`. El cliente nativo solicita `desktopAssist: true` junto con los dos permisos anteriores. Ninguna de estas opciones concede entrada en planificación.

1. **Captura por GPU.** Al pedir una captura se intenta abrir DXGI Desktop Duplication en el adaptador del monitor. Si no se puede iniciar, se intenta Windows Graphics Capture. Si la GPU no entrega los datos, se usa la captura normal de Windows. Comprueba `captureBackend` en la respuesta. La textura contiene la última región y solo se lee hacia la CPU a petición. Al cambiar de región o pantalla se sustituye la sesión. Tras tres segundos sin solicitudes se cierra el capturador. La cadencia depende de la GPU y del compositor.
2. **Lectura local.** En `desktop_screenshot`, `inspect: "controls"` devuelve controles de la ventana en primer plano cuyo centro esté visible en la región. Se excluyen campos marcados como contraseña. `inspect: "text"` intenta leer la imagen con el OCR de Windows y `"all"` combina ambos. Los servicios ausentes figuran en `perception.unavailable`. Las imágenes pueden incluir datos privados aunque Windows no exponga un campo a través de accesibilidad. Usa regiones pequeñas. Los resultados se comunican al proveedor del chat.
3. **Acciones locales.** Un lote puede esperar a que aparezca una etiqueta exacta y pulsarla. Se comprueba el centro dos veces con UI Automation. Una coincidencia ambigua, un cambio de foco, un desplazamiento del puntero o una espera agotada detienen la secuencia. El tiempo de espera solicitado admite de 100 a 5000 ms. Si cambia la ventana hay que observarla de nuevo. El OCR no autoriza clics.
4. **Selección visual.** `visualQuery` en `desktop_screenshot` pide a Ollama en `127.0.0.1:11434` que elija entre los primeros 48 elementos detectados. Necesita el modelo local `qwen3.5:0.8b`. No descarga nada. No admite otros servidores, proxies ni redirecciones. Puede devolver una sugerencia, ninguna coincidencia o un aviso de indisponibilidad. La selección nunca ejecuta acciones. Si el modelo tarda o falla se conserva la captura. Omite el parámetro cuando importen más los tiempos de reacción.
5. **Gemini Live.** Activa **Compartir en Gemini Live** y configura el modo de voz Gemini Live con tu clave. Empieza una llamada. Pulsa **Compartir** junto al micrófono y confirma para enviar a Google la pantalla principal, hasta una imagen JPEG por segundo con el lado mayor de 960 píxeles. El permiso dura como máximo esa llamada. Cada `desktop_step` propone un clic por nombre exacto y requiere una decisión local. El modelo de voz no puede suministrar coordenadas, escribir texto ni encadenar clics con esa herramienta. Puedes pulsar **Dejar de compartir** o colgar. Una reconexión suspende el envío. El agente del chat y la llamada conservan canales independientes.

Durante la llamada puedes pedir «Abre la pestaña Netflix en Brave» aunque Trex esté delante. El centro de la pestaña debe estar visible en la pantalla compartida. El aviso de permiso muestra el navegador y el título. Tras confirmar, Trex comprueba localmente que hay una sola pestaña visible con ese título en Brave, Chrome, Edge o Firefox, según el navegador elegido. Si hay dos coincidencias, se mueve el puntero o cambia el foco durante la búsqueda, se detiene. Los botones y enlaces de las páginas quedan fuera de esta búsqueda.

Trex confirma el cambio cuando Windows indica que el navegador está al frente y que la pestaña está seleccionada. Si el resultado es incierto, evita repetir el clic. Los demás controles por nombre siguen limitados a la ventana activa. Esta función requiere actualizar juntos Trex y su ejecutable auxiliar `trex-agent`.

Un ejemplo de lote en una aplicación de prueba con un campo llamado «Buscar» y un botón «Filtrar» en la misma ventana. Sustituye el identificador por el de la última captura.

```json
{
  "observation": "o1",
  "actions": [
    {"type": "click", "target": "Buscar"},
    {"type": "type", "text": "Trex"},
    {"type": "waitFor", "target": "Filtrar", "timeoutMs": 2000},
    {"type": "click", "target": "Filtrar"}
  ]
}
```

## Qué cambia con el modo rápido básico

- La captura inicial lee directamente la región solicitada en Windows. Se conserva la escala de coordenadas de la captura y se usa Catmull-Rom acelerado con instrucciones vectoriales cuando el equipo lo permite.
- Durante un arrastre o un lote con captura automática, un hilo observa la región en paralelo. Conserva la muestra anterior para comparar y descarta el resto. La muestra que se entrega debe haberse iniciado después de la última entrada. Una acción simple hace el muestreo en el mismo hilo al terminar.
- La comparación descarta filas idénticas. Un píxel cuenta cuando varía más de 32 niveles en algún canal RGB. La pantalla se da por asentada tras 120 ms sin cambios apreciables, acumulados desde el último cambio. Un indicador de carga o un cursor de texto (hasta 288 píxeles de pantalla) no reinicia esa cuenta, y se informa de su posición en `moving`. Si no hay cambios apreciables, se dan al programa 240 ms para dibujar. Con animaciones grandes se entrega la última muestra a los 800 ms con `stable: false`.
- Si la entrada abre o activa otra ventana, el resultado trae la pantalla nueva y `foregroundChanged: true`. Un lote que se detiene porque cambió la ventana activa o porque no encontró un control también devuelve la pantalla, con `stopped` y `step`. Si la persona pulsa Esc o mueve el ratón, se detiene sin capturar.
- El texto del resultado se repite en `structuredContent.message`, porque algunos clientes solo muestran al modelo la parte estructurada.
- Los lotes mantienen el límite de diez acciones. Entre entradas se esperan 16 ms, o 40 ms si se hace clic antes de usar el teclado. Mantén Esc para interrumpir la secuencia. También se comprueban la ventana en primer plano y el desplazamiento del cursor entre entradas.
- Se detiene el muestreo al terminar o cancelar la operación. No hay grabación entre llamadas. Las muestras intermedias se procesan en memoria local. El proveedor sigue recibiendo la imagen o el recorte final según la configuración de captura.

## Uso eficaz

Usa `desktop_actions` para acciones previsibles en la misma ventana. Divide la secuencia cuando haya que interpretar un resultado, esperar una navegación o comprobar un diálogo. Si la pantalla aún cambia, vuelve a observarla antes de actuar. Tras una interrupción, comprueba cuántas entradas se enviaron y evita repetirlas.

Omite `settleMs` para usar la espera adaptativa. En modo rápido, un valor es el máximo que se espera: la respuesta llega antes si la pantalla cambió y lleva quieta un tercio de ese tiempo, con un mínimo de 120 ms. Sin cambios apreciables se espera todo lo pedido. Tras abrir una página, termina el lote con `waitFor` y el nombre de un control de la pantalla esperada. `capture: "none"` omite la captura posterior. Con espera adaptativa, `frames` cuenta las muestras, `observationMs` mide desde el aviso de fin de entrada hasta la última muestra validada, y `stable` indica si se observó estabilidad. Una aplicación puede seguir cargando después de una imagen estable.

## Prueba con una tarea real, 17 de diciembre de 2026

La misma petición (abrir Gmail en Brave y listar los correos sin leer) con Claude Fable 5.2, tres veces con cada versión en modo rápido con percepción local. Medianas, desde la primera llamada de escritorio hasta la última.

| Medida | Antes | Ahora |
|---|---:|---:|
| Duración de la tarea en pantalla | 18,3 s | 12,9 s |
| Llamadas a la herramienta | 10 | 5 |
| Capturas pedidas justo después de una entrada | 3 | 0 |
| Tiempo dentro de la herramienta | 5,9 s | 5,7 s |

Son pocas muestras y el modelo no sigue siempre los mismos pasos. Una de las tres pruebas de la versión anterior empezó con Trex delante y necesitó activar Brave. Sin ella, las otras dos tardaron 15,3 y 18,3 s, frente a 12,0, 12,9 y 15,3 s de la nueva.

## Resultados locales del 14 de diciembre de 2026

Estas cifras son anteriores al cambio de la espera adaptativa del 17 de diciembre.

Después de añadir la captura por GPU se repitió el benchmark MCP con once muestras por modo y la primera captura de calentamiento descartada. El monitor mostraba un escritorio prácticamente estático. Son tiempos de ida y vuelta al mismo equipo para leer la última imagen disponible, sin OCR, consulta al modelo ni clics. No son tasas de producción de imágenes nuevas.

| Solicitud MCP | Normal (GDI) | Rápido (GDI) | Percepción local (DXGI) |
|---|---:|---:|---:|
| Pantalla completa | 103,0 ms | 50,8 ms | 23,2 ms |
| Región de 320 × 180 | 49,0 ms | 16,8 ms | 1,6 ms |

Una prueba de `waitFor` encontró un control visible por nombre en 251 ms con cero entradas enviadas. En una prueba sintética, Ollama identificó el botón azul entre dos candidatos en 6,46 segundos. El OCR confundió letras y dígitos en una etiqueta sintética. Conviene comprobar los resultados antes de actuar. Se verificó la conversión de una captura real a una solicitud JPEG de Gemini Live en memoria. Quedan pendientes una llamada real, la prueba de clics con confirmación y la comprobación del rendimiento en aplicaciones que se mueven o cargan lentamente.

### Referencia anterior a la captura por GPU

Medianas de once muestras por modo en este equipo Windows con el agente compilado en modo `release`, sin compilaciones simultáneas. La comparación usa el mismo ejecutable con la opción apagada y encendida.

| Medición | Normal | Rápido | Aceleración |
|---|---:|---:|---:|
| Preparar la imagen inicial en PNG | 84,2 ms | 36,3 ms | 2,3× |
| Observar y devolver un cambio simulado | 430,5 ms | 80,8 ms | 5,3× |
| Solicitar la pantalla completa por MCP | 100,5 ms | 53,3 ms | 1,9× |
| Solicitar una región de 320 × 180 por MCP | 49,1 ms | 17,2 ms | 2,9× |

Cada fila mide una operación independiente. La prueba del cambio simulado compara la pantalla con una referencia modificada en memoria, así que el cambio ya es visible al iniciar el muestreo. Las aplicaciones con animaciones o cargas lentas pueden tardar más. No se midió el tiempo desde la petición del usuario hasta un clic real decidido por el modelo.

## Medición reproducible

Compila en modo optimizado y ejecuta en un escritorio interactivo de prueba. Cierra otras compilaciones antes de medir.

```powershell
cargo test --locked --manifest-path trex-cli/Cargo.toml --release --lib desktop::latency::measure_observation_latency -- --ignored --nocapture
```

La prueba captura el monitor principal en memoria. Simula un cambio de 80 × 24 píxeles sobre la imagen de referencia, vuelve a observar la pantalla y verifica que se devuelva una imagen. Usa once muestras por modo. Comprueba también el hilo de captura durante un lote y su cancelación. No mueve el ratón, no escribe, no guarda imágenes ni usa proveedores.

El resultado mide la preparación de la observación local. Un ciclo completo incluye además transporte, inferencia, ejecución de la entrada y el tiempo que tarda la aplicación en responder. Los clientes MCP siguen trabajando por turnos. Esta prueba no permite comparar directamente con la velocidad de reacción visual de Skydive.

Para incluir la serialización, la transferencia y la lectura de la imagen por un cliente MCP local, ejecuta en la raíz del repositorio

```powershell
npm run cli:build
node scripts/benchmark-desktop.mjs
```

El cliente lanza cada servidor en modo de planificación, comprueba el estado de `fast` y `assist` y mide las capturas completas y de una región de 320 × 180. Descarta la primera muestra de cada serie. El resultado incluye la lectura de la respuesta JSON con la imagen en base64. No incluye la decodificación del PNG ni peticiones a un modelo.

Para comprobar también GPU, controles, OCR y el modelo local en Windows, con el escritorio desbloqueado y Ollama ya instalado, ejecuta

```powershell
cargo test --locked --manifest-path trex-cli/Cargo.toml --lib desktop:: -- --include-ignored --nocapture --test-threads=1 --skip measure_observation_latency
```

La prueba de visión envía solo una imagen sintética al servidor local. La comparación de capturas necesita que la pantalla y la ventana activa permanezcan estables.
