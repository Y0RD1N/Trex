/**
 * Navegación de proyectos y sesiones, con superficies suaves y búsqueda global.
 *
 * La franja superior es la barra de título de la ventana sin bordes: lleva
 * `data-tauri-drag-region` (solo en contenedores y textos; nunca en botones ni
 * en el input de búsqueda) para poder arrastrar la ventana desde ahí.
 *
 * La barra se puede colapsar (Ctrl+B o el botón de panel de la barra superior):
 * el ancho se anima hasta 0 mientras el contenido se desliza hacia la izquierda,
 * de modo que el área principal queda completa y sin huecos.
 *
 * Colapsada, al acercar el cursor al borde izquierdo reaparece como una capa
 * flotante (`.peek`) por encima del terminal, sin tocar el layout: el terminal no
 * se redimensiona. Se esconde al alejar el cursor; el botón de panel la fija.
 */
import { SubagentBranch, type SubagentSelection } from "./NativeSubagents";
import { useEffect, useRef, useState, type RefObject } from "react";
import { clamp, normalizeText } from "../api";
import { useHoverReveal } from "../hooks/useHoverReveal";
import { usePresence } from "../hooks/usePresence";
import { useSidebarReorder } from "../hooks/useSidebarReorder";
import { shortcutLabel, type ShortcutBindings } from "../shortcuts";
import type { ClaudeInfo, LauncherProfile, Project, TabState } from "../types";
import type { ThemeMode } from "../theme";
import { projectSections } from "../sidebarGroups";
import type { SidebarMove } from "../sidebarOrder";
import type { UpdateKind, UpdateNotice } from "../cliUpdates";
import DropdownMenu from "./DropdownMenu";
import AgentIcon from "./AgentIcon";
import BrandMark from "./BrandMark";
import { AlertIcon, CloseIcon, DownloadIcon, FolderPlusIcon, MoonIcon, PanelIcon, SettingsIcon, SearchIcon, SunIcon } from "./Icons";
import ProjectItem from "./ProjectItem";
import SessionItem from "./SessionItem";
import { sessionLabel } from "../sessionTitle";
import { projectActivity } from "../agentActivity";
import ProjectFilterControl from "./ProjectFilter";
import type { ProjectFilter } from "../projectFilter";

/** Ancho al que vuelve la barra lateral con doble clic en el divisor. */
const DEFAULT_SIDEBAR_WIDTH = 290;

type Props = {
  /** Proyectos ya filtrados por el buscador. */
  projects: Project[];
  allProjects: Project[];
  projectFilter: ProjectFilter;
  onProjectFilterChange: (filter: ProjectFilter) => void;
  activeProjectId: string | null;
  sidebarWidth: number;
  /** Barra lateral oculta: ancho 0 y contenido desvanecido. */
  sidebarCollapsed: boolean;
  claudeInfo: ClaudeInfo | null;
  profiles: LauncherProfile[];
  tabs: TabState[];
  activeTabId: string | null;
  /** Texto del buscador de proyectos. */
  search: string;
  shortcuts: ShortcutBindings;
  /** Modo que está pintado ahora mismo (resuelve "system"). */
  themeMode: ThemeMode;
  /** Campo de búsqueda: el atajo configurado enfoca este input desde App. */
  searchInputRef: RefObject<HTMLInputElement | null>;
  onSearchChange: (value: string) => void;
  onAdd: () => void;
  onSelect: (projectId: string) => void;
  onQuickOpen: (projectId: string, profileId: string) => void;
  onWorkflow: (projectId: string) => void;
  onNewShell: (projectId: string) => void;
  onRecover: (projectId: string) => void;
  onSelectSession: (projectId: string, tabId: string) => void;
  selectedSubagent?: SubagentSelection;
  onSelectSubagent: (projectId: string, choice: SubagentSelection) => void;
  onCloseSession: (tabId: string, trigger: HTMLElement) => void;
  onRenameSession: (tabId: string, name: string) => void;
  onReorder: (move: SidebarMove) => void;
  onRename: (projectId: string, name: string) => void;
  onToggleFavorite: (projectId: string) => void;
  onDelete: (projectId: string, trigger: HTMLElement, returnFocus: HTMLElement | null) => void;
  onReveal: (projectId: string) => void;
  onCopyPath: (path: string) => void;
  onOpenSettings: () => void;
  onToggleTheme: () => void;
  onToggleSidebar: () => void;
  onResize: (width: number) => void;
  /** Versiones nuevas pendientes: Claude Code, Codex, Antigravity y el propio trex (con Trex CLI). */
  updates: UpdateNotice[];
  onUpdate: (id: UpdateKind) => void;
  onDismissUpdate: (id: UpdateKind) => void;
};

export default function Sidebar({
  projects,
  allProjects,
  projectFilter,
  onProjectFilterChange,
  activeProjectId,
  sidebarWidth,
  sidebarCollapsed,
  claudeInfo,
  profiles,
  tabs,
  activeTabId,
  search,
  shortcuts,
  themeMode,
  searchInputRef,
  onSearchChange,
  onAdd,
  onSelect,
  onQuickOpen,
  onWorkflow,
  onNewShell,
  onRecover,
  onSelectSession,
  selectedSubagent,
  onSelectSubagent,
  onCloseSession,
  onRenameSession,
  onReorder,
  onRename,
  onToggleFavorite,
  onDelete,
  onReveal,
  onCopyPath,
  onOpenSettings,
  onToggleTheme,
  onToggleSidebar,
  onResize,
  updates,
  onUpdate,
  onDismissUpdate,
}: Props) {
  const [updatesOpen, setUpdatesOpen] = useState<{ element: HTMLElement } | null>(null);
  const updatesButton = useRef<HTMLButtonElement>(null);
  // Sin avisos no hay botón: el panel se cierra con él.
  useEffect(() => { if (!updates.length) setUpdatesOpen(null); }, [updates.length]);
  const [dragging, setDragging] = useState(false);
  const reorder = useSidebarReorder(onReorder);
  // Al abrir la app todas las carpetas empiezan contraídas.
  const [expandedProjects, setExpandedProjects] = useState<Set<string>>(new Set());
  const restoredTab = useRef(false);
  const onResizeRef = useRef(onResize);
  onResizeRef.current = onResize;
  // Escribir en el buscador o renombrar una sesión mantiene la capa abierta.
  const reveal = useHoverReveal<HTMLElement>({
    enabled: sidebarCollapsed, edge: "left", extent: sidebarWidth + 1,
    openDelay: 70, closeDelay: 340,
    holdOpen: (aside) => {
      const active = document.activeElement;
      return reorder.dragging || active instanceof HTMLInputElement && aside.contains(active);
    },
  });
  const peek = sidebarCollapsed && reveal.revealed;
  const slideRef = useRef<HTMLDivElement>(null);
  const slide = usePresence(!sidebarCollapsed || peek ? true : null, 320, slideRef);
  // Prepare the retained content before exposing its compositor layer. During
  // exit it stays paintable until the slide has actually finished.
  const peekShown = peek && !slide.entering;

  const expandProject = (projectId: string): void => {
    setExpandedProjects((previous) => previous.has(projectId) ? previous : new Set(previous).add(projectId));
  };

  // Los atajos pueden activar sesiones de carpetas contraídas; la sesión que se
  // restaura al abrir la app no despliega su carpeta.
  useEffect(() => {
    if (!activeTabId || !activeProjectId) return;
    if (!restoredTab.current) { restoredTab.current = true; return; }
    expandProject(activeProjectId);
  }, [activeTabId, activeProjectId]);

  const toggleProject = (projectId: string): void => {
    setExpandedProjects((previous) => {
      const next = new Set(previous);
      if (next.has(projectId)) next.delete(projectId);
      else next.add(projectId);
      return next;
    });
  };

  // Arrastre del divisor: el ancho sigue al puntero y se limita a un rango útil.
  useEffect(() => {
    if (!dragging) return;
    const onMove = (event: PointerEvent): void => {
      onResizeRef.current(clamp(Math.round(event.clientX), 180, 520));
    };
    const onUp = (): void => setDragging(false);
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    document.body.classList.add("dragging-sidebar");
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      document.body.classList.remove("dragging-sidebar");
    };
  }, [dragging]);

  const claudeMissing = claudeInfo !== null && !claudeInfo.found;
  const goesToLight = themeMode === "dark";
  const themeTitle = goesToLight
    ? `Cambiar a modo claro (${shortcutLabel(shortcuts.toggleTheme)})`
    : `Cambiar a modo oscuro (${shortcutLabel(shortcuts.toggleTheme)})`;
  const query = search.trim();
  const noResults = projects.length === 0 && query.length > 0;

  return (
    <aside
      id="workspace-sidebar"
      ref={reveal.ref}
      className={`sidebar${sidebarCollapsed ? " collapsed" : ""}${peekShown ? " peek" : ""}${sidebarWidth <= 220 ? " compact" : ""}`}
      style={{ width: sidebarCollapsed ? 0 : sidebarWidth }}
      {...reveal.handlers}
    >
      <div ref={slideRef} className="sidebar-clip" style={{ width: sidebarWidth }}>
      <div className="sidebar-inner" style={{ width: sidebarWidth }} inert={slide.value === null} aria-hidden={(sidebarCollapsed && !peek) || undefined}>
        <div className="sidebar-top" data-tauri-drag-region="deep">
          <header className="sidebar-header" data-tauri-drag-region>
            <span className="sidebar-brand" aria-hidden="true" data-tauri-drag-region>
              <BrandMark size={28} />
            </span>
            <span className="sidebar-identity" data-tauri-drag-region>
              <span className="sidebar-name" data-tauri-drag-region>trex</span>
              <span className="sidebar-caption" data-tauri-drag-region>
                {allProjects.length === 0 ? "sin proyectos" : `${allProjects.length} ${allProjects.length === 1 ? "proyecto" : "proyectos"}`}
              </span>
            </span>
            <button type="button" className="icon-btn sidebar-collapse tip tip-below"
              aria-label={peek ? "Fijar barra lateral" : "Ocultar barra lateral"}
              data-tip={`${peek ? "Fijar" : "Ocultar"} barra lateral (${shortcutLabel(shortcuts.toggleSidebar)})`}
              aria-controls="workspace-sidebar" aria-expanded={!sidebarCollapsed} onClick={onToggleSidebar}>
              <PanelIcon size={17} />
            </button>
          </header>
        </div>

        <div className="sidebar-search">
          <div className="search-field">
            <span className="search-icon" aria-hidden="true">
              <SearchIcon size={15} />
            </span>
            <input
              ref={searchInputRef}
              className="search-input"
              type="text"
              value={search}
              placeholder="Buscar…"
              spellCheck={false}
              aria-label="Buscar proyectos y sesiones"
              onChange={(event) => onSearchChange(event.currentTarget.value)}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.preventDefault();
                  onSearchChange("");
                  event.currentTarget.blur();
                }
              }}
            />
            {search.length === 0 && (
              <span className="kbd search-kbd" aria-hidden="true">
                {shortcutLabel(shortcuts.focusSearch)}
              </span>
            )}
          </div>
        </div>

        <ProjectFilterControl projects={allProjects} value={projectFilter} activeProjectId={activeProjectId} onChange={onProjectFilterChange} />

        <span className="sr-only" role="status">{reorder.announcement}</span>
        <nav className="project-list" aria-label="Proyectos y sesiones" onDragOver={reorder.clearInsertion}
          onDragLeave={event => {
            if (!(event.relatedTarget instanceof Node) || !event.currentTarget.contains(event.relatedTarget)) reorder.clearInsertion();
          }}>
          {projectSections(projects).map(section => <section key={section.id} className="sidebar-project-section" aria-label={section.label}>
          <div className="sidebar-section-label"><span>{section.label}</span><span>{section.projects.length}</span></div>
          {section.projects.map((project, index) => {
            const sessions = tabs.filter((tab) => tab.projectId === project.id);
            const expanded = query.length > 0 || expandedProjects.has(project.id);
            const needle = normalizeText(query);
            const matchesProject = normalizeText(project.name).includes(needle) || normalizeText(project.path).includes(needle);
            const visibleSessions = matchesProject ? sessions : sessions.filter((tab) => normalizeText(sessionLabel(tab)).includes(needle));
            const projectNeighbor = (position: number) => {
              const neighbor = section.projects[position];
              return neighbor ? { id: neighbor.id, label: neighbor.name } : undefined;
            };
            const projectOrder = reorder.row({ kind: "project", group: section.id, id: project.id, label: project.name },
              projectNeighbor(index - 1), projectNeighbor(index + 1));
            const sessionNeighbor = (position: number) => {
              const neighbor = visibleSessions[position];
              return neighbor ? { id: neighbor.id, label: sessionLabel(neighbor) } : undefined;
            };
            return (
              <div className="project-group" key={project.id} {...projectOrder.target}>
                <ProjectItem
                  project={project}
                  reorderButton={projectOrder.button}
                  active={project.id === activeProjectId}
                  tabCount={sessions.length}
                  activity={projectActivity(sessions)}
                  expanded={expanded}
                  onToggleExpanded={() => toggleProject(project.id)}
                  onSelect={() => onSelect(project.id)}
                  profiles={profiles}
                  onQuickOpen={profileId => {
                    onQuickOpen(project.id, profileId);
                    expandProject(project.id);
                    if (peek) reveal.hide();
                  }}
                  onWorkflow={() => {
                    onWorkflow(project.id);
                    if (peek) reveal.hide();
                  }}
                  onNewShell={() => {
                    onNewShell(project.id);
                    expandProject(project.id);
                    if (peek) reveal.hide();
                  }}
                  onRecover={() => {
                    onRecover(project.id);
                    if (peek) reveal.hide();
                  }}
                  onReveal={() => onReveal(project.id)}
                  onCopyPath={() => onCopyPath(project.path)}
                  onRename={(name) => onRename(project.id, name)}
                  onToggleFavorite={() => onToggleFavorite(project.id)}
                  onDelete={(trigger, returnFocus) => onDelete(project.id, trigger, returnFocus)}
                />
                {visibleSessions.length > 0 && (
                  <div className={`project-sessions${expanded ? " expanded" : ""}`}
                    inert={!expanded} aria-hidden={!expanded || undefined}
                    aria-label={`Sesiones de ${project.name}`}>
                    <div className="project-sessions-clip"><div className="project-sessions-inner">
                    {visibleSessions.map((tab, sessionIndex) => (
                      <SubagentBranch key={tab.id} tab={tab}
                        selected={tab.id === activeTabId && project.id === activeProjectId ? selectedSubagent : undefined}
                        select={choice => { onSelectSubagent(project.id, choice); if (peek) reveal.hide(); }}
                        renderChat={(branchToggle, branchCount) => <SessionItem
                        tab={tab}
                        branchToggle={branchToggle}
                        branchCount={branchCount}
                        reorder={reorder.row({ kind: "session", group: project.id, id: tab.id, label: sessionLabel(tab) },
                          sessionNeighbor(sessionIndex - 1), sessionNeighbor(sessionIndex + 1))}
                        number={sessions.indexOf(tab) + 1}
                        active={tab.id === activeTabId && project.id === activeProjectId && selectedSubagent?.tab !== tab.id}
                        onSelect={() => {
                          onSelectSession(project.id, tab.id);
                          if (peek) reveal.hide();
                        }}
                        onClose={trigger => onCloseSession(tab.id, trigger)}
                        onRename={(name) => onRenameSession(tab.id, name)}
                      />} />
                    ))}
                    </div></div>
                  </div>
                )}
              </div>
            );
          })}
          </section>)}

          {noResults && (
            <div className="sidebar-empty sidebar-empty-centered">
              Sin resultados para «{query}»{projectFilter.mode !== "all" ? " en esta vista." : "."}
              <button type="button" className="sidebar-filter-reset" onClick={() => onSearchChange("")}>Limpiar búsqueda</button>
            </div>
          )}

          {projects.length === 0 && !noResults && (
            <div className="sidebar-empty">
              {allProjects.length === 0 ? "Todavía no hay proyectos. Añade una carpeta para empezar."
                : projectFilter.mode === "favorites" ? "Aún no tienes favoritos. Marca un proyecto con una estrella para verlo aquí."
                : "No has seleccionado proyectos. Abre el filtro y elige los que quieres ver."}
              {allProjects.length > 0 && <button type="button" className="sidebar-filter-reset"
                onClick={() => onProjectFilterChange({ ...projectFilter, mode: "all" })}>Mostrar todos los proyectos</button>}
            </div>
          )}
        </nav>

        <footer className="sidebar-footer">
          {claudeMissing && (
            <div
              className="claude-warn"
              title={claudeInfo?.hint ?? "Claude Code no está instalado o no se encuentra en el PATH"}
            >
              <span className="claude-warn-icon" aria-hidden="true">
                <AlertIcon size={13} />
              </span>
              <span className="claude-warn-text">Claude Code no detectado</span>
            </div>
          )}

          <div className="sidebar-footer-row">
            <button
              type="button"
              className="icon-btn sidebar-footer-control sidebar-add tip"
              data-tip="Añadir proyecto"
              aria-label="Añadir proyecto"
              onClick={onAdd}
            >
              <FolderPlusIcon size={17} />
              <span>{sidebarWidth < 260 ? "Nuevo" : "Nuevo proyecto"}</span>
            </button>
            {updates.length > 0 && <>
              <button ref={updatesButton} type="button" className="icon-btn sidebar-footer-control sidebar-updates tip"
                data-tip={updates.length === 1 ? `Actualización: ${updates[0].name}` : `${updates.length} actualizaciones`}
                aria-label={updates.length === 1 ? `Hay una actualización: ${updates[0].name}` : `Hay ${updates.length} actualizaciones`}
                aria-expanded={updatesOpen !== null} aria-haspopup="dialog"
                onClick={event => setUpdatesOpen(updatesOpen ? null : { element: event.currentTarget })}>
                <DownloadIcon size={18} strokeWidth={1.7} /><span aria-hidden="true">{updates.length}</span>
              </button>
              <DropdownMenu anchor={updatesOpen} triggerRef={updatesButton} label="Actualizaciones" role="dialog" align="start"
                className="updates-menu" onClose={() => setUpdatesOpen(null)}>
                <div className="updates-menu-head">Actualizaciones</div>
                {updates.map(update => (
                  <div key={update.id} className={`cli-update${update.error ? " has-error" : ""}`} role="status" title={update.error ?? undefined}>
                    <span className="cli-update-icon" aria-hidden="true"><AgentIcon kind={update.id} size={14} /></span>
                    <div className="cli-update-body">
                      <div className="cli-update-head">
                        <strong>{update.name}</strong>
                        {!update.updating && <button type="button" className="cli-update-close tip" data-tip="Ahora no"
                          aria-label={`No actualizar ${update.name} ahora`} onClick={() => onDismissUpdate(update.id)}>
                          <CloseIcon size={12} />
                        </button>}
                      </div>
                      <div className="cli-update-row">
                        <small>{update.updating ? "Actualizando…" : update.error ? "No se pudo actualizar" : `${update.installed ?? "?"} → ${update.latest ?? "?"}`}</small>
                        <button type="button" className="cli-update-action" disabled={update.updating} data-menu-autofocus={update === updates[0] || undefined}
                          aria-label={`${update.action} ${update.name} a la ${update.latest}`} onClick={() => onUpdate(update.id)}>
                          {update.updating ? <span className="cli-update-spinner" aria-hidden="true" /> : update.error ? "Reintentar" : update.action}
                        </button>
                      </div>
                    </div>
                  </div>
                ))}
              </DropdownMenu>
            </>}
            <button
              type="button"
              className="icon-btn sidebar-footer-control sidebar-theme tip"
              data-tip={`${goesToLight ? "Modo claro" : "Modo oscuro"} (${shortcutLabel(shortcuts.toggleTheme)})`}
              aria-label={themeTitle}
              onClick={onToggleTheme}
            >
              {goesToLight ? <SunIcon size={19} strokeWidth={1.7} /> : <MoonIcon size={19} strokeWidth={1.7} />}
            </button>
            <button
              type="button"
              className="icon-btn sidebar-footer-control tip"
              data-tip={`Ajustes (${shortcutLabel(shortcuts.toggleSettings)})`}
              aria-label="Ajustes"
              onClick={onOpenSettings}
            >
              <SettingsIcon size={19} strokeWidth={1.7} />
            </button>
          </div>
        </footer>
      </div>
      </div>

      <div
        className={`sidebar-resizer${dragging ? " dragging" : ""}`}
        role="separator"
        aria-orientation="vertical"
        aria-label="Redimensionar barra lateral"
        title="Arrastra para cambiar el ancho"
        onPointerDown={(event) => {
          event.preventDefault();
          setDragging(true);
        }}
        onDoubleClick={() => onResize(DEFAULT_SIDEBAR_WIDTH)}
      />
    </aside>
  );
}
