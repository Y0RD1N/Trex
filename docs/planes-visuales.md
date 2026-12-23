# Planes visuales en Trex

Puedes pedirle a Claude Code, Codex, Antigravity o Trex CLI que muestre un plan en el chat. También pueden hacerlo por iniciativa propia cuando el diagrama ayude a explicar los pasos. Por ejemplo, «Muéstrame cómo automatizarías la publicación de noticias sin saltarte mi revisión».

## De la redacción a la publicación

El asistente prepara un borrador en español. Solo la versión que apruebes se publica en la web y se envía por correo.

```trex-map
{
  "title": "Publicación de noticias",
  "headline": "De la fuente a la portada",
  "focus": 3,
  "steps": [
    {
      "label": "Fuentes",
      "owner": "Asistente",
      "icon": "sources",
      "caption": "Contrastar el origen de la noticia",
      "detail": "Agrupo las noticias sobre el mismo hecho y guardo el enlace, el medio y la fecha de cada fuente."
    },
    {
      "label": "Borrador",
      "owner": "Asistente",
      "icon": "write",
      "caption": "Redactar el texto en español",
      "detail": "Preparo un titular, una entradilla y el cuerpo de la noticia. Marco los datos que necesitan confirmación."
    },
    {
      "label": "Tu revisión",
      "owner": "Tú",
      "icon": "review",
      "color": "gold",
      "caption": "Aprobar o pedir cambios",
      "detail": "Compruebas las cifras y el titular. Si pides cambios, corrijo el texto y te lo devuelvo antes de publicar."
    },
    {
      "label": "Web",
      "owner": "CMS",
      "icon": "web",
      "caption": "Publicar la noticia aprobada",
      "detail": "El gestor publica la versión aprobada, conserva las referencias y devuelve el enlace de la noticia."
    },
    {
      "label": "Boletín",
      "owner": "Correo",
      "icon": "mail",
      "caption": "Enviar el resumen con su enlace",
      "detail": "Preparo el correo en paralelo. El envío espera hasta que el enlace a la noticia esté disponible."
    }
  ],
  "links": [[1,2],[2,3],[3,2,"Pides cambios"],[3,4,"Apruebas"],[3,5,"Apruebas"]]
}
```

## Cómo explorarlo

- **Mapa** se lee de izquierda a derecha. Las ramas convergen cuando comparten destino. Una flecha discontinua ámbar señala un retorno y una línea con dos flechas conecta etapas en ambos sentidos. En cadenas muy largas puedes desplazar el mapa lateralmente.
- Selecciona una etapa y pulsa **Enfocar** para destacar sus entradas y salidas. Vuelve a pulsarlo para recuperar el conjunto. Los nombres destacados en el detalle permiten saltar a etapas conectadas.
- **Lista** agrupa los destinos por etapa y **Periódico** organiza el plan en columnas. Las tres vistas conservan la selección. El dispositivo recuerda la última vista que elegiste para los siguientes planes.
- Con el foco en una etapa, usa las flechas, Inicio o Fin. Pulsa **Ampliar el plan** para verlo aparte y Esc para volver.
- Los botones sirven para navegar. Pulsar una ruta como «Apruebas» no autoriza al agente a ejecutar ninguna acción.
- **Ver código del plan** muestra los datos originales. Los flujos de Mermaid compatibles también se abren en las tres vistas, incluso si usan conexiones de ida y vuelta (`<-->`) o agrupan destinos con `&`. Pulsa **Ver original Mermaid** para consultar el dibujo y su código.
- Los diagramas especializados y los flujos con elementos que el mapa no representa, como subgrafos o estilos propios, conservan el visor Mermaid con el tema de Trex.

## Formato para agentes y documentos Markdown

Un bloque de código `trex-map` contiene JSON de hasta 20 000 caracteres. El ejemplo anterior se puede abrir en el visor de Markdown de Trex.

- `title` identifica el plan y `headline` permite elegir otro titular para el periódico. `focus` selecciona la etapa inicial. Se numera desde 1.
- `steps` admite de 2 a 16 objetos. Usa un `label` breve de hasta 160 caracteres y una explicación en `detail`. Puedes añadir `caption` para el periódico y `owner` para indicar quién se encarga de la etapa.
- Cada etapa permite elegir un `icon` entre `sources`, `write`, `review`, `web`, `mail`, `code`, `build`, `test`, `launch`, `data`, `idea`, `decision`, `claude`, `antigravity`, `terminal`, `chip`, `browser`, `panel` y `result`. Los valores de `color` son `mint`, `gold`, `blue`, `rose` y `violet`. Si se omiten, Trex elige el icono y el color.
- Si no incluyes `links`, los pasos se conectan en orden. Para representar decisiones o trabajo en paralelo, enumera las conexiones completas en un máximo de 32 pares `[origen, destino]` o tríos `[origen, destino, texto]`.
- Los textos se presentan como texto plano. Si el bloque no se puede interpretar, queda disponible como código.
