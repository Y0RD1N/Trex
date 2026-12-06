import { useRef, useState, type ButtonHTMLAttributes, type DragEvent } from "react";
import type { SidebarMove } from "../sidebarOrder";

const DRAG_TYPE = "application/x-trex-sidebar-item";

type Item = { id: string; label: string };
type Row = Item & { kind: SidebarMove["kind"]; group: string };
type Placement = SidebarMove["placement"];
type Insertion = { kind: Row["kind"]; id: string; placement: Placement };

export type ReorderButton = Pick<ButtonHTMLAttributes<HTMLButtonElement>,
  "draggable" | "onDragStart" | "onDragEnd" | "onKeyDown" | "aria-keyshortcuts">;

export function useSidebarReorder(onMove: (move: SidebarMove) => void) {
  const drag = useRef<Row | null>(null);
  const [source, setSource] = useState<Row | null>(null);
  const [insertion, setInsertion] = useState<Insertion | null>(null);
  const [announcement, setAnnouncement] = useState("");

  const clearInsertion = (): void => setInsertion(null);
  const endDrag = (): void => {
    drag.current = null;
    setSource(null);
    clearInsertion();
  };

  function move(row: Row, target: Item, placement: Placement): void {
    onMove({ kind: row.kind, sourceId: row.id, targetId: target.id, placement });
    setAnnouncement(`«${row.label}» se movió ${placement === "before" ? "antes" : "después"} de «${target.label}».`);
  }

  function row(item: Row, previous?: Item, next?: Item) {
    const button: ReorderButton | undefined = previous || next ? {
      draggable: true,
      "aria-keyshortcuts": "Alt+ArrowUp Alt+ArrowDown",
      onDragStart: event => {
        event.dataTransfer.setData(DRAG_TYPE, item.id);
        event.dataTransfer.effectAllowed = "move";
        drag.current = item;
        setSource(item);
      },
      onDragEnd: endDrag,
      onKeyDown: event => {
        if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.repeat) return;
        const up = event.key === "ArrowUp";
        if (!up && event.key !== "ArrowDown") return;
        event.preventDefault();
        event.stopPropagation();
        const neighbor = up ? previous : next;
        if (neighbor) move(item, neighbor, up ? "before" : "after");
      },
    } : undefined;

    const matches = (event: DragEvent<HTMLDivElement>): boolean => {
      const dragged = drag.current;
      return !!dragged && dragged.kind === item.kind && dragged.group === item.group && dragged.id !== item.id
        && event.dataTransfer.types.includes(DRAG_TYPE);
    };
    const placementAt = (event: DragEvent<HTMLDivElement>): Placement => {
      // Para un proyecto desplegado, su cabecera decide el lado. La marca
      // inferior va después de sus sesiones porque se mueve el grupo entero.
      const header = item.kind === "project" ? event.currentTarget.firstElementChild : null;
      const bounds = (header ?? event.currentTarget).getBoundingClientRect();
      return event.clientY < bounds.top + bounds.height / 2 ? "before" : "after";
    };
    return {
      button,
      target: {
        "data-reorder-source": (source?.kind === item.kind && source.id === item.id) || undefined,
        "data-reorder-insert": insertion?.kind === item.kind && insertion.id === item.id ? insertion.placement : undefined,
        onDragOver: (event: DragEvent<HTMLDivElement>) => {
          if (!matches(event)) return;
          event.preventDefault();
          event.stopPropagation();
          event.dataTransfer.dropEffect = "move";
          const placement = placementAt(event);
          setInsertion(current => current?.kind === item.kind && current.id === item.id && current.placement === placement
            ? current : { kind: item.kind, id: item.id, placement });
        },
        onDrop: (event: DragEvent<HTMLDivElement>) => {
          const dragged = drag.current;
          if (!dragged || !matches(event) || event.dataTransfer.getData(DRAG_TYPE) !== dragged.id) return;
          event.preventDefault();
          event.stopPropagation();
          move(dragged, item, placementAt(event));
          endDrag();
        },
      },
    };
  }

  return { row, dragging: source !== null, announcement, clearInsertion };
}

export type ReorderTarget = ReturnType<ReturnType<typeof useSidebarReorder>["row"]>["target"];
