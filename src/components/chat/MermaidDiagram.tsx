import { useEffect, useId, useState, useSyncExternalStore, type ReactNode } from "react";
import { getThemeMode, onThemeChange, type ThemeMode } from "../../theme";

const MAX_SOURCE = 20_000;
const MAX_EDGES = 200;

let renderer: Promise<typeof import("mermaid").default> | undefined;
let configuredTheme: ThemeMode | undefined;

async function loadMermaid(theme: ThemeMode) {
  const mermaid = await (renderer ??= import("mermaid").then(module => module.default));
  if (configuredTheme !== theme) {
    mermaid.initialize({
      startOnLoad: false,
      theme: theme === "dark" ? "dark" : "neutral",
      securityLevel: "sandbox",
      suppressErrorRendering: true,
      htmlLabels: false,
      maxTextSize: MAX_SOURCE,
      maxEdges: MAX_EDGES,
      secure: ["secure", "securityLevel", "startOnLoad", "maxTextSize", "maxEdges", "suppressErrorRendering",
        "htmlLabels", "dompurifyConfig", "theme", "themeCSS", "themeVariables", "layout", "flowchart"],
    });
    configuredTheme = theme;
  }
  return mermaid;
}

/** Mermaid's sandbox mode returns an iframe. Show only its SVG in the browser's image context. */
function diagramImage(rendered: string): string {
  const encoded = /^<iframe\b[^>]*\bsrc="data:text\/html;charset=UTF-8;base64,([a-z0-9+/=]+)"/i.exec(rendered)?.[1];
  if (!encoded) throw new Error("Invalid Mermaid result");
  const bytes = Uint8Array.from(atob(encoded), char => char.charCodeAt(0));
  const document = new TextDecoder().decode(bytes);
  const start = document.indexOf("<svg");
  const end = document.lastIndexOf("</svg>");
  if (start < 0 || end < start) throw new Error("Mermaid did not return an SVG");
  return "data:image/svg+xml;charset=utf-8," + encodeURIComponent(document.slice(start, end + 6));
}

export default function MermaidDiagram({ source, codeView }: { source: string; codeView: ReactNode }) {
  const id = useId();
  const theme = useSyncExternalStore(onThemeChange, getThemeMode);
  const [rendered, setRendered] = useState<{ source: string; theme: ThemeMode; image: string | null } | null>(null);
  useEffect(() => {
    let active = true;
    const render = async () => {
      if (!source.trim() || source.length > MAX_SOURCE) throw new Error("Invalid diagram size");
      const mermaid = await loadMermaid(theme);
      if (!active) return;
      const mount = document.createElement("div");
      mount.className = "mermaid-render-mount";
      document.body.append(mount);
      try {
        const { svg } = await mermaid.render("trex-mermaid-" + id.replace(/[^a-z0-9_-]/gi, ""), source, mount);
        if (active) setRendered({ source, theme, image: diagramImage(svg) });
      } finally {
        mount.remove();
      }
    };
    void render().catch(() => { if (active) setRendered({ source, theme, image: null }); });
    return () => { active = false; };
  }, [source, id, theme]);

  const current = rendered?.source === source && rendered.theme === theme ? rendered : null;
  return <div className="chat-diagram">
    {current?.image ? <div className="chat-diagram-picture"><img src={current.image} alt="Diagrama Mermaid" /></div>
      : current ? <p role="status">No se pudo dibujar el diagrama.</p> : <p role="status">Dibujando diagrama…</p>}
    <details>
      <summary>Ver código Mermaid</summary>
      {codeView}
    </details>
  </div>;
}
