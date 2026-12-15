/**
 * Elemento de proyecto en la barra lateral.
 *
 * Fila compacta de carpeta con expansión de sesiones y menú contextual.
 * El nombre se puede editar con doble clic o desde el propio menú.
 */
import { useEffect, useId, useRef, useState } from "react";
import type { FloatingAnchor } from "../hooks/useFloatingPosition";
import type { ReorderButton } from "../hooks/useSidebarReorder";
import type { AgentActivity, LauncherProfile, Project } from "../types";
import { AlertIcon, ChevronIcon, CopyIcon, EllipsisIcon, FolderIcon, HistoryIcon, MapIcon, PencilIcon, PlusIcon, StarIcon, TerminalIcon, TrashIcon } from "./Icons";
import DropdownMenu from "./DropdownMenu";
import ProfileMenuItems from "./ProfileMenuItems";
import ProjectCore from "./ProjectCore";
import { useProjectIcon } from "../projectIcons";

type Props = {
  project: Project;
  profiles: LauncherProfile[];
  active: boolean;
  reorderButton?: ReorderButton;
  tabCount: number;
  activity: AgentActivity;
  expanded: boolean;
  onToggleExpanded: () => void;
  onSelect: () => void;
  onQuickOpen: (profileId: string) => void;
  onWorkflow: () => void;
  onNewShell: () => void;
  onRecover: () => void;
  onReveal: () => void;
  onCopyPath: () => void;
  onRename: (name: string) => void;
  onToggleFavorite: () => void;
  onDelete: (trigger: HTMLElement, returnFocus: HTMLElement | null) => void;
};

export default function ProjectItem({
  project,
  profiles,
  active,
  reorderButton,
  tabCount,
  activity,
  expanded,
  onToggleExpanded,
  onSelect,
  onQuickOpen,
  onWorkflow,
  onNewShell,
  onRecover,
  onReveal,
  onCopyPath,
  onRename,
  onToggleFavorite,
  onDelete,
}: Props) {
  const [menu, setMenu] = useState<FloatingAnchor | null>(null);
  const [creating, setCreating] = useState(false);
  const newButtonRef = useRef<HTMLButtonElement>(null);
  const [editing, setEditing] = useState(false);
  const [draftName, setDraftName] = useState(project.name);
  const menuButtonRef = useRef<HTMLButtonElement | null>(null);
  const logo = useProjectIcon(project.path);
  const [brokenLogo, setBrokenLogo] = useState<string | null>(null);
  const activityId = useId();
  const activityText = activity === "working" ? "Hay un agente trabajando en este proyecto"
    : activity === "waiting" ? "Un agente espera tu respuesta en este proyecto" : "";

  useEffect(() => {
    setDraftName(project.name);
  }, [project.name]);

  const startRename = (): void => {
    setDraftName(project.name);
    setEditing(true);
  };

  const commitRename = (): void => {
    const value = draftName.trim();
    if (value && value !== project.name) onRename(value);
    else setDraftName(project.name);
    setEditing(false);
  };

  const runAction = (action: () => void): void => {
    setMenu(null);
    action();
  };

  return (
    <div
      className={`project-item${active ? " active" : ""}`}
      data-activity={activity}
      onClick={onSelect}
      onContextMenu={(event) => {
        event.preventDefault();
        onSelect();
        setCreating(false);
        setMenu({ x: event.clientX, y: event.clientY });
      }}
    >
      {tabCount > 0 ? (
        <button
          type="button"
          className={`project-disclosure${expanded ? " expanded" : ""}`}
          aria-label={`${expanded ? "Contraer" : "Expandir"} sesiones de ${project.name}`}
          aria-expanded={expanded}
          onClick={(event) => { event.stopPropagation(); onToggleExpanded(); }}
        >
          <ChevronIcon size={13} />
        </button>
      ) : <span className="project-disclosure-placeholder" />}
      <span className={`project-icon${logo && logo !== brokenLogo ? " has-logo" : ""}`} aria-hidden="true" title={activityText || undefined}>
        {/* El icono detectado del proyecto va solo; sin icono, la carpeta con sus estratos. */}
        {logo && logo !== brokenLogo
          ? <img src={logo} alt="" draggable={false} onError={() => setBrokenLogo(logo)} />
          : <ProjectCore seed={project.id} />}
      </span>
      <span id={activityId} className="sr-only">{activityText}</span>

      <div className="project-info">
        {editing ? (
          <input
            className="project-rename-input"
            value={draftName}
            autoFocus
            spellCheck={false}
            onClick={(event) => event.stopPropagation()}
            onChange={(event) => setDraftName(event.currentTarget.value)}
            onBlur={commitRename}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                commitRename();
              } else if (event.key === "Escape") {
                event.preventDefault();
                setDraftName(project.name);
                setEditing(false);
              }
            }}
          />
        ) : (
          <button
            type="button"
            className="project-name project-select tip"
            data-tip={`${project.name}\n${project.path}${activityText ? `\n${activityText}` : ""}\nDoble clic para renombrar${reorderButton ? "\nArrastra para ordenar · Alt + ↑ / ↓" : ""}`}
            aria-label={project.name}
            aria-describedby={activityText ? activityId : undefined}
            {...reorderButton}
            onClick={(event) => { event.stopPropagation(); if (!active) onSelect(); if (tabCount > 0 && (active || !expanded)) onToggleExpanded(); }}
          >
            <span
              className="project-name-text"
              onDoubleClick={(event) => {
                event.stopPropagation();
                startRename();
              }}
            >
              {project.name}
            </span>
            {activity !== "idle" && (!expanded || activity === "waiting") && (
              <span className={`project-activity is-${activity}`} aria-hidden="true">
                {activity === "waiting" && <AlertIcon size={12} strokeWidth={2} />}
              </span>
            )}
            {project.favorite && <span className="project-favorite-mark" aria-label="Favorito"><StarIcon size={11} /></span>}
          </button>
        )}
      </div>

      <button type="button" ref={newButtonRef} className="project-menu-btn project-new-btn"
        aria-expanded={!!menu && creating} aria-haspopup="menu" data-tip="Nueva sesión" aria-label={`Nueva sesión en ${project.name}`}
        onKeyDown={event => {
          if (event.key === "ArrowDown") { event.preventDefault(); setCreating(true); setMenu({ element: event.currentTarget }); }
        }}
        onClick={event => {
          event.stopPropagation();
          setCreating(true);
          setMenu(menu && creating ? null : { element: event.currentTarget });
        }}>
        <PlusIcon size={16} />
      </button>
      <button type="button" ref={menuButtonRef} className="project-menu-btn"
        data-tip="Opciones del proyecto" aria-label={`Opciones de ${project.name}`}
        aria-expanded={!!menu && !creating} aria-haspopup="menu"
        onKeyDown={event => {
          if (event.key === "ArrowDown") { event.preventDefault(); setCreating(false); setMenu({ element: event.currentTarget }); }
        }}
        onClick={event => {
          event.stopPropagation();
          setCreating(false);
          setMenu(menu && !creating ? null : { element: event.currentTarget });
        }}>
        <EllipsisIcon size={16} />
      </button>

      {
        <DropdownMenu
          anchor={menu}
          triggerRef={creating ? newButtonRef : menuButtonRef}
          label={creating ? `Nueva sesión en ${project.name}` : `Opciones de ${project.name}`}
          className="project-context-menu"
          onClose={() => setMenu(null)}
        >
          <ProfileMenuItems profiles={profiles} onOpen={profileId => runAction(() => onQuickOpen(profileId))} />
          <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => runAction(onWorkflow)}>
            <span className="context-icon" aria-hidden="true"><MapIcon size={16} /></span>
            Configurar flujo de agentes…
          </button>
          <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => runAction(onNewShell)}>
            <span className="context-icon" aria-hidden="true"><TerminalIcon size={16} /></span>
            Nueva terminal
          </button>
          <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => runAction(onRecover)}>
            <span className="context-icon" aria-hidden="true"><HistoryIcon size={16} /></span>
            Recuperar chat anterior…
          </button>
          {!creating && <>
          <div className="context-sep" role="separator" />
          <button type="button" role="menuitemcheckbox" tabIndex={-1} className="context-item" aria-checked={!!project.favorite} onClick={() => runAction(onToggleFavorite)}>
            <span className="context-icon" aria-hidden="true"><StarIcon size={16} /></span>
            {project.favorite ? "Quitar de favoritos" : "Añadir a favoritos"}
          </button>
          <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => runAction(onReveal)}>
            <span className="context-icon" aria-hidden="true">
              <FolderIcon size={16} />
            </span>
            Abrir carpeta en el explorador
          </button>
          <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => runAction(onCopyPath)}>
            <span className="context-icon" aria-hidden="true">
              <CopyIcon size={16} />
            </span>
            Copiar ruta
          </button>
          <button
            type="button"
            role="menuitem"
            tabIndex={-1}
            className="context-item"
            onClick={() => runAction(startRename)}
          >
            <span className="context-icon" aria-hidden="true">
              <PencilIcon size={16} />
            </span>
            Renombrar
          </button>
          <div className="context-sep" role="separator" />
          <button type="button" role="menuitem" tabIndex={-1} className="context-item danger" onClick={event => {
            const trigger = event.currentTarget;
            runAction(() => onDelete(trigger, menuButtonRef.current));
          }}>
            <span className="context-icon" aria-hidden="true">
              <TrashIcon size={16} />
            </span>
            Eliminar proyecto
          </button>
          </>}
        </DropdownMenu>
      }
    </div>
  );
}
