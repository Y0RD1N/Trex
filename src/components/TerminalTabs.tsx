/**
 * Una sola cabecera para la sesión abierta. La navegación vive en la sidebar.
 * Los huecos de la barra siguen siendo arrastrables en la ventana de Tauri.
 *
 * Modo inmersivo (`autoHideTopBar`): el contenedor `.bar-slot` pasa a medir 0 y
 * la barra queda flotando sobre el terminal, fuera de la vista. Al acercar el
 * cursor al borde superior baja deslizándose (la detección es por coordenadas,
 * ver `useHoverReveal`), y se esconde de nuevo al alejarlo. Como no ocupa espacio,
 * aparecer y desaparecer nunca redimensiona el terminal; solo activar o
 * desactivar el modo lo hace, una vez y animado. En vista dividida los paneles
 * bajan mientras se ve, también sin cambiar el tamaño de sus terminales.
 * Los tres controles de ventana se ocultan y aparecen con la misma barra.
 */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useHoverReveal } from "../hooks/useHoverReveal";
import { usePresence } from "../hooks/usePresence";
import type { FloatingAnchor } from "../hooks/useFloatingPosition";
import type { AgentNotice, LauncherProfile, Project, TabState } from "../types";
import { AlertIcon, BellIcon, CampIcon, CheckIcon, ChevronIcon, FolderIcon, FolderPlusIcon, GridIcon, HistoryIcon, LayoutIcon, MapIcon, MaximizeIcon, PlusIcon, SearchIcon, SplitIcon, TerminalIcon } from "./Icons";
import type { SplitDirection } from "../splitLayout";
import { sessionTitle } from "../sessionTitle";
import WindowControls from "./WindowControls";
import DropdownMenu from "./DropdownMenu";
import AgentIcon from "./AgentIcon";
import ProfileMenuItems from "./ProfileMenuItems";
import NotificationCenter from "./NotificationCenter";
import VoiceIndicator from "./VoiceIndicator";
import { shortcutLabel, type ShortcutBindings } from "../shortcuts";

/** Alto de la barra en px más el borde de la ventana. */
const TOP_BAR_HEIGHT = 57;

type Props = {
  chatToolsRef?: (host: HTMLDivElement | null) => void;
  tabs: TabState[];
  projects: Project[];
  /** El espacio General, si está a la vista: encabeza el selector. */
  general: Project | null;
  activeProjectId: string | null;
  onNavigate: (projectId: string, tabId?: string) => void;
  onAddProject: () => void;
  activeTabId: string | null;
  projectName: string;
  hasProject: boolean;
  profiles: LauncherProfile[];
  defaultProfileId: string;
  /** Barra oculta hasta acercar el cursor al borde superior. */
  autoHideTopBar: boolean;
  onToggleTopBar: () => void;
  /** Cerrar la ventana la deja en la bandeja (Windows con el ajuste activo). */
  closeToTray: boolean;
  onRevealProject: (() => void) | null;
  onNew: (profileId: string) => void;
  onNewShell: () => void;
  onWorkflow?: () => void;
  onOpenSettings: () => void;
  onOpenProfiles: () => void;
  onCommandPalette: () => void;
  onAttention: () => void;
  waitingCount: number;
  onRecover: () => void;
  onChangeSplit: (direction: SplitDirection | null) => void;
  splitDirection: SplitDirection | null;
  shortcuts: ShortcutBindings;
  notices: AgentNotice[];
  soundEnabled: boolean;
  liveTabIds: Set<string>;
  onOpenNotice: (notice: AgentNotice) => void;
  onMarkNoticesRead: () => void;
  onClearNotices: () => void;
  onToggleSound: () => void;
  onPreviewSound: () => void;
};

export default function TerminalTabs({
  chatToolsRef, projects, general, activeProjectId, onNavigate, onAddProject, tabs, activeTabId, projectName, hasProject, profiles, defaultProfileId,
  autoHideTopBar, onToggleTopBar, closeToTray, onRevealProject, onNew, onNewShell, onWorkflow, onOpenSettings, onOpenProfiles,
  onCommandPalette,onAttention,waitingCount,onRecover,onChangeSplit,splitDirection,shortcuts,
  notices, soundEnabled, liveTabIds, onOpenNotice, onMarkNoticesRead, onClearNotices, onToggleSound, onPreviewSound,
}: Props) {
  const [menu, setMenu] = useState<FloatingAnchor | null>(null);
  const menuButtonRef = useRef<HTMLButtonElement>(null);
  const [layoutMenu, setLayoutMenu] = useState<FloatingAnchor | null>(null);
  const layoutButtonRef = useRef<HTMLButtonElement>(null);
  const optionsRef = useRef<HTMLButtonElement>(null);
  const [noticesMenu, setNoticesMenu] = useState<FloatingAnchor | null>(null);
  const [picker, setPicker] = useState<{ kind: "projects" | "sessions"; element: HTMLButtonElement } | null>(null);
  const projectRef = useRef<HTMLButtonElement>(null);
  const sessionRef = useRef<HTMLButtonElement>(null);
  const current = tabs.find((tab) => tab.id === activeTabId);
  const title = current ? sessionTitle(current) : null;
  const profile = current?.agentTeam ? `${current.agentTeam.master.name} · ${current.agentTeam.workers.length} subagentes`
    : current?.agentRoom ? `${current.agentRoom.planner.agent.profileName} + ${current.agentRoom.executor.agent.profileName}`
    : current?.profileName ?? current?.command;
  const pickerRef = picker?.kind === "projects" ? projectRef : sessionRef;
  const pickerProps = (kind: "projects" | "sessions") => ({
    "aria-expanded": picker?.kind === kind,
    onKeyDown: (event: React.KeyboardEvent<HTMLButtonElement>) => {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setPicker({ kind, element: event.currentTarget });
      }
    },
    onClick: (event: React.MouseEvent<HTMLButtonElement>) => {
      setPicker(picker?.kind === kind ? null : { kind, element: event.currentTarget });
    },
  });
  const fromOptions = (show: (anchor: FloatingAnchor) => void) => {
    if (optionsRef.current) show({ element: optionsRef.current });
  };
  // Al activar el modo se enseña la barra un instante para que se vea adónde va.
  // `openFrom`: la esquina superior izquierda queda para la barra lateral oculta.
  const reveal = useHoverReveal<HTMLDivElement>({
    enabled: autoHideTopBar, edge: "top", extent: TOP_BAR_HEIGHT, openFrom: 28,
    openDelay: 90, closeDelay: 380, introMs: 1400,
    holdOpen: (slot) => {
      if (picker || menu || layoutMenu || noticesMenu || slot.querySelector(':focus-visible, [aria-expanded="true"]')) return true;
      // Las cabeceras de un subagente o de un panel dividido bajan con la barra: mientras el
      // cursor esté en una de las que tiene justo debajo no se esconde, para que sus botones
      // no se muevan al ir a pulsarlos.
      return [...document.querySelectorAll(":is(.native-head, .agent-subchat-head, .split-pane-header):hover")]
        .some(head => head.getBoundingClientRect().top < TOP_BAR_HEIGHT * 2.5);
    },
  });
  const shown = !autoHideTopBar || reveal.revealed;
  const barRef = useRef<HTMLElement>(null);
  // Medir la barra real también cubre el zoom y el ancho de la barra lateral.
  const [roomForTools, setRoomForTools] = useState(false);
  useLayoutEffect(() => {
    const bar = barRef.current;
    if (!bar) return;
    // La zona del botón que vuelve a abrir la barra lateral ocupa parte del padding.
    const style = getComputedStyle(bar);
    setRoomForTools(bar.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight) >= 520);
    const observer = new ResizeObserver(([entry]) => setRoomForTools(entry.contentRect.width >= 520));
    observer.observe(bar);
    return () => observer.disconnect();
  }, []);
  const bar = usePresence(shown ? true : null, 380, barRef);
  const slideShown = !autoHideTopBar || shown && !bar.entering;

  useEffect(() => {
    setMenu(null); setLayoutMenu(null); setPicker(null); setNoticesMenu(null);
  }, [activeProjectId, activeTabId]);

  return (
    <div ref={reveal.ref} className={`bar-slot${autoHideTopBar ? " auto-hide" : ""}${slideShown ? " shown" : ""}`} {...reveal.handlers}>
    <header ref={barRef} className="tabs-bar" data-tauri-drag-region="deep" inert={bar.value === null} aria-hidden={!shown || undefined}>
      <div className="workspace-title" data-tauri-drag-region>
        <button ref={projectRef} type="button" className="workspace-project" aria-haspopup="menu"
          data-tip="Cambiar de proyecto" aria-label={`Cambiar de proyecto · ${projectName}`} {...pickerProps("projects")}>
          <span>{hasProject ? projectName : "Tu espacio"}</span>
        </button>
        {current && <>
          <span className="workspace-divider" aria-hidden="true">/</span>
          <button ref={sessionRef} type="button" className="workspace-session" aria-haspopup="menu"
            data-tip="Perfil y sesiones" aria-label={`Perfil y sesiones · ${title?.label}`} {...pickerProps("sessions")}>
            <span className={current.kind === "claude" ? "workspace-mark claude" : "workspace-mark"} aria-hidden="true">
              {current.agentTeam ? <span className="workspace-team-mark"><AgentIcon kind={current.agentTeam.master.agent.provider} size={12} /><span className="workspace-team-count">+{current.agentTeam.workers.length}</span></span>
                : current.agentRoom ? <span className="workspace-team-mark"><AgentIcon kind={current.agentRoom.planner.agent.provider} size={12} /><AgentIcon kind={current.agentRoom.executor.agent.provider} size={12} /></span>
                : <AgentIcon kind={current.kind} activity={current.exited ? "idle" : current.activity} nativeIndicator={title?.nativeIndicator} />}
            </span>
            <span className="workspace-title-text">{title?.label}</span>
            <ChevronIcon size={13} direction="down" />
          </button>
        </>}
        <DropdownMenu anchor={picker}
          triggerRef={pickerRef} align="start" focusSelected className="workspace-picker" onClose={() => setPicker(null)}
          label={picker?.kind === "projects" ? "Cambiar de proyecto" : "Perfil y sesiones"}>
          {picker?.kind === "projects" ? <>
            {general && <>
              <button type="button" role="menuitemradio" tabIndex={-1} className="context-item" aria-checked={general.id === activeProjectId}
                onClick={() => { setPicker(null); if (general.id !== activeProjectId) onNavigate(general.id); }}>
                <CampIcon size={16} /><span className="picker-label">{general.name}</span>
                {general.id === activeProjectId && <CheckIcon size={14} />}
              </button>
              <div className="context-sep" role="separator" />
            </>}
            {projects.map(project => <button type="button" key={project.id} role="menuitemradio" tabIndex={-1}
              className="context-item" title={project.path} aria-checked={project.id === activeProjectId}
              onClick={() => { setPicker(null); if (project.id !== activeProjectId) onNavigate(project.id); }}>
              <FolderIcon size={16} /><span className="picker-label">{project.name}</span>
              {project.id === activeProjectId && <CheckIcon size={14} />}
            </button>)}
            {projects.length > 0 && <div className="context-sep" role="separator" />}
            <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => { setPicker(null); onAddProject(); }}>
              <FolderPlusIcon size={16} />Nuevo proyecto
            </button>
          </> : <>
            <div className="workspace-picker-heading"><strong>{projectName}</strong>
              {profile && <span title={current?.command ?? undefined}>Perfil activo · {profile}</span>}</div>
            {tabs.map(tab => {
              const item = sessionTitle(tab);
              return <button key={tab.id} type="button" role="menuitemradio" tabIndex={-1} className="context-item"
                title={item.label} aria-checked={tab.id === activeTabId}
                onClick={() => { setPicker(null); onNavigate(tab.projectId, tab.id); }}>
                <AgentIcon kind={tab.kind} size={16} activity={tab.exited ? "idle" : tab.activity} nativeIndicator={item.nativeIndicator} />
                <span className="picker-label">{item.label}</span>{tab.id === activeTabId && <CheckIcon size={14} />}
              </button>;
            })}
            <div className="context-sep" role="separator" />
            <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => { setPicker(null); onRecover(); }}>
              <HistoryIcon size={16} />Recuperar conversación…
            </button>
          </>}
        </DropdownMenu>
      </div>
      {roomForTools && <div ref={chatToolsRef} className="chat-header-slot" />}
      <div className="session-create">
        {splitDirection && <button ref={layoutButtonRef} type="button" className={`icon-btn tip tip-below${splitDirection ? " active" : ""}`} aria-label="Distribución de terminales" data-tip={`Distribución de terminales (${shortcutLabel(shortcuts.toggleSplit)})`} aria-expanded={layoutMenu !== null} aria-haspopup="menu" disabled={!hasProject || tabs.length === 0} onClick={event => { setMenu(null); setLayoutMenu(layoutMenu ? null : { element:event.currentTarget }); }} onKeyDown={event => { if (event.key === "ArrowDown") { event.preventDefault(); setMenu(null); setLayoutMenu({ element:event.currentTarget }); } }}>
          {splitDirection === "grid" ? <GridIcon /> : <LayoutIcon />}
        </button>}
        <DropdownMenu anchor={layoutMenu} triggerRef={layoutMenu && "element" in layoutMenu && layoutMenu.element === optionsRef.current ? optionsRef : layoutButtonRef} label="Distribución de terminales" onClose={() => setLayoutMenu(null)}>
          {([
            { direction:null, label:"Una terminal", icon:<MaximizeIcon size={18} /> },
            { direction:"columns", label:"Dos columnas", icon:<SplitIcon /> },
            { direction:"rows", label:"Dos filas", icon:<SplitIcon rows /> },
            { direction:"grid", label:"Cuatro paneles · 2 × 2", icon:<GridIcon /> },
          ] as const).map(view => <button key={view.direction ?? "single"} type="button" role="menuitemradio" aria-checked={splitDirection === view.direction} tabIndex={-1} className="context-item" onClick={() => { setLayoutMenu(null); onChangeSplit(view.direction); }}>
            <span className="context-icon" aria-hidden="true">{view.icon}</span>{view.label}
          </button>)}
        </DropdownMenu>
        <button
          ref={menuButtonRef}
          type="button"
          className="icon-btn tip tip-below"
          data-tip="Nueva sesión"
          aria-label="Nueva sesión"
          aria-expanded={menu !== null}
          aria-haspopup="menu"
          onKeyDown={event => {
            if (event.key === "ArrowDown") { event.preventDefault(); setMenu({ element: event.currentTarget }); }
          }}
          disabled={!hasProject}
          onClick={event => { setLayoutMenu(null); setMenu(menu ? null : { element: event.currentTarget }); }}
        >
          <PlusIcon size={19} />
        </button>
        {
          <DropdownMenu anchor={menu} triggerRef={menuButtonRef} label="Crear sesión"
            className="session-create-menu" onClose={() => setMenu(null)}>
            <ProfileMenuItems profiles={profiles} defaultProfileId={defaultProfileId} defaultShortcut={shortcuts.newClaudeTab} onOpen={profileId => { setMenu(null); onNew(profileId); }} />
            {onWorkflow && <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => { setMenu(null); onWorkflow(); }}>
              <span className="context-icon" aria-hidden="true"><MapIcon size={16} /></span>Configurar flujo de agentes…
            </button>}
            <div className="context-sep" role="separator" />
            <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => { setMenu(null); onNewShell(); }}>
              <span className="context-icon" aria-hidden="true"><TerminalIcon size={16} /></span>
              Nueva terminal
              <span className="kbd">{shortcutLabel(shortcuts.newShellTab)}</span>
            </button>
            <div className="context-sep" role="separator" />
            <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => {setMenu(null);onRecover();}}>Recuperar conversación…<span className="kbd">{shortcutLabel(shortcuts.recoverSessions)}</span></button>
            <button type="button" role="menuitem" tabIndex={-1} className="context-item" onClick={() => { setMenu(null); onOpenProfiles(); }}>Configurar perfiles…</button>
          </DropdownMenu>
        }
      </div>

      {waitingCount > 0 && <button type="button" className="icon-btn tip tip-below" aria-label="Bandeja de atención"
        data-tip={`${waitingCount} ${waitingCount === 1 ? "chat espera" : "chats esperan"}`} onClick={onAttention}><AlertIcon size={17} /></button>}
      <VoiceIndicator />
      <NotificationCenter anchor={noticesMenu} onAnchor={setNoticesMenu} optionsRef={optionsRef} notices={notices} soundEnabled={soundEnabled} liveTabIds={liveTabIds}
        onOpenSession={onOpenNotice} onMarkRead={onMarkNoticesRead} onClear={onClearNotices}
        onToggleSound={onToggleSound} onPreviewSound={onPreviewSound} />
      <WindowControls menuButtonRef={optionsRef} navigation={[
        { label: "Paleta de comandos", icon: <SearchIcon size={16} />, shortcut: shortcutLabel(shortcuts.commandPalette), action: onCommandPalette },
        { label: "Distribución", icon: <LayoutIcon size={16} />, shortcut: shortcutLabel(shortcuts.toggleSplit),
          disabled: !hasProject || !tabs.length, action: () => fromOptions(setLayoutMenu) },
        { label: "Notificaciones", icon: <BellIcon size={16} />, action: () => fromOptions(setNoticesMenu) },
      ]} onOpenSettings={onOpenSettings} onRevealProject={onRevealProject}
        autoHideTopBar={autoHideTopBar} onToggleTopBar={onToggleTopBar} closeToTray={closeToTray} />
    </header>
    </div>
  );
}
