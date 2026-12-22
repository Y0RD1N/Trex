# Skills compartidas en Trex

En **Ajustes → Asistentes → Skills**, activa **Skills compartidas** y abre un chat nuevo. Codex, Claude Code, Antigravity y Trex CLI comparten la biblioteca dentro de los chats de Trex. La opción viene apagada y funciona aunque hayas desactivado la memoria.

## Enseñar una mejora

1. Trabaja con un agente hasta comprobar una solución. Por ejemplo, después de revisar una pantalla, dile «Guarda como skill de este proyecto los pasos que funcionaron para revisar paneles».
2. En **Biblioteca**, abre la propuesta. Revisa el motivo, el origen, el alcance y los pasos. Puedes editarlos, aprobarlos o descartarlos. Si ya existía una versión, se sigue usando hasta aprobar la mejora.
3. Abre un chat con otro agente. Escribe `$trex:` y elige la skill, o pide una tarea que coincida con su descripción.
4. Si encuentras una excepción, pide «Mejora esa skill con la comprobación que acabamos de hacer». Puedes pausar la skill, reactivarla o recuperar la versión anterior.

El agente también puede proponer una mejora por iniciativa propia tras una corrección explícita o un procedimiento verificado. La decisión de reconocer una oportunidad y usar una skill depende del modelo. El aprendizaje se conserva como instrucciones editables.

## Qué guardar

| Tipo | Cómo funciona | Ejemplo |
| --- | --- | --- |
| Recuerdo | Aporta contexto mediante la memoria de Trex | El proyecto tiene una aplicación de escritorio en Tauri. |
| Regla | Se incluye en las instrucciones de cada sesión del ámbito elegido | Conserva las esquinas redondeadas de los paneles. |
| Procedimiento | El agente ve el nombre y el disparador. Lee los pasos al necesitarlo | Al editar un panel, comprueba el orden del teclado, el foco y el diseño en una ventana estrecha. |

Elige **Este proyecto** para conocimientos del repositorio. Usa **Todos los proyectos** para métodos que quieras compartir en toda la instalación. Una skill activa del proyecto tiene prioridad sobre una global del mismo nombre. Al pausar la local vuelve a estar disponible la global.

## Revisión y permisos

- Al activar las skills, todas las propuestas esperan revisión. Con **Aprendizaje automático**, los agentes pueden publicar y actualizar procedimientos del proyecto directamente. Las reglas, los cambios globales y las nuevas skills locales que ocultarían otra global siguen necesitando revisión. Una propuesta pendiente se conserva al cambiar de modo.
- Activa la publicación automática solo donde confíes en los procedimientos que pueda generar el agente. Trex comprueba el formato y busca indicios de credenciales y suplantación de instrucciones. Estas comprobaciones no garantizan que el contenido sea correcto o seguro.
- Una skill no concede permisos ni ejecuta scripts por sí sola. Desactivarlas conserva los datos, retira las herramientas y bloquea llamadas posteriores. Al cambiar el catálogo o las reglas, inicia una sesión nueva para que cada proveedor reciba el contexto actualizado. Las instrucciones ya enviadas pueden seguir en el historial.
- **Copiar SKILL.md** exporta el nombre, la descripción y los pasos de la versión publicada. Para usarla fuera de Trex, guarda el contenido como `<nombre>/SKILL.md`. La revisión, la procedencia y la activación permanente de una regla pertenecen a Trex.

## Integración

Trex mantiene una biblioteca local en la subcarpeta `skills` de sus datos. Cada ámbito tiene un archivo JSON con las versiones publicada, propuesta y anterior. El servidor identifica el proyecto de la sesión, serializa escrituras entre procesos y comprueba la versión esperada antes de reemplazar el archivo de forma atómica. El repositorio y las carpetas de skills nativas de los proveedores quedan intactos.

| Herramienta MCP | Función |
| --- | --- |
| `trex_skill_search` | Busca en nombre, descripción y contenido de las versiones activas. |
| `trex_skill_read` | Devuelve el ámbito, tipo, versión y documento en formato SKILL.md. |
| `trex_skill_save` | Recibe nombre, ámbito, tipo, descripción, cuerpo y justificación. Las actualizaciones requieren la versión leída. La procedencia viene de la sesión. |

Trex admite 64 entradas por ámbito, con hasta ocho reglas activas de 240 caracteres por ámbito. Los procedimientos admiten 8.000 caracteres. El índice inicial de procedimientos tiene un presupuesto de 3.200 caracteres. El resto sigue accesible mediante la búsqueda y el selector.

El formato sigue [Agent Skills](https://agentskills.io/specification). La carga bajo demanda conserva la convivencia con las skills nativas de [Codex](https://developers.openai.com/codex/skills/), [Claude Code](https://code.claude.com/docs/en/skills) y [Antigravity](https://antigravity.google/docs/skills/).
