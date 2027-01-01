# Imágenes con Codex en Trex

Esta función viene apagada. Puedes crear una imagen desde el compositor de cualquiera de los cuatro asistentes o pedírsela al agente en una conversación. Para controlar el perfil, la cantidad y la referencia directamente, usa el compositor.

## Primera prueba

1. En **Ajustes → Conexiones → Aplicaciones** activa **Imágenes con Codex**. Selecciona un perfil de Codex con sesión de ChatGPT y un plan que permita generar imágenes.
2. Pulsa **Comprobar**. Trex inicia el ejecutable local y consulta la cuenta, la capacidad de generación y los límites que comunica Codex. Este paso no envía un prompt ni inicia una generación. Los porcentajes indican uso de la cuenta. No son un contador de imágenes disponibles.
3. Elige los asistentes y deja el máximo en **1**. Para revisar cada solicitud selecciona **Siempre** y usa un modo de chat sin **Acceso total**. Pulsa **Guardar cambios** y abre un chat nuevo en un proyecto. Los agentes reciben las herramientas al conectarse.
4. Para probar la interfaz sin generar, abre **+ → Imágenes con Codex** y escribe una descripción. Puedes elegir **Referencia**, seleccionar un adjunto PNG o JPEG o cerrar con **Esc**. El borrador del chat se conserva.
5. Cuando quieras consumir cuota, prueba con «Un colibrí verde sobre una rama de café, acuarela, fondo marfil, sin texto». **Generar** autoriza el envío. La tarjeta del chat muestra el estado y permite cancelar.
6. Abre la imagen terminada. **Editar imagen** permite pedir «Conserva la composición y cambia el fondo a azul claro». **Crear versión** consume otra generación y conserva el original. La biblioteca también permite buscar por texto, reutilizar instrucciones, copiar, guardar una copia y adjuntar al chat. Adjuntar prepara la imagen para tu próximo mensaje.

## Cómo trabaja cada agente

| Agente | Al pedir la imagen en el chat |
| --- | --- |
| Codex | Usa su herramienta nativa con la cuenta y los permisos del propio chat. Trex puede importar el resultado a la biblioteca. |
| Claude Code | Recibe el servidor MCP local `trex_images` cuando Trex arranca Claude. |
| Antigravity | Recibe el mismo servidor al crear o cargar la sesión ACP. |
| Trex CLI | Recibe el servidor durante `session/start`. Hace falta el CLI actualizado junto a la aplicación. |

El compositor de los cuatro agentes y el servidor MCP utilizan el perfil seleccionado en **Imágenes con Codex**. Las confirmaciones y el máximo se aplican a este servicio. Desactivarlo no cambia la herramienta nativa de Codex. No se ofrece el servicio en planificación, solo lectura ni en respuestas internas entre agentes.

Puedes pedirle a Claude, Antigravity o Trex CLI «Usa trex_images para generar una portada cuadrada con un faro al amanecer. Enséñame el resultado».

Con **Acceso total**, Trex envía las solicitudes nuevas sin pedir otra confirmación, incluso si elegiste **Siempre**. Se mantienen el límite de imágenes y los agentes autorizados. Cambiar a acceso total no aprueba solicitudes anteriores que estaban esperando.

En los demás modos compatibles puedes confirmar **Una vez por chat** o **Siempre**. Al salir de acceso total se vuelve a pedir permiso. Pulsar **Generar** en el compositor autoriza solo esa solicitud.

## Dónde aparece la imagen en el chat

- **Mientras se genera**, la tarjeta con el estado y **Cancelar** está debajo del paso en que el agente la pidió. Lo que el agente haga después queda debajo de ella.
- **Cuando el agente la muestra en su respuesta**, queda solo esa imagen. Debajo tiene **Adjuntar al chat**, **Editar imagen**, **Reutilizar instrucciones** y **Copiar imagen**, junto a los botones de cualquier archivo. Si muestra solo algunas de las pedidas, las demás siguen en la tarjeta.
- **Si el agente no la muestra**, la tarjeta se queda en su paso con la imagen.
- **Si la creas desde el compositor**, la tarjeta se queda en el punto del chat donde la pediste.

Al cerrar y volver a abrir el chat, las imágenes de las respuestas siguen ahí con sus botones, siempre que el servicio esté activado y el proyecto sea el mismo. Las tarjetas que no están en una respuesta no se conservan, pero sus imágenes siguen en la biblioteca.

## Cuenta, privacidad y archivos

- El servicio usa el ejecutable de Codex y la carpeta de cuenta del perfil. En Windows requiere `codex.exe`. Se omiten los argumentos de terminal y los alias del perfil. Trex deja la autenticación a Codex y rechaza las cuentas por clave API y el plan Free. No cambia a la facturación API si la generación falla.
- El perfil puede consumir cuota o créditos de Codex según las condiciones del plan. Cada imagen del lote se pide por separado. El agente que recibe tu mensaje puede tener costes propios. Una cancelación después del envío no garantiza recuperar la cuota.
- El servicio envía a OpenAI la descripción y, si la eliges, una referencia. Crea un hilo temporal para cada imagen, con un directorio de trabajo propio y permisos de solo lectura. Trex no le reenvía el historial del chat. Al pedir una imagen a otro agente, el texto que escribas en ese chat también pasa por su proveedor.
- Los agentes pueden indicar una imagen PNG o JPEG del proyecto o el identificador de un resultado de su biblioteca. Desde el compositor puedes seleccionar personalmente un archivo. El límite local es de 20 MiB por imagen. La transparencia se solicita al modelo y puede variar.
- Trex guarda el PNG original, una miniatura y los metadatos con el texto de generación en `images/library/<identificador del proyecto>` dentro de los datos de la aplicación. La biblioteca se identifica por la ruta del proyecto y se comparte entre sus chats habilitados. Cambiar de carpeta o de worktree cambia la biblioteca. Los archivos no caducan al cerrar el chat o apagar la función. Codex puede conservar además su propia copia en `generated_images`.
- Los adjuntos del chat pueden comprimirse para enviarlos. Usa **Guardar como** para conservar otro ejemplar del original. Reutilizar las instrucciones de una referencia adjunta puede requerir volver a seleccionarla.

## Límites y recuperación

El servicio admite hasta 6.000 caracteres, de una a cuatro imágenes por solicitud según el máximo elegido y cuatro solicitudes pendientes por chat. La cola procesa una solicitud a la vez. El proceso privado se cierra tras dos minutos sin trabajo. Al cerrar la pestaña, cambiar de perfil de imágenes o desactivar el servicio se cancelan las tareas pendientes. Los resultados ya guardados siguen en la biblioteca.

Si aparece un aviso de cuenta, versión o cuota, revisa **Comprobar**. Trex detiene el envío cuando Codex comunica un bloqueo o agotamiento del límite general. El proveedor todavía puede rechazar una imagen por sus límites específicos o sus reglas de contenido. Si Codex solo devuelve un identificador remoto sin datos PNG ni archivo local accesible, Trex avisa y no descarga el resultado con credenciales externas.

Si la conexión se interrumpe, revisa la biblioteca antes de volver a pedir la imagen. Trex no repite automáticamente una generación. Para las integraciones, `generate_image` acepta un `requestId` único por chat. Conserva el identificador de trabajo y consulta `image_status` con `waitSeconds` hasta 20. Usa `cancel_image` para detenerlo. Una consulta de estado no crea otra imagen.

## Verificación local sin generar

Desde la raíz del repositorio, con las dependencias ya disponibles, se pueden ejecutar estas pruebas. El servidor de prueba contesta por entrada y salida estándar con el icono incluido en Trex.

```powershell
cargo test --locked --offline --manifest-path crates/Cargo.toml -p trex-core images::
node --test scripts/images.test.mjs scripts/queue-send-now.test.mjs scripts/antigravity-session.test.mjs scripts/queue-workflow-controls.test.mjs
```

Para consultar los requisitos vigentes de OpenAI, revisa [generación de imágenes en Codex](https://learn.chatgpt.com/docs/image-generation), [planes y consumo](https://learn.chatgpt.com/docs/pricing) y [protocolo de app-server](https://learn.chatgpt.com/docs/app-server).
