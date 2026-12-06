import { createPortal } from "react-dom";
import { a11yWindowHistory, type ChatItem } from "../../chatState";
import FeatureDialog from "../FeatureDialog";

const operations: Record<string, string> = {
  snapshot: "Leer ventana", find: "Buscar control", get: "Leer control", wait: "Esperar condición", status: "Diagnosticar ventana",
  click: "Pulsar", set_value: "Cambiar valor", toggle: "Cambiar casilla", expand: "Cambiar despliegue", select: "Seleccionar",
  scroll: "Desplazar", scroll_to: "Ir al control", window: "Cambiar estado de la ventana", press: "Enviar atajo", screenshot: "Capturar",
};
const outcomes = { done: "Completado", verified: "Verificado", error: "Error", pending: "Pendiente en la aplicación" };

function areaLabel(area: string): string {
  if (area === "window") return "Ventana completa";
  if (area.startsWith("element")) return "Control" + area.slice("element".length);
  if (area.startsWith("region")) return "Región" + area.slice("region".length);
  return area;
}

export default function WindowActivityDialog({ items, onClose }: { items: readonly ChatItem[]; onClose: () => void }) {
  const windows = a11yWindowHistory(items);
  return createPortal(<FeatureDialog title="Actividad por ventana" className="window-activity-dialog" onClose={onClose}>
    {windows.length === 0 ? <p>Todavía no hay actividad de accesibilidad registrada para este chat.</p>
      : <div className="window-activity-list">
        {windows.map((window, index) => <details key={window.windowId} open={index === 0}>
          <summary>{window.title || window.app || window.windowId} · {window.windowId}</summary>
          <ol>
            {window.events.map((event, position) => <li key={position}>
              <div><strong>{operations[event.tool] ?? event.tool}</strong><small>{outcomes[event.outcome]}</small></div>
              {(event.control || event.reference || event.area) && <span>
                {[event.control, event.reference, areaLabel(event.area)].filter(Boolean).join(" · ")}
              </span>}
            </li>)}
          </ol>
        </details>)}
      </div>}
  </FeatureDialog>, document.body);
}
