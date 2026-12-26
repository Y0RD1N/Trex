/**
 * Fila de «General» en la barra lateral: los chats que no son de ningún proyecto.
 *
 * Va entre el buscador y los proyectos y no se mueve con el filtro. Comparte la forma de una fila de
 * proyecto, sin lo que no le toca: no se renombra, no se borra, no es favorita y no planea cambios.
 */
import { useId, useRef, useState } from "react";
import type { FloatingAnchor } from "../hooks/useFloatingPosition";
import type { AgentActivity, LauncherProfile, Project } from "../types";
import { GENERAL_HINT } from "../general";
import { AlertIcon, CampIcon, ChevronIcon, EllipsisIcon, FolderIcon, HistoryIcon, PanelIcon, PlusIcon, TerminalIcon } from "./Icons";
import DropdownMenu from "./DropdownMenu";
import ProfileMenuItems from "./ProfileMenuItems";

type Props = {
  project: Project;
  profiles: LauncherProfile[];
  defaultProfileId: string;
  /** Atajo de «Nuevo chat en General». */
  shortcut: string;
  active: boolean;
  tabCount: number;
  activity: AgentActivity;
  expanded: boolean;
  onToggleExpanded: () => void;
  onSelect: () => void;
  onQuickOpen: (profileId: string) => void;
  onNewShell: () => void;
  onRecover: () => void;
  onReveal: () => void;
  onHide: () => void;
};

export default function GeneralItem({ project, profiles, defaultProfileId, shortcut, active, tabCount, activity, expanded,
  onToggleExpanded, onSelect, onQuickOpen, onNewShell, onRecover, onReveal, onHide }: Props) {
  const [menu, setMenu] = useState<FloatingAnchor | null>(null);
  const [creating, setCreating] = useState(false);
  const newButtonRef = useRef<HTMLButtonElement>(null);
  const menuButtonRef = useRef<HTMLButtonElement>(null);
  const activityId = useId();
  const activityText = activity === "working" ? "Hay un agente trabajando en General"
    : activity === "waiting" ? "Un agente espera tu respuesta en General" : "";
  const runAction = (action: () => void): void => { setMenu(null); action(); };
  const trigger = (create: boolean) => ({
    "aria-expanded": !!menu && creating === create,
    "aria-haspopup": "menu" as const,
    onKeyDown: (event: React.KeyboardEvent<HTMLButtonElement>) => {
      if (event.key !== "ArrowDown") return;
      event.preventDefault();
      setCreating(create);
      setMenu({ element: event.currentTarget });
    },
    onClick: (event: React.MouseEvent<HTMLButtonElement>) => {
      event.stopPropagation();
      setCreating(create);
      setMenu(menu && creating === create ? null : { element: event.currentTarget });
    },
  });

  return (
    <div
      className={`project-item${active ? " active" : ""}`}
      data-activity={activity}
      onClick={onSelect}
      onContextMenu={event => {
        event.preventDefault();
        onSelect();
        setCreating(false);
        setMenu({ x: event.clientX, y: event.clientY });
      }}
    >
      {tabCount > 0 ? (
        <button type="button" className={`project-disclosure${expanded ? " expanded" : ""}`}
          aria-label={`${expanded ? "Contraer" : "Expandir"} sesiones de ${project.name}`} aria-expanded={expanded}
          onClick={event => { event.stopPropagation(); onToggleExpanded(); }}>
          <ChevronIcon size={13} />
        </button>
      ) : <span className="project-disclosure-placeholder" />}
      <span className="project-icon" aria-hidden="true"><CampIcon size={18} /></span>
      <span id={activityId} className="sr-only">{activityText}</span>
      <div className="project-info">
        <button type="button" className="project-name project-select tip" aria-label={project.name}
          aria-describedby={activityText ? activityId : undefined}
          data-tip={`${GENERAL_HINT}${activityText ? `\n${activityText}` : ""}`}
          onClick={event => { event.stopPropagation(); if (!active) onSelect(); if (tabCount > 0 && (active || !expanded)) onToggleExpanded(); }}>
          <span className="project-name-text">{project.name}</span>
          {activity !== "idle" && (!expanded || activity === "waiting") && (
            <span className={`project-activity is-${activity}`} aria-hidden="true">
              {activity === "waiting" && <AlertIcon size={12} strokeWidth={2} />}
            </span>
          )}
        </button>
      </div>
      <button type="button" ref={newButtonRef} className="project-menu-btn project-new-btn"
        data-tip="Nuevo chat en General" aria-label="Nuevo chat en General" {...trigger(true)}>
        <PlusIcon size={16} />
      </button>
      <button type="button" ref={menuButtonRef} className="project-menu-btn"
        data-tip="Opciones de General" aria-label="Opciones de General" {...trigger(false)}>
        <EllipsisIcon size={16} />
      </button>
      <DropdownMenu anchor={menu} triggerRef={creating ? newButtonRef : menuButtonRef}
        label={creating ? "Nuevo chat en General" : "Opciones de General"} className="project-context-menu" onClose={() => setMenu(null)}>
        <ProfileMenuItems profiles={profiles} defaultProfileId={defaultProfileId} defaultShortcut={shortcut}
          onOpen={profileId => runAction(() => onQuickOpen(profileId))} />
        <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => runAction(onNewShell)}>
          <span className="context-icon" aria-hidden="true"><TerminalIcon size={16} /></span>Nueva terminal
        </button>
        <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => runAction(onRecover)}>
          <span className="context-icon" aria-hidden="true"><HistoryIcon size={16} /></span>Recuperar chat anterior…
        </button>
        {!creating && <>
          <div className="context-sep" role="separator" />
          <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => runAction(onReveal)}>
            <span className="context-icon" aria-hidden="true"><FolderIcon size={16} /></span>Abrir carpeta de General
          </button>
          <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => runAction(onHide)}>
            <span className="context-icon" aria-hidden="true"><PanelIcon size={16} /></span>Ocultar de la barra lateral
          </button>
        </>}
      </DropdownMenu>
    </div>
  );
}
