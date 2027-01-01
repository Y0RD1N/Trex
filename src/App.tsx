/**
 * App: layout principal y orquestación de todo el estado de trex.
 *
 *   sidebar (proyectos)  +  área principal (pestañas + terminales)
 *
 * Responsabilidades: carga y persistencia de la configuración, gestión de
 * proyectos y pestañas, atajos de teclado, detección de Claude Code,
 * restauración de la sesión anterior y las confirmaciones de la app (mediante
 * el sistema de diálogos propio, montado en el proveedor de la raíz).
 */
import { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState, type SetStateAction } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { invoke } from "@tauri-apps/api/core";
import { openFolder } from "./sharedFiles";
import { useWorktrees } from "./hooks/useWorktrees";
import { availableWorktree } from "./worktrees";
import {
  DEFAULT_CONFIG,
  DEFAULT_SETTINGS,
  PROJECT_COLORS,
  clamp,
  deriveProjectName,
  detectClaude as detectClaudeCode,
  detectCodex,
  formatError,
  generalFolder,
  getAppInfo,
  loadConfig,
  restoreConfigBackup,
  newProjectId,
  newSessionId,
  normalizePath,
  normalizeConfig,
  normalizeText,
  ptyKill,
  prepareHandoff,
  saveConfig,
} from "./api";
import { useShortcuts } from "./hooks/useShortcuts";
import { shortcutLabel } from "./shortcuts";
import { useWindowFrame } from "./hooks/useWindowFrame";
import { usePresence } from "./hooks/usePresence";
import { waitForMotion } from "./motion";
import { applyTheme, getThemeMode, onThemeChange, type ThemeMode } from "./theme";
import type {
  AppConfig,
  AgentActivity,
  AgentNotice,
  AgentProvider,
  AgentNoticeKind,
  AppInfo,
  ClaudeInfo,
  LauncherProfile,
  PersistedTab,
  Project,
  Settings,
  Conversation,
  TabKind,
  TabState,
} from "./types";
import ClaudeBanner from "./components/ClaudeBanner";
import DialogProvider, { useDialog } from "./components/DialogProvider";
import { configFailure, recoverConfig } from "./configRecovery";
import { GENERAL_ID, GENERAL_NAME, isGeneral, landingProject, userProjects, withGeneral, withoutGeneral } from "./general";
import { lazyComponent } from "./lazyComponent";
import { NativeSubagentView, type SubagentSelection } from "./components/NativeSubagents";
import Sidebar from "./components/Sidebar";
import TerminalTabs from "./components/TerminalTabs";
import type { TerminalViewProps } from "./components/TerminalView";
import ChatView, { type ChatViewProps } from "./components/ChatView";
import AgentRoomView from "./components/AgentRoomView";
import ErrorBoundary from "./components/ErrorBoundary";
import Toast from "./components/Toast";
import { useVoiceCall } from "./hooks/useVoiceCall";

const NO_PROJECTS: Project[] = [];
const LAUNCHER_INACTIVE = ["openProject"] as const;
import TooltipProvider from "./components/TooltipProvider";
import ImageViewerProvider from "./components/ImageViewer";
import FileViewerProvider from "./components/FileViewer";
import ProjectHome from "./components/ProjectHome";
import { sessionLabel } from "./sessionTitle";
import { onServerStatus, serverChats, serverStatus, startServer } from "./engine";
import { mergeAway, projectsAfterAway, type Away } from "./serverChat";
import { useStableCallback } from "./hooks/useStableCallback";
import { remoteBridge } from "./remoteBridge";
import { filterProjects, includeAddedProject, normalizeProjectFilter, shelfOf, type ProjectFilter } from "./projectFilter";
import { moveWithinGroup, type SidebarMove } from "./sidebarOrder";
import WelcomeScreen from "./components/WelcomeScreen";
import { defaultProfile, launchForProfile, profilesForInstallation, restoreLaunch } from "./profiles";
import { automaticChatTurns, defaultChangeChat, persist, projectChatsStore, projectKey, projectRequestAssign, projectRequestFinish, projectRequestPrepareProject, projectRequestWorkspace, projectRequestsStore, type ProjectRequest } from "./projectRequests";
import { applyDesign } from "./visualDesign";
import { syncWindowMaterial } from "./windowMaterial";
import { applyTimeFormat } from "./timeFormat";
import { agentPermissionOptions, defaultAgentPermission, validAgentPermission } from "./agentPermissions";
import type { ClipboardContent } from "./paste";
import { canResume, conversationTab, listProfileConversations, resumedLaunch, validAcpId, validConversationId } from "./conversations";
import { codexChatSupported } from "./codexChat";
import { EFFORT_LEVELS, modelDescription, modelName, normalizeEffortChoice, normalizeModelChoice } from "./chatState";
import { loadProfileModels } from "./profileModels";
import type { RemoteCatalog, RemoteRequestAction } from "./remoteProtocol";
import { showDesktopNotice } from "./desktopNotifications";
import { noticeLabel } from "./agentNotices";
import { createSplitLayout, replaceSplitPane, splitPaneStyle, visibleSplit, type SplitDirection, type SplitLayout } from "./splitLayout";
import SplitDivider from "./components/SplitDivider";
import SplitPaneHeader from "./components/SplitPaneHeader";
import AgentIcon from "./components/AgentIcon";
import { PanelIcon, TerminalIcon } from "./components/Icons";
import FeatureDialog from "./components/FeatureDialog";
import HandoffDialog, { handoffTargetReason } from "./components/HandoffDialog";
import { normalizeHandoffReference, sanitizeHandoffInstruction, type HandoffContext, type HandoffReference, type PreparedHandoff } from "./handoff";
import type { WorkflowRequest } from "./components/AgentWorkflowDialog";
import { IMPLEMENTATION_INSTRUCTION, normalizeAgentWorkflow, restoreAgentWorkflow, type AgentWorkflow, type WorkflowAgent } from "./agentWorkflow";
import { claudePlanningArgs } from "./workflowSafety";
import { normalizeAgentRoom, restoreAgentRoom, type AgentRoom, type RoomRole } from "./agentRoom";
import { normalizeAgentTeam, restoreAgentTeam, teamConfigurationText, type AgentTeam, type TeamMember } from "./agentTeam";
import AgentTeamView from "./components/AgentTeamView";
import type { TeamRequest, TeamMemberChoice } from "./components/AgentTeamDialog";
import { readQueuedMessages } from "./api";
import { endChromeSession } from "./browserConnection";
import { sanitizeHandoffText } from "./handoff";
import { IS_WINDOWS } from "./platform";
import { reportTrayActivity, trayActivity } from "./tray";
import type { PaletteCommand } from "./commandPalette";
import { addLauncherRoot, launcherProfileId } from "./projectLauncher";
import { useNotificationSound } from "./hooks/useNotificationSound";
import { useCliUpdates } from "./hooks/useCliUpdates";
import { useAccountUsageUpkeep } from "./hooks/useAccountUsage";
import { requestUsagePanel } from "./accountUsageStore";
import type { CliId, UpdateKind, UpdateNotice } from "./cliUpdates";
import { useAgentUpdates } from "./hooks/useAgentUpdates";
import { useChromeBridge } from "./hooks/useChromeBridge";
import { searchHistory, searchWorkspace, type ChatJump, type MessageMatch, type WorkspaceSection } from "./chatWorkspace";
// Ajustes, paleta y diálogos poco frecuentes: en su propio fragmento (ver lazyComponent).
const SettingsPanel = lazyComponent(() => import("./components/SettingsPanel"));
const CommandPalette = lazyComponent(() => import("./components/CommandPalette"));
const ChatWorkspaceDialog = lazyComponent(() => import("./components/ChatWorkspaceDialog"));
const RecoverConversations = lazyComponent(() => import("./components/RecoverConversations"));
const UsageDialog = lazyComponent(() => import("./components/UsageDialog"));
const AgentWorkflowDialog = lazyComponent(() => import("./components/AgentWorkflowDialog"));
const ProjectLauncher = lazyComponent(() => import("./components/ProjectLauncher"));
const OfficeView = lazyComponent(() => import("./office/OfficeView"));
// Solo con las preguntas entre proyectos encendidas (Ajustes → Proyectos); apagadas, ni se descarga.
const ProjectRequestsHost = lazy(() => import("./components/ProjectRequestsHost"));
const TerminalView = lazy(() => import("./components/TerminalView"));

// El PTY ya esperaba a la primera visita. Carga también xterm entonces y
// conserva la terminal al cambiar de pestaña, incluso en una vista dividida.
function TerminalTab(props: TerminalViewProps) {
  const opened = useRef(false);
  if (props.visible) opened.current = true;
  if (!opened.current) return null;
  return <ErrorBoundary scope="view">
    <Suspense fallback={<span className="loader" role="status" aria-label="Abriendo terminal" />}>
      <TerminalView {...props} />
    </Suspense>
  </ErrorBoundary>;
}

/** Información de Claude usada cuando la detección no puede ejecutarse. */
const CLAUDE_INFO_FALLBACK: ClaudeInfo = {
  found: false,
  path: null,
  version: null,
  source: null,
  hint: null,
  candidates: [],
};

/** Crea una pestaña nueva aplicando los ajustes vigentes. */
const buildTab = (
  projectId: string,
  kind: TabKind,
  subtitle: string,
  settings: Settings,
  profile: LauncherProfile | null = null,
): TabState => {
  return {
    conversationId: null,
    chatMode: null,
    chatModel: null,
    chatEffort: null,
    id: newSessionId(),
    projectId,
    kind,
    subtitle,
    ...launchForProfile(settings, profile),
    exited: false,
    exitCode: null,
    oscTitle: null,
    activity: "idle",
    createdAt: Date.now(),
  };
};

/** Una pestaña de la sesión anterior, con el mismo proyecto, comando y conversación. */
const restoreTab = (tab: PersistedTab, settings: Settings): TabState => {
  const launch = restoreLaunch(tab, settings);
  return { ...buildTab(tab.projectId, launch.command ? tab.kind : "shell", tab.subtitle, settings), ...launch, id: tab.id ?? newSessionId(), conversationId: tab.conversationId ?? null,
    chatMode: tab.chatMode ?? null, chatModel: tab.chatModel ?? null, chatEffort: tab.chatEffort ?? null, workspace: tab.workspace, handoff: tab.handoff ?? null, handoffRestored: !!tab.handoff?.pending,
    workflow: restoreAgentWorkflow(tab.workflow), agentRoom: restoreAgentRoom(tab.agentRoom), agentTeam: restoreAgentTeam(tab.agentTeam) };
};

function SessionChat({ room, agentTeam, onTeamChange, onRoomChange, trexInstalled, selectedTeamMember, onCloseTeamMember, ...props }: ChatViewProps & { room?: AgentRoom | null; agentTeam?: AgentTeam | null; trexInstalled: boolean; selectedTeamMember?: string; onCloseTeamMember?: () => void; onRoomChange: (room: AgentRoom) => void; onTeamChange: (team: AgentTeam) => void }) {
  if (!trexInstalled && (props.provider === "trex" || room?.planner.agent.provider === "trex" || room?.executor.agent.provider === "trex" || agentTeam?.workers.some(member => member.agent.provider === "trex"))) {
    return <div className="project-home"><div className="project-home-content"><h2>Este chat utiliza Trex CLI</h2><p>Activa «Instalar Trex CLI» en el instalador para recuperar sus conexiones API. El historial y los perfiles se conservan. Puedes abrir Claude o Codex desde Nueva sesión.</p></div></div>;
  }
  return <ErrorBoundary scope="view">
    {agentTeam ? <AgentTeamView {...props} team={agentTeam} onTeamChange={onTeamChange} selectedMember={selectedTeamMember} onCloseSelectedMember={onCloseTeamMember} /> : room ? <AgentRoomView {...props} room={room} onRoomChange={onRoomChange} /> : <ChatView {...props} />}
  </ErrorBoundary>;
}

const usesChatView = (tab: TabState): tab is TabState & { kind: AgentProvider } =>
  tab.kind !== "shell" && (tab.kind !== "codex" || codexChatSupported(tab.args));

/**
 * Primer mensaje de un chat abierto desde el móvil: espera a que el chat se monte y su cola
 * esté lista. Devuelve un aviso si no se pudo (el chat queda abierto igualmente).
 */
async function sendWhenReady(session: string, text: string): Promise<string | null> {
  const deadline = Date.now() + 20_000;
  let reason = "";
  while (Date.now() < deadline) {
    if (remoteBridge.has(session)) {
      try {
        await remoteBridge.run(session, { kind: "send", text, files: [] });
        return null;
      } catch (error) {
        reason = formatError(error);
        // Solo se reintenta mientras la sesión arranca; cualquier otro error se informa ya.
        if (!/cargando/i.test(reason)) break;
      }
    }
    await new Promise(resolve => setTimeout(resolve, 300));
  }
  return `El chat se abrió, pero no se pudo enviar el primer mensaje (${reason || "la sesión tardó demasiado en arrancar"}). Escríbelo desde el chat.`;
}

function AppShell() {
  useWindowFrame();
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [tabs, setTabsState] = useState<TabState[]>([]);
  const tabsRef = useRef<TabState[]>([]);
  // Las notificaciones del proceso y las transiciones pueden llegar en el mismo lote de React.
  // Todas las escrituras pasan por el mismo espejo para conservar sus cambios acumulados.
  const setTabs = useCallback((action: SetStateAction<TabState[]>) => {
    const next = typeof action === "function" ? action(tabsRef.current) : action;
    tabsRef.current = next;
    setTabsState(next);
  }, []);
  const [notices, setNotices] = useState<AgentNotice[]>([]);
  const noticeIdRef = useRef(0);
  const closingTabIdsRef = useRef(new Set<string>());
  const playNotificationSound = useNotificationSound(config?.ui.notificationSound ?? true);
  const liveTabIds = useMemo(() => new Set(tabs.map(tab => tab.id)), [tabs]);
  const [chatToolsHost, setChatToolsHost] = useState<HTMLDivElement | null>(null);
  const [activeTabId, setActiveTabId] = useState<string | null>(null);
  const [selectedSubagent, setSelectedSubagent] = useState<SubagentSelection>();
  const subagentTrigger = useRef<HTMLElement | null>(null);
  const [expandedPaneId, setExpandedPaneId] = useState<string | null>(null);
  const [claudeInfo, setClaudeInfo] = useState<ClaudeInfo | null>(null);
  const [codexInfo, setCodexInfo] = useState<ClaudeInfo | null>(null);
  const [trexInstalled, setTrexInstalled] = useState(false);
  const [trexChecked, setTrexChecked] = useState(false);
  const trexInstalledRef = useRef(false);
  const [settingsInitialSection, setSettingsInitialSection] = useState<"appearance" | "profiles">("appearance");
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  /** La vista «Oficina» tapa el área de trabajo; cualquier paso hacia un chat o un proyecto la cierra. */
  const [officeOpen, setOfficeOpen] = useState(false);
  /** Proyecto pulsado en la barra lateral con la oficina abierta: la cámara va a su planta. */
  const [officeVisit, setOfficeVisit] = useState<{ project: string } | null>(null);
  useEffect(() => {
    let current = true;
    void invoke<boolean>("trex_cli_installed").then(installed => {
      if (current) { trexInstalledRef.current = installed; setTrexInstalled(installed); }
    }).catch(() => { if (current) { trexInstalledRef.current = false; setTrexInstalled(false); } })
      .finally(() => { if (current) setTrexChecked(true); });
    return () => { current = false; };
  }, [settingsOpen]);
  const [paletteOpen,setPaletteOpen] = useState(false);
  const [launcherOpen,setLauncherOpen] = useState(false);
  const [usageOpen,setUsageOpen] = useState(false);
  // El uso vive en la pestaña «Uso» del chat; sin un chat a la vista, en su ventana.
  const openUsage = useCallback(() => { if (!requestUsagePanel()) setUsageOpen(true); }, []);
  const [recoveryProject,setRecoveryProject] = useState<Project | null>(null);
  const [workspaceSection, setWorkspaceSection] = useState<WorkspaceSection | null>(null);
  const [chatJump, setChatJump] = useState<{ session: string; jump: ChatJump } | null>(null);
  const workspaceSurfaceRef = useRef<HTMLDivElement>(null);
  const workspacePresence = usePresence(workspaceSection, 160, workspaceSurfaceRef);
  const [handoffDialog, setHandoffDialog] = useState<{ context: HandoffContext; prepared: PreparedHandoff | null; loading: boolean; error: string | null } | null>(null);
  const [handoffSubmitting, setHandoffSubmitting] = useState(false);
  const handoffGeneration = useRef(0);
  const handoffSubmittingRef = useRef(false);
  const handoffSurfaceRef = useRef<HTMLDivElement>(null);
  const [workflowProject, setWorkflowProject] = useState<Project | null>(null);
  const workflowSourceRef = useRef<{ context: HandoffContext; itemIds: string[] } | null>(null);
  const [workflowSubmitting, setWorkflowSubmitting] = useState(false);
  const [workflowError, setWorkflowError] = useState<string | null>(null);
  const workflowSurfaceRef = useRef<HTMLDivElement>(null);
  const workflowStartingRef = useRef(false);
  const workflowTransfersRef = useRef(new Set<string>());
  const [imagePreview,setImagePreview] = useState<{ image: Extract<ClipboardContent,{kind:"image"}>; tabId:string; resolve:(paste:boolean)=>void } | null>(null);
  const imagePreviewRef = useRef(imagePreview); imagePreviewRef.current = imagePreview;
  const previewImage = useCallback((image: Extract<ClipboardContent,{kind:"image"}>,tabId:string): Promise<boolean> => new Promise(resolve => {
    imagePreviewRef.current?.resolve(false);
    const preview = { image, tabId, resolve };
    imagePreviewRef.current = preview;
    setImagePreview(preview);
  }),[]);
  const dismissImage = useCallback((paste:boolean) => { imagePreviewRef.current?.resolve(paste); imagePreviewRef.current = null; setImagePreview(null); },[]);
  useEffect(() => () => { imagePreviewRef.current?.resolve(false); },[]);
  const settingsSurfaceRef = useRef<HTMLDivElement>(null);
  const paletteSurfaceRef = useRef<HTMLDivElement>(null);
  const launcherSurfaceRef = useRef<HTMLDivElement>(null);
  const usageSurfaceRef = useRef<HTMLDivElement>(null);
  const recoverySurfaceRef = useRef<HTMLDivElement>(null);
  const imagePreviewSurfaceRef = useRef<HTMLDivElement>(null);
  const settingsPresence = usePresence(settingsOpen ? true : null, 160, settingsSurfaceRef);
  const palettePresence = usePresence(paletteOpen ? true : null, 160, paletteSurfaceRef);
  const launcherPresence = usePresence(launcherOpen ? true : null, 160, launcherSurfaceRef);
  const usagePresence = usePresence(usageOpen ? true : null, 160, usageSurfaceRef);
  const recoveryPresence = usePresence(recoveryProject, 160, recoverySurfaceRef);
  const handoffPresence = usePresence(handoffDialog, 160, handoffSurfaceRef);
  const workflowPresence = usePresence(workflowProject, 160, workflowSurfaceRef);
  const imagePreviewPresence = usePresence(imagePreview, 160, imagePreviewSurfaceRef);
  const shownImagePreview = imagePreviewPresence.value;
  const [bannerDismissed, setBannerDismissed] = useState(false);
  const [toast, setToast] = useState<{ id: number; message: string } | null>(null);
  /** Modo realmente pintado (resuelve "system" con la preferencia del equipo). */
  const [themeMode, setThemeMode] = useState<ThemeMode>(() => getThemeMode());
  /** Texto del buscador de proyectos (filtra por nombre y por ruta). */
  const [search, setSearch] = useState("");
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  // Espejos de estado para usarlos desde callbacks estables.
  const configRef = useRef<AppConfig | null>(null);
  configRef.current = config;
  const activeTabIdRef = useRef<string | null>(activeTabId);
  activeTabIdRef.current = activeTabId;

  const loadedRef = useRef(false);
  /** Falso cuando la configuración no se pudo leer y la persona eligió no escribir nada encima. */
  const saveAllowedRef = useRef(true);
  const restoredRef = useRef(false);
  const [workspaceReady, setWorkspaceReady] = useState(false);
  const projectWorktrees = useWorktrees(config, tabs, workspaceReady);
  const toastIdRef = useRef(0);

  /** Sistema de diálogos propio (sustituye a los nativos del sistema). */
  const dialog = useDialog();

  // El toast se autogestiona (entrada, espera y fundido); aquí solo lo lanzamos.
  const showToast = useCallback((message: string) => {
    toastIdRef.current += 1;
    setToast({ id: toastIdRef.current, message });
  }, []);

  /** Lleva el foco al buscador de proyectos desde cualquier sitio. */
  const focusSearch = useCallback(() => {
    setConfig((prev) => prev ? { ...prev, ui: { ...prev.ui, sidebarCollapsed: false } } : prev);
    const input = searchInputRef.current;
    if (!input) return;
    requestAnimationFrame(() => { input.focus(); input.select(); });
  }, []);

  // --- Carga inicial ---------------------------------------------------------

  useEffect(() => {
    let cancelled = false;

    // Sin su carpeta la app arranca igual, solo que sin el espacio General.
    const general = generalFolder().catch((error: unknown) => {
      console.warn("general_folder falló:", formatError(error));
      return null;
    });
    void (async () => {
      let loaded: AppConfig | null;
      try {
        loaded = await loadConfig();
      } catch (error) {
        console.warn("load_config falló:", formatError(error));
        // La app espera sin configuración (y sin guardar nada) hasta que la persona decide.
        const recovery = await recoverConfig(configFailure(error), { confirm: dialog.confirm, load: loadConfig, restore: restoreConfigBackup });
        if (cancelled) return;
        loaded = recovery.config;
        saveAllowedRef.current = recovery.save;
        if (!recovery.save) showToast("Esta sesión no guardará cambios en la configuración.");
      }
      const generalPath = await general;
      if (cancelled) return;
      const normalized = withGeneral(normalizeConfig(loaded ?? DEFAULT_CONFIG), generalPath);
      setConfig(normalized);
      loadedRef.current = true;
      applyTheme(
        normalized.settings.appearance,
        normalized.settings.theme || DEFAULT_SETTINGS.theme,
        normalized.settings.colorScheme,
        { hue: normalized.settings.surfaceHue, tint: normalized.settings.surfaceTint },
      );
      applyDesign(normalized.settings);
      applyTimeFormat(normalized.settings.timeFormat);
    })();

    void (async () => {
      try {
        const info = await getAppInfo();
        if (!cancelled) setAppInfo(info);
      } catch (error) {
        console.warn("app_info falló:", formatError(error));
      }
    })();

    void (async () => {
      try {
        const info = await detectClaudeCode();
        if (!cancelled) setClaudeInfo(info);
      } catch (error) {
        console.warn("detect_claude falló:", formatError(error));
        if (!cancelled) setClaudeInfo(CLAUDE_INFO_FALLBACK);
      }
    })();
    void detectCodex().then(info => { if (!cancelled) setCodexInfo(info); })
      .catch(() => { if (!cancelled) setCodexInfo(CLAUDE_INFO_FALLBACK); });

    return () => {
      cancelled = true;
    };
  }, [showToast]);

  const redetectClaude = useCallback(() => {
    setCodexInfo(null);
    void detectCodex().then(setCodexInfo).catch(() => setCodexInfo(CLAUDE_INFO_FALLBACK));
    void (async () => {
      setClaudeInfo(null);
      try {
        setClaudeInfo(await detectClaudeCode());
      } catch (error) {
        console.warn("detect_claude falló:", formatError(error));
        setClaudeInfo(CLAUDE_INFO_FALLBACK);
      }
    })();
  }, []);

  // Comprobación silenciosa (sin vaciar lo mostrado) para saber la versión instalada.
  const refreshCliInfo = useCallback(async () => {
    const [claude, codex] = await Promise.all([detectClaudeCode().catch(() => null), detectCodex().catch(() => null)]);
    if (claude) setClaudeInfo(claude);
    if (codex) setCodexInfo(codex);
  }, []);
  const cliUpdates = useCliUpdates({ claude: claudeInfo, codex: codexInfo }, refreshCliInfo);
  // El uso de las cuentas se lee en segundo plano: la pestaña «Uso» abre con datos.
  useAccountUsageUpkeep(config?.settings ?? null, appInfo ? appInfo.homeDir || "/" : null);
  const { update: runCliUpdate, dismiss: dismissCliUpdate } = cliUpdates;
  const updateCli = useCallback((id: CliId) => {
    void runCliUpdate(id).then(showToast, (error: unknown) => showToast(formatError(error)));
  }, [runCliUpdate, showToast]);
  // Antigravity y el propio trex (con Trex CLI) se comprueban aparte; todos van a la misma lista.
  useChromeBridge();
  const agentUpdates = useAgentUpdates(appInfo?.version ?? null, trexInstalled);
  const { run: runAgentUpdate, dismiss: dismissAgentUpdate } = agentUpdates;
  const pendingUpdates: UpdateNotice[] = [
    ...[cliUpdates.status.claude, cliUpdates.status.codex]
      .filter(status => status.updating || (status.available && !status.dismissed))
      .map(status => ({ id: status.id, name: status.name, installed: status.installed, latest: status.latest, updating: status.updating, error: status.error, action: "Actualizar" })),
    ...agentUpdates.notices,
  ];
  const runUpdate = useCallback((id: UpdateKind) => {
    if (id === "claude" || id === "codex") updateCli(id);
    else void runAgentUpdate(id).then(showToast, (error: unknown) => showToast(formatError(error)));
  }, [updateCli, runAgentUpdate, showToast]);
  const dismissUpdate = useCallback((id: UpdateKind) => {
    if (id === "claude" || id === "codex") dismissCliUpdate(id);
    else dismissAgentUpdate(id);
  }, [dismissCliUpdate, dismissAgentUpdate]);

  const openSettings = useCallback(() => { setSettingsInitialSection("appearance"); setSettingsOpen(true); }, []);
  const openProfiles = useCallback(() => { setSettingsInitialSection("profiles"); setSettingsOpen(true); }, []);

  // --- Persistencia (con debounce) --------------------------------------------

  /** Primer cambio aún sin guardar y si el último guardado falló. */
  const pendingSaveRef = useRef<number | null>(null);
  const saveFailedRef = useRef(false);

  // Títulos OSC y códigos de salida son estado transitorio. Solo los campos
  // restaurables deben reprogramar la escritura del archivo de configuración.
  const persistedTabsKey = JSON.stringify(tabs.map<PersistedTab>((tab) => ({
    id:tab.id,
    projectId: tab.projectId,
    kind: tab.kind,
    subtitle: tab.subtitle,
    conversationId:tab.conversationId,
    chatMode: tab.chatMode,
    chatModel: tab.chatModel ?? null,
    chatEffort: tab.chatEffort ?? null,
    workspace: tab.workspace,
    handoff: normalizeHandoffReference(tab.handoff),
    workflow: normalizeAgentWorkflow(tab.workflow),
    agentRoom: normalizeAgentRoom(tab.agentRoom),
    agentTeam: normalizeAgentTeam(tab.agentTeam),
    launch: { profileId: tab.profileId, profileName: tab.profileName, command: tab.command, args: tab.args,
      shell: tab.shell, launchMode: tab.launchMode, env: tab.env },
  })));
  useEffect(() => {
    if (!config || !loadedRef.current || !restoredRef.current || !saveAllowedRef.current) return;
    const payload = withoutGeneral({
      ...config,
      ui: {
        ...config.ui,
        lastTabs: JSON.parse(persistedTabsKey) as PersistedTab[],
      },
    });
    // Con cambios seguidos se guarda igualmente: como mucho 2 s después del primero.
    const since = pendingSaveRef.current ?? Date.now();
    pendingSaveRef.current = since;
    const timer = window.setTimeout(() => {
      pendingSaveRef.current = null;
      void saveConfig(payload)
        .then(() => { saveFailedRef.current = false; })
        .catch((error: unknown) => {
          console.warn("save_config falló:", formatError(error));
          // Se avisa una vez: si no, las pestañas y sus conversaciones se perderían en silencio al cerrar.
          if (!saveFailedRef.current) showToast(`No se pudieron guardar las pestañas: ${formatError(error)}`);
          saveFailedRef.current = true;
        });
    }, Math.max(0, Math.min(400, since + 2000 - Date.now())));
    return () => window.clearTimeout(timer);
  }, [config, persistedTabsKey, showToast]);

  // Tema y acento se aplican en vivo cuando cambia la configuración y, si la
  // apariencia es "system", también cuando el sistema cambia de modo.
  useEffect(() => { if (config) applyTimeFormat(config.settings.timeFormat); }, [config?.settings.timeFormat]);
  useEffect(() => {
    if (!config) return;
    applyTheme(config.settings.appearance, config.settings.theme || DEFAULT_SETTINGS.theme, config.settings.colorScheme,
      { hue: config.settings.surfaceHue, tint: config.settings.surfaceTint });
  }, [config?.settings.appearance, config?.settings.theme, config?.settings.colorScheme, config?.settings.surfaceHue, config?.settings.surfaceTint]);
  useEffect(() => {
    if (config) applyDesign(config.settings);
  }, [config?.settings.terminalRadius, config?.settings.terminalMargin, config?.settings.terminalBorder, config?.settings.autoHideScrollbars, config?.settings.motion, config?.settings.glass, config?.settings.materialTint]);
  // Mica (Windows 11) sigue al ajuste guardado; el tema claro/oscuro lo sigue solo.
  useEffect(() => {
    if (config) syncWindowMaterial(config.settings.glass, config.settings.windowBackdrop);
  }, [config?.settings.glass, config?.settings.windowBackdrop]);

  // El icono sol/luna del pie de la sidebar refleja el modo realmente pintado.
  useEffect(() => onThemeChange(setThemeMode), []);

  // --- Restauración de la sesión anterior --------------------------------------

  // Con el servidor de este equipo activado, primero se sabe qué hicieron sus chats sin la ventana.
  const [serverAway, setServerAway] = useState<{ away: Away | null } | null>(null);
  const applyProjects = useCallback((away: Away): void => {
    setConfig(previous => {
      const projects = previous && projectsAfterAway(previous.projects, away);
      return previous && projects && projects !== previous.projects ? { ...previous, projects } : previous;
    });
  }, []);
  const returnToServer = useStableCallback((away: Away) => {
    const current = configRef.current;
    if (!current) return;
    applyProjects(away);
    const projects = projectsAfterAway(current.projects, away);
    const ids = new Set(tabsRef.current.map(tab => tab.id));
    const opened = away.chats.filter(chat => !ids.has(chat.id ?? "") && projects.some(project => project.id === chat.projectId));
    if (opened.length || away.closed.length) setTabs(previous => [
      ...previous.filter(tab => !away.closed.includes(tab.id)), ...opened.map(chat => restoreTab(chat, current.settings))]);
  });
  useEffect(() => {
    let cancelled = false;
    void startServer(returnToServer).catch(error => { showToast(`No se pudo saber qué hicieron tus chats: ${formatError(error)}`); return null; })
      .then(away => { if (!cancelled) setServerAway({ away }); });
    return () => { cancelled = true; };
  }, [returnToServer, showToast]);
  useEffect(() => onServerStatus(() => {
    const { state, error } = serverStatus();
    if (state === "failed") showToast(`Los chats nuevos se abren en trex: ${error ?? "el servidor de este equipo no está en marcha."}`);
  }), [showToast]);

  useEffect(() => {
    if (!config || !trexChecked || !serverAway || restoredRef.current) return;
    restoredRef.current = true;
    // Publish the workspace together with its restored tabs, never in between.
    setWorkspaceReady(true);

    const settings = config.settings;
    const { away } = serverAway;
    const validIds = new Set((away ? projectsAfterAway(config.projects, away) : config.projects).map((project) => project.id));
    const requested =
      config.ui.activeProjectId && validIds.has(config.ui.activeProjectId)
        ? config.ui.activeProjectId
        : null;
    const fallbackProjectId = requested ?? landingProject(config.projects);

    const setActiveProject = (projectId: string): void => {
      setConfig((prev) =>
        prev
          ? {
              ...prev,
              ui: { ...prev.ui, activeProjectId: projectId, lastProjectId: projectId },
            }
          : prev,
      );
    };

    if (fallbackProjectId) setActiveProject(fallbackProjectId);
    if (away) applyProjects(away);
    const saved = mergeAway(config.ui.lastTabs ?? [], away, settings.restoreOnStart);
    for (const id of saved.close) serverChats.close(id);
    if (!settings.restoreOnStart && !saved.tabs.length) return;

    const persisted = saved.tabs.filter(
      (tab) => validIds.has(tab.projectId) && tab.subtitle,
    );

    if (persisted.length > 0) {
      // Recrea las pestañas de la sesión anterior (mismo proyecto y comando).
      const restored = persisted.map((tab) => restoreTab(tab, settings));
      setTabs(restored);
      // Proyecto activo: el persistido si tiene pestañas restauradas; si no, el de la primera.
      const preferredProject =
        fallbackProjectId && restored.some((tab) => tab.projectId === fallbackProjectId)
          ? fallbackProjectId
          : restored[0].projectId;
      const savedSplit = config.ui.splitLayouts[preferredProject];
      const preferredTab =
        restored.find((tab) => tab.projectId === preferredProject && tab.id === savedSplit?.panes.find(id => id !== null)) ??
        restored.find((tab) => tab.projectId === preferredProject) ?? restored[0];
      setActiveTabId(preferredTab.id);
      setActiveProject(preferredProject);
      return;
    }

    if (fallbackProjectId && settings.restoreOnStart) {
      const profile = settings.autoRunClaude ? defaultProfile({ ...settings, profiles: profilesForInstallation(settings, trexInstalledRef.current) }) : null;
      const tab = buildTab(fallbackProjectId, profile?.provider ?? "shell", profile?.name ?? "shell", settings, profile);
      setTabs([tab]);
      setActiveTabId(tab.id);
    }
  }, [config, trexChecked, serverAway, applyProjects]);

  // --- Coherencia de proyecto activo y pestañas --------------------------------

  useEffect(() => {
    if (!config) return;
    const exists = config.projects.some((project) => project.id === config.ui.activeProjectId);
    if (!exists) {
      const first = landingProject(config.projects, tabsRef.current);
      if (first !== config.ui.activeProjectId) {
        setConfig((prev) =>
          prev
            ? {
                ...prev,
                ui: {
                  ...prev.ui,
                  activeProjectId: first,
                  lastProjectId: first ?? prev.ui.lastProjectId,
                },
              }
            : prev,
        );
      }
      if (first === null) setActiveTabId(null);
    }
  }, [config]);

  const activeProjectId = config?.ui.activeProjectId ?? null;

  const projectTabs = useMemo(
    () => (activeProjectId ? tabs.filter((tab) => tab.projectId === activeProjectId) : []),
    [tabs, activeProjectId],
  );
  const split = visibleSplit(activeProjectId ? config?.ui.splitLayouts[activeProjectId] ?? null : null,projectTabs.map(tab => tab.id),activeTabId);
  const paneExpanded = expandedPaneId === activeTabId && !!split?.panes.includes(expandedPaneId);
  const displayedSplit = paneExpanded ? null : split;
  const updateSplit = useCallback((layout: SplitLayout | null) => {
    setConfig(previous => {
      if (!previous?.ui.activeProjectId) return previous;
      const splitLayouts = { ...previous.ui.splitLayouts };
      if (layout) splitLayouts[previous.ui.activeProjectId] = layout; else delete splitLayouts[previous.ui.activeProjectId];
      return { ...previous,ui:{ ...previous.ui,splitLayouts } };
    });
  },[]);
  const changeSplit = useCallback((direction: SplitDirection | null) => {
    const current = configRef.current, active = activeTabIdRef.current;
    if (!current?.ui.activeProjectId || !active) return;
    const ids = tabsRef.current.filter(tab => tab.projectId === current.ui.activeProjectId).map(tab => tab.id);
    if (!ids.includes(active)) return;
    setOfficeOpen(false);
    setExpandedPaneId(null);
    const previous = visibleSplit(current.ui.splitLayouts[current.ui.activeProjectId] ?? null,ids,active);
    updateSplit(direction ? createSplitLayout(direction, ids, active, previous) : null);
  },[updateSplit]);
  const toggleSplit = useCallback(() => changeSplit(split ? null : "columns"), [changeSplit,split]);
  const focusOtherPane = useCallback(() => {
    if (!split) return;
    const ids = split.panes.filter((id): id is string => id !== null);
    const index = ids.indexOf(activeTabIdRef.current ?? "");
    setOfficeOpen(false);
    if (ids.length) setActiveTabId(ids[(index + 1) % ids.length]);
  },[split]);
  const splitKey = JSON.stringify(split);
  useEffect(() => {
    if (split && activeProjectId && JSON.stringify(config?.ui.splitLayouts[activeProjectId]) !== splitKey) updateSplit(split);
  },[splitKey,activeProjectId,updateSplit]);

  // Si la pestaña activa no es del proyecto visible, activamos la última suya.
  useEffect(() => {
    if (projectTabs.length === 0) return;
    if (!projectTabs.some((tab) => tab.id === activeTabId)) {
      setActiveTabId(projectTabs[projectTabs.length - 1].id);
    }
  }, [projectTabs, activeTabId]);

  // --- Proyectos ---------------------------------------------------------------

  const activateProject = useCallback((projectId: string) => {
    setExpandedPaneId(null);
    setConfig((prev) =>
      prev
        ? { ...prev, ui: { ...prev.ui, activeProjectId: projectId, lastProjectId: projectId } }
        : prev,
    );
    const savedPanes = configRef.current?.ui.splitLayouts[projectId]?.panes;
    const lastTab = [...tabsRef.current].reverse().find(tab => tab.projectId === projectId && savedPanes?.includes(tab.id)) ??
      [...tabsRef.current].reverse().find(tab => tab.projectId === projectId);
    if (lastTab) setActiveTabId(lastTab.id);
  }, []);
  const selectProject = useCallback((projectId: string) => {
    setOfficeOpen(false);
    activateProject(projectId);
  }, [activateProject]);
  /** Un clic en un proyecto de la barra lateral: con la oficina abierta no se sale de ella, se va a su planta. */
  const pickProject = useCallback((projectId: string) => {
    if (!officeOpen) { selectProject(projectId); return; }
    activateProject(projectId);
    setOfficeVisit({ project: projectId });
  }, [officeOpen, activateProject, selectProject]);

  /** Chats anteriores de un proyecto: el de la barra lateral en el que se pidió o el activo. */
  const openRecovery = useCallback((projectId?: string) => {
    const current = configRef.current;
    const project = current?.projects.find(item => item.id === (projectId ?? current.ui.activeProjectId));
    if (project) setRecoveryProject(project);
  }, []);

  const addProject = useCallback(async () => {
    const trigger = document.activeElement instanceof HTMLElement ? document.activeElement.closest<HTMLElement>("button") : null;
    let selected: string | null = null;
    try {
      selected = await open({
        directory: true,
        multiple: false,
        title: "Selecciona la carpeta del proyecto",
      });
    } catch (error) {
      void dialog.alert({
        trigger,
        title: "No se pudo abrir el selector de carpetas",
        message: "Comprueba los permisos del sistema e inténtalo de nuevo.",
        detail: formatError(error),
      });
      return;
    }
    if (typeof selected !== "string" || !selected) return;

    const path = selected;
    const existing = configRef.current?.projects.find(
      (project) => normalizePath(project.path) === normalizePath(path),
    );
    if (existing) {
      selectProject(existing.id);
      showToast(`Ese proyecto ya está en la lista: ${existing.name}`);
      return;
    }

    const projects = userProjects(configRef.current?.projects ?? []);
    const project: Project = {
      id: newProjectId(),
      name: deriveProjectName(path),
      path,
      color: PROJECT_COLORS[projects.length % PROJECT_COLORS.length],
      createdAt: Date.now(),
      lastOpenedAt: null,
    };
    setConfig((prev) =>
      prev
        ? {
            ...prev,
            projects: [...prev.projects, project],
            ui: { ...prev.ui, activeProjectId: project.id, lastProjectId: project.id,
              projectFilter: includeAddedProject(prev.ui.projectFilter, project.id) },
          }
        : prev,
    );
    showToast(`Proyecto añadido: ${project.name}`);
  }, [dialog, selectProject, showToast]);

  const renameProject = useCallback((projectId: string, name: string) => {
    const clean = name.trim();
    if (!clean) return;
    setConfig((prev) =>
      prev
        ? {
            ...prev,
            projects: prev.projects.map((project) =>
              project.id === projectId ? { ...project, name: clean } : project,
            ),
          }
        : prev,
    );
  }, []);

  const toggleFavorite = useCallback((projectId: string) => {
    setConfig(previous => previous ? { ...previous, projects: previous.projects.map(project => project.id === projectId ? { ...project, favorite: !project.favorite } : project) } : previous);
  }, []);

  const reorderSidebar = useCallback((move: SidebarMove) => {
    if (move.kind === "project") {
      setConfig(previous => {
        if (!previous) return previous;
        const projects = moveWithinGroup(previous.projects, move, project => !!project.favorite);
        return projects === previous.projects ? previous : { ...previous, projects };
      });
    } else {
      setTabs(previous => moveWithinGroup(previous, move, tab => tab.projectId));
    }
  }, [setTabs]);

  const setProjectFilter = useCallback((filter: ProjectFilter) => {
    setConfig(previous => previous ? { ...previous, ui: { ...previous.ui,
      projectFilter: normalizeProjectFilter(filter, previous.projects) } } : previous);
  }, []);

  const deleteProject = useCallback(async (projectId: string, trigger: HTMLElement, returnFocus: HTMLElement | null) => {
    const project = configRef.current?.projects.find((item) => item.id === projectId);
    if (!project) return;

    const ok = await dialog.confirm({
      trigger,
      returnFocus,
      title: `Eliminar «${project.name}»`,
      message: "Se quitará el proyecto de la lista y se cerrarán sus pestañas abiertas.",
      detail: "La carpeta del proyecto no se modifica: solo desaparece de trex.",
      confirmLabel: "Eliminar",
      cancelLabel: "Cancelar",
      tone: "danger",
    });
    if (!ok) return;

    // Termina los procesos del proyecto antes de quitarlo de la lista.
    const closingTabs = tabsRef.current.filter((item) => item.projectId === projectId);
    for (const tab of closingTabs) closingTabIdsRef.current.add(tab.id);
    for (const tab of closingTabs) {
      try {
        await ptyKill(tab.id);
      } catch {
        /* la sesión ya no existía */
      }
      endChromeSession(tab.id);
    }

    const remainingTabs = tabsRef.current.filter((tab) => tab.projectId !== projectId);
    tabsRef.current = remainingTabs;
    for (const tab of closingTabs) closingTabIdsRef.current.delete(tab.id);
    setTabs(remainingTabs);
    if (!remainingTabs.some((tab) => tab.id === activeTabIdRef.current)) {
      const nextActive =
        remainingTabs.length > 0 ? remainingTabs[remainingTabs.length - 1].id : null;
      activeTabIdRef.current = nextActive;
      setActiveTabId(nextActive);
    }

    setConfig((prev) => {
      if (!prev) return prev;
      const projects = prev.projects.filter((item) => item.id !== projectId);
      const nextActive =
        prev.ui.activeProjectId === projectId
          ? landingProject(projects, remainingTabs)
          : prev.ui.activeProjectId;
      return {
        ...prev,
        projects,
        ui: { ...prev.ui, activeProjectId: nextActive, lastProjectId: nextActive,
          projectFilter: normalizeProjectFilter(prev.ui.projectFilter, projects) },
      };
    });
  }, [dialog]);

  const revealProject = useCallback(
    (projectId: string) => {
      const project = configRef.current?.projects.find((item) => item.id === projectId);
      if (!project) return;
      void openFolder(project.path).catch((error: unknown) => {
        showToast(`No se pudo abrir la carpeta: ${formatError(error)}`);
      });
    },
    [showToast],
  );

  const copyPath = useCallback(
    (path: string) => {
      void navigator.clipboard
        .writeText(path)
        .then(() => showToast("Ruta copiada al portapapeles"))
        .catch(() => showToast("No se pudo copiar la ruta"));
    },
    [showToast],
  );

  // --- Pestañas ---------------------------------------------------------------

  // `background`: la pestaña se abre sin cambiar de proyecto ni de pestaña (el chat que trex abre para un encargo).
  const openTab = useCallback((projectId: string, profileId: string | null, conversation?: Conversation, handoff?: HandoffReference, model?: string | null, workflow?: AgentWorkflow, room?: AgentRoom, team?: AgentTeam, background = false, delegated?: {
    id: string; title: string; source?: TabState; workspace?: string;
  }) => {
    const currentConfig = configRef.current;
    if (!currentConfig) return;
    const settings = currentConfig.settings;
    if (!currentConfig.projects.some((project) => project.id === projectId)) return;

    const profile = profileId ? profilesForInstallation(settings, trexInstalledRef.current).find(item => item.id === profileId) : null;
    if (profileId && !profile && !workflow) return;
    if (delegated?.source && profile?.provider !== delegated.source.kind) return;
    const sameKind = tabsRef.current.filter(
      (tab) => tab.projectId === projectId && tab.profileId === (profile?.id ?? null),
    );
    const base = profile?.name ?? "shell";
    const subtitle =
      sameKind.length === 0 ? base : `${base} ${sameKind.length + 1}`;

    const tab = buildTab(projectId, profile?.provider ?? "shell", subtitle, settings, profile ?? null);
    if (team) {
      Object.assign(tab, team.master.agent.launch);
      tab.agentTeam = team; tab.kind = team.master.agent.provider; tab.subtitle = "Equipo delegado";
      tab.chatModel = team.master.agent.model; tab.chatEffort = team.master.agent.effort ?? null;
      tab.chatMode = "plan"; tab.conversationId = team.master.conversationId;
    }
    if (room) {
      tab.agentRoom = room;
      tab.subtitle = "Chat de equipo";
      tab.chatModel = room.planner.agent.model;
      tab.chatEffort = room.planner.agent.effort ?? null;
    }
    if (workflow) {
      const stage = workflow.role === "planner" ? workflow.planner : workflow.executor;
      Object.assign(tab, stage.launch);
      tab.kind = stage.provider;
      tab.workflow = workflow;
      tab.chatModel = stage.model;
      tab.chatEffort = stage.effort ?? null;
      tab.chatMode = workflow.role === "planner" ? "plan" : stage.provider === "claude" ? "acceptEdits" : "auto";
      tab.handoff = handoff;
      tab.subtitle = `${workflow.role === "planner" ? "Plan" : "Implementación"} · ${stage.profileName}`;
    }
    if (handoff && profile && !workflow) {
      tab.handoff = handoff;
      tab.chatModel = normalizeModelChoice(model);
      tab.subtitle = `${profile.name} · continuación de ${handoff.sourceLabel}`;
    } else if (model && profile && !workflow && !team && !room) {
      // Un chat nuevo con el modelo elegido (desde el control remoto).
      tab.chatModel = normalizeModelChoice(model);
    }
    if (conversation && profile) {
      // El chat retoma la conversación por su id; la terminal necesita la opción en el comando.
      const chat = profile.provider !== "codex" || codexChatSupported(tab.args);
      if (!chat) Object.assign(tab,resumedLaunch(tab,profile.provider,conversation.id));
      tab.conversationId = conversation.id; tab.subtitle = conversation.title;
    }
    if (delegated) {
      tab.id = delegated.id;
      tab.subtitle = delegated.title;
      tab.workspace = delegated.workspace;
      const source = delegated.source;
      if (source && usesChatView(source)) {
        tab.chatMode = source.chatMode ?? currentConfig.ui.chatModes?.[source.kind] ?? defaultAgentPermission(source.kind);
        tab.chatModel = source.chatModel ?? null;
        tab.chatEffort = source.chatEffort ?? null;
        tab.chatFast = source.chatFast ?? null;
        Object.assign(tab, { command: source.command, args: source.args, shell: source.shell,
          launchMode: source.launchMode, env: source.env });
      }
    }
    // Actualiza el espejo al instante para numerar bien aperturas seguidas.
    const nextTabs = [...tabsRef.current, tab];
    tabsRef.current = nextTabs;
    if (background) { setTabs(nextTabs); return tab.id; }
    setOfficeOpen(false);
    activeTabIdRef.current = tab.id;
    setTabs(nextTabs);
    setActiveTabId(tab.id);
    setConfig((prev) =>
      prev
        ? {
            ...prev,
            projects: prev.projects.map((project) =>
              project.id === projectId ? { ...project, lastOpenedAt: Date.now() } : project,
            ),
            ui: { ...prev.ui, activeProjectId: projectId, lastProjectId: projectId },
          }
        : prev,
    );
    return tab.id;
  }, []);

  // Modo llamada: las órdenes habladas abren proyectos y sesiones por el mismo camino que la interfaz.
  const openVoiceSession = useCallback((projectId: string): string | null => {
    const settings = configRef.current?.settings;
    if (!settings) return null;
    return openTab(projectId, defaultProfile({ ...settings, profiles: profilesForInstallation(settings, trexInstalledRef.current) }).id) ?? null;
  }, [openTab]);
  const activeVoiceChat = projectTabs.some(tab => tab.id === activeTabId && usesChatView(tab)) ? activeTabId : null;
  useVoiceCall({ projects: config?.projects ?? NO_PROJECTS, activeProjectId, activeSessionId: activeVoiceChat,
    selectProject, openSession: openVoiceSession, notify: showToast,
    profiles: () => {
      const settings = configRef.current?.settings;
      return settings ? profilesForInstallation(settings, trexInstalledRef.current)
        .filter(p => p.provider !== "codex" || codexChatSupported(p.args))
        .map(({ id, name, provider }) => ({ id, name, provider })) : [];
    },
    openAgent: (project, profile) => openTab(project, profile, undefined, undefined, undefined, undefined, undefined, undefined, true) ?? null,
    searchChats: async (projectId, query) => {
      const current = configRef.current;
      const project = current?.projects.find(p => p.id === projectId);
      if (!current || !project) return [];
      const profiles = profilesForInstallation(current.settings, trexInstalledRef.current);
      const [indexed, archived] = await Promise.all([searchWorkspace(query),
        searchHistory(query, profiles, [project], current.settings.shell).catch(() => [])]);
      return [...indexed, ...archived];
    },
  });

  // --- General ----------------------------------------------------------------------

  /** Chat nuevo fuera de los proyectos, con el perfil predeterminado. */
  const openGeneralChat = useCallback(() => {
    const current = configRef.current;
    if (!current) return;
    if (!current.projects.some(project => isGeneral(project.id))) { showToast("No se pudo preparar la carpeta de General. Reinicia trex para volver a intentarlo."); return; }
    setSearch("");
    openTab(GENERAL_ID, defaultProfile({ ...current.settings, profiles: profilesForInstallation(current.settings, trexInstalledRef.current) }).id);
  }, [openTab, showToast]);

  /** Quita su fila de la barra lateral. Los chats abiertos siguen y el atajo y la paleta la traen de vuelta. */
  const hideGeneral = useCallback(() => {
    const current = configRef.current;
    if (!current) return;
    setConfig(previous => previous ? { ...previous, settings: { ...previous.settings, showGeneral: false } } : previous);
    const next = landingProject(current.projects, tabsRef.current);
    if (!isGeneral(current.ui.activeProjectId)) showToast("General está oculto. Puedes volver a mostrarlo en Ajustes › Proyectos.");
    else if (next && !isGeneral(next)) { selectProject(next); showToast("General está oculto. Puedes volver a mostrarlo en Ajustes › Proyectos."); }
    else showToast("General se ocultará cuando abras un proyecto: ahora es lo único que tienes.");
  }, [selectProject, showToast]);

  // --- Lanzador de proyectos ------------------------------------------------------

  /**
   * Abre la carpeta con un agente: si aún no es un proyecto de trex lo añade, y
   * con «Volver al chat que ya está abierto» reutiliza el chat de ese agente.
   */
  const launchProject = useCallback((path: string, profileId: string) => {
    const current = configRef.current;
    if (!current) return;
    let project = current.projects.find(item => normalizePath(item.path) === normalizePath(path));
    if (!project) {
      const added: Project = {
        id: newProjectId(),
        name: deriveProjectName(path),
        path,
        color: PROJECT_COLORS[userProjects(current.projects).length % PROJECT_COLORS.length],
        createdAt: Date.now(),
        lastOpenedAt: null,
      };
      project = added;
      const include = (previous: AppConfig): AppConfig => previous.projects.some(item => item.id === added.id) ? previous : {
        ...previous,
        projects: [...previous.projects, added],
        ui: { ...previous.ui, projectFilter: includeAddedProject(previous.ui.projectFilter, added.id) },
      };
      // openTab lee el espejo: el proyecto tiene que estar ahí antes del próximo render.
      configRef.current = include(current);
      setConfig(previous => previous ? include(previous) : previous);
      showToast(`Proyecto añadido: ${added.name}`);
    }
    setSearch("");
    selectProject(project.id);
    if (current.settings.projectLauncher.reuseChat) {
      const open = [...tabsRef.current].reverse().find(tab => tab.projectId === project.id && tab.profileId === profileId && !tab.exited);
      if (open) {
        setActiveTabId(open.id);
        // Cuenta como apertura: el lanzador ordena por lo último que usaste.
        setConfig(previous => previous ? { ...previous, projects: previous.projects.map(item =>
          item.id === open.projectId ? { ...item, lastOpenedAt: Date.now() } : item) } : previous);
        return;
      }
    }
    openTab(project.id, profileId);
  }, [openTab, selectProject, showToast]);

  /** Elige otra carpeta raíz desde el lanzador; se guarda como cualquier ajuste. */
  const addLauncherFolder = useCallback(async () => {
    let folder: string | string[] | null = null;
    try { folder = await open({ directory: true, multiple: false, title: "Carpeta donde guardas tus proyectos" }); }
    catch (error) { showToast(`No se pudo abrir el selector de carpetas: ${formatError(error)}`); return; }
    if (typeof folder !== "string" || !folder) return;
    const current = configRef.current;
    if (!current) return;
    const next = addLauncherRoot(current.settings.projectLauncher, folder);
    if (!next) { showToast("Esa carpeta ya es una carpeta de proyectos."); setLauncherOpen(true); return; }
    setConfig(previous => previous ? { ...previous, settings: { ...previous.settings, projectLauncher: next } } : previous);
    showToast("Carpeta de proyectos añadida");
    setLauncherOpen(true);
  }, [showToast]);

  const requestHandoff =useCallback((context: HandoffContext) => {
    const source = tabsRef.current.find(tab => tab.id === context.source.sessionId);
    if (!source || source.projectId !== context.source.projectId || source.activity === "working" || source.activity === "waiting") {
      showToast("Espera a que termine la respuesta o detenla antes de continuar en otro perfil.");
      return;
    }
    const generation = ++handoffGeneration.current;
    setHandoffDialog({ context, prepared: null, loading: true, error: null });
    // Otro asistente continúa sin este historial: necesita también las diferencias pendientes.
    void prepareHandoff(context, { git: "full" }).then(prepared => {
      if (handoffGeneration.current === generation) setHandoffDialog({ context, prepared, loading: false, error: null });
    }).catch(error => {
      if (handoffGeneration.current === generation) setHandoffDialog({ context, prepared: null, loading: false, error: formatError(error) });
    });
  }, [showToast]);

  const closeHandoff = useCallback(() => {
    if (handoffSubmittingRef.current) return;
    handoffGeneration.current++;
    setHandoffDialog(null);
  }, []);

  const continueHandoff = (profileId: string, instruction: string, model: string | null): void => {
    if (handoffSubmittingRef.current || !handoffDialog?.prepared) return;
    const source = tabsRef.current.find(tab => tab.id === handoffDialog.context.source.sessionId);
    const current = configRef.current;
    const profile = current ? profilesForInstallation(current.settings, trexInstalledRef.current).find(item => item.id === profileId) : null;
    if (!source || !current || !profile || !current.projects.some(project => project.id === source.projectId)) {
      setHandoffDialog(previous => previous && { ...previous, error: "El proyecto o el perfil ya no está disponible." });
      return;
    }
    const reason = handoffTargetReason(profile, source.profileId, current.settings);
    if (reason || source.activity === "working" || source.activity === "waiting") {
      setHandoffDialog(previous => previous && { ...previous, error: reason ?? "Detén la respuesta del origen antes de continuar." });
      return;
    }
    handoffSubmittingRef.current = true;
    setHandoffSubmitting(true);
    const reference: HandoffReference = { id: handoffDialog.prepared.id, sourceLabel: handoffDialog.prepared.sourceLabel,
      pending: true, instruction: sanitizeHandoffInstruction(instruction) };
    const surface = handoffSurfaceRef.current;
    handoffGeneration.current++;
    setHandoffDialog(null);
    // El destino recibe el foco cuando el diálogo ya ha liberado el proyecto.
    requestAnimationFrame(() => waitForMotion(surface, () => requestAnimationFrame(() => {
      openTab(source.projectId, profileId, undefined, reference, model);
      handoffSubmittingRef.current = false;
      setHandoffSubmitting(false);
    })));
  };

  const handoffConsumed = useCallback((tabId: string, id: string) => {
    const next = tabsRef.current.map(tab => tab.id === tabId && tab.handoff?.id === id && tab.handoff.pending
      ? { ...tab, handoff: { ...tab.handoff, pending: false } } : tab);
    tabsRef.current = next;
    setTabs(next);
  }, []);

  const changeWorkflow = useCallback((tabId: string, runId: string, patch: Partial<AgentWorkflow>, entireRun = false) => {
    const next = tabsRef.current.map(tab => tab.workflow?.id === runId && (entireRun || tab.id === tabId)
      ? { ...tab, workflow: { ...tab.workflow, ...patch } } : tab);
    tabsRef.current = next;
    setTabs(next);
  }, []);

  const openWorkflow = useCallback((projectId: string, context?: HandoffContext, itemIds: string[] = []) => {
    const project = configRef.current?.projects.find(item => item.id === projectId);
    // Los flujos planean y ejecutan cambios en un proyecto: en General no hay ninguno.
    if (!project || isGeneral(project.id)) return;
    workflowSourceRef.current = context ? { context, itemIds } : null;
    setWorkflowError(null);
    setWorkflowProject(project);
  }, []);
  const closeWorkflow = useCallback(() => { if (!workflowStartingRef.current) setWorkflowProject(null); }, []);
  const planInChat = useCallback((context: HandoffContext, itemIds: string[]) => {
    openWorkflow(context.source.projectId, context, itemIds);
  }, [openWorkflow]);
  const changeRoom = useCallback((tabId: string, room: AgentRoom) => {
    setTabs(previous => previous.map(tab => tab.id === tabId && tab.agentRoom?.id === room.id ? { ...tab, agentRoom: room } : tab));
  }, [setTabs]);

  const startWorkflow = async (request: WorkflowRequest): Promise<void> => {
    if (workflowStartingRef.current || !workflowProject) return;
    const current = configRef.current;
    const project = current?.projects.find(item => item.id === workflowProject.id);
    if (!current || !project) { setWorkflowError("El proyecto ya no está disponible."); return; }
    const pick = (choice: WorkflowRequest["planner"]): WorkflowAgent => {
      const profile = profilesForInstallation(current.settings, trexInstalledRef.current).find(item => item.id === choice.profileId);
      if (!profile) throw new Error("El perfil elegido ya no está disponible.");
      const reason = handoffTargetReason(profile, null, current.settings);
      if (reason) throw new Error(reason);
      const model = normalizeModelChoice(choice.model);
      if (choice.model !== null && !model) throw new Error("El modelo elegido no es válido.");
      const effort = normalizeEffortChoice(choice.effort);
      if (choice.effort != null && !effort) throw new Error("El nivel de esfuerzo elegido no es válido.");
      if (choice.fast != null && typeof choice.fast !== "boolean") throw new Error("La velocidad elegida no es válida.");
      const launch = launchForProfile(current.settings, profile);
      // Cada etapa tiene su propio modo; un --permission-mode del perfil no debe sustituirlo.
      if (profile.provider === "claude") launch.args = claudePlanningArgs(launch.args, IS_WINDOWS && launch.shell !== "wsl");
      return { profileId: profile.id, profileName: profile.name, provider: profile.provider, model, effort, ...(typeof choice.fast === "boolean" ? { fast: choice.fast } : {}), launch };
    };
    workflowStartingRef.current = true;
    setWorkflowSubmitting(true);
    setWorkflowError(null);
    try {
      const planner = pick(request.planner), executor = pick(request.executor);
      const captured = workflowSourceRef.current;
      const sourceTab = captured ? tabsRef.current.find(tab => tab.id === captured.context.source.sessionId && tab.projectId === project.id) : null;
      if (captured && (!sourceTab || sourceTab.activity !== "idle")) throw new Error("Este chat cambió mientras configurabas el equipo. Espera a que termine y vuelve a intentarlo.");
      const matchesSource = (agent: WorkflowAgent) => sourceTab && agent.profileId === sourceTab.profileId && agent.provider === sourceTab.kind;
      const sourceRole: RoomRole | null = matchesSource(executor) ? "executor" : matchesSource(planner) ? "planner" : null;
      if (sourceTab && !sourceRole) throw new Error("Para conservar esta conversación, elige su perfil actual en una de las dos etapas.");
      if (sourceTab && sourceRole) {
        const participant = sourceRole === "planner" ? planner : executor;
        participant.launch = { profileId: sourceTab.profileId, profileName: sourceTab.profileName, command: sourceTab.command,
          args: sourceTab.kind === "claude" ? claudePlanningArgs(sourceTab.args, IS_WINDOWS && sourceTab.shell !== "wsl") : sourceTab.args,
          shell: sourceTab.shell, launchMode: sourceTab.launchMode, env: sourceTab.env };
        participant.profileName = sourceTab.profileName ?? participant.profileName;
      }
      const id = crypto.randomUUID();
      // Only the role that does not resume this chat receives it; that delivery attaches
      // its own current Git snapshot, so the stored context needs none.
      const inherited = captured ? await prepareHandoff(captured.context, { git: "none" }) : null;
      const permission = (choice: WorkflowRequest["planner"], agent: WorkflowAgent, planning: boolean): string | null => {
        if (choice.mode != null && !validAgentPermission(agent.provider, choice.mode)) throw new Error("El modo de permisos no es válido para este asistente.");
        return choice.mode ?? defaultAgentPermission(agent.provider, !planning);
      };
      const room: AgentRoom = { id: `room-${id}`, planner: { agent: planner, conversationId: sourceRole === "planner" ? sourceTab!.conversationId : null, mode: permission(request.planner, planner, true) },
        executor: { agent: executor, conversationId: sourceRole === "executor" ? sourceTab!.conversationId : null,
          mode: request.executor.mode !== undefined ? permission(request.executor, executor, false) : sourceRole === "executor" ? sourceTab!.chatMode : defaultAgentPermission(executor.provider) },
        active: "planner", phase: "idle", cycle: 0, pending: null,
        setupContext: inherited ? { id: inherited.id, sourceLabel: inherited.sourceLabel, pending: false } : null,
        ...(inherited && sourceRole ? { setupRole: sourceRole === "planner" ? "executor" as const : "planner" as const } : {}),
        order: sourceRole ? captured!.itemIds.map(item => `${sourceRole}::${item}`) : [], plan: null, error: null };
      const surface = workflowSurfaceRef.current;
      setWorkflowProject(null);
      requestAnimationFrame(() => waitForMotion(surface, () => requestAnimationFrame(() => {
        if (sourceTab) {
          const latest = tabsRef.current.find(tab => tab.id === sourceTab.id);
          if (latest && latest.activity === "idle" && latest.conversationId === sourceTab.conversationId) {
            setTabs(previous => previous.map(tab => tab.id === sourceTab.id ? { ...tab, agentRoom: room, workflow: null, handoff: null } : tab));
            setActiveTabId(sourceTab.id);
          } else showToast("El chat cambió antes de iniciar el equipo. Vuelve a configurar la planificación.");
        } else if (!openTab(project.id, planner.profileId, undefined, undefined, planner.model, undefined, room)) showToast("No se pudo abrir el chat compartido: el proyecto ya no está disponible.");
        workflowStartingRef.current = false;
        setWorkflowSubmitting(false);
      })));
    } catch (error) {
      setWorkflowError(formatError(error));
      workflowStartingRef.current = false;
      setWorkflowSubmitting(false);
    }
  };

  const startTeam = async (request: TeamRequest): Promise<void> => {
    if (workflowStartingRef.current || !workflowProject) return;
    const config = configRef.current, project = config?.projects.find(project => project.id === workflowProject.id);
    if (!config || !project) { setWorkflowError("El proyecto ya no está disponible."); return; }
    workflowStartingRef.current = true; setWorkflowSubmitting(true); setWorkflowError(null);
    try {
      const pick = (choice: TeamMemberChoice, principal = false): TeamMember => {
        const profile = profilesForInstallation(config.settings, trexInstalledRef.current).find(profile => profile.id === choice.profileId);
        if (!profile) throw new Error("La cuenta elegida ya no está disponible.");
        const reason = handoffTargetReason(profile, null, config.settings);
        if (reason) throw new Error(reason);
        const model = normalizeModelChoice(choice.model), effort = normalizeEffortChoice(choice.effort);
        if (choice.model !== null && !model || choice.effort !== null && !effort) throw new Error("Modelo o esfuerzo no válidos.");
        const launch = launchForProfile(config.settings, profile);
        if (profile.provider === "claude") launch.args = claudePlanningArgs(launch.args, IS_WINDOWS && launch.shell !== "wsl");
        const mode = choice.mode ?? defaultAgentPermission(profile.provider, choice.canWrite);
        if (mode != null && !validAgentPermission(profile.provider, mode)) throw new Error("El modo de permisos no es válido para esta cuenta.");
        return { id: choice.id, name: sanitizeHandoffText(choice.name), role: principal ? "coordinator" : choice.role,
          instructions: sanitizeHandoffText(choice.instructions), canWrite: mode !== "plan", mode,
          agent: { profileId: profile.id, profileName: profile.name, provider: profile.provider, model, effort, ...(typeof choice.fast === "boolean" ? { fast: choice.fast } : {}), launch }, conversationId: null };
      };
      const master = pick(request.master, true), workers = request.workers.map(worker => pick(worker));
      const captured = workflowSourceRef.current;
      const sourceTab = captured ? tabsRef.current.find(tab => tab.id === captured.context.source.sessionId && tab.projectId === project.id) : null;
      if (captured && (!sourceTab || sourceTab.activity !== "idle")) throw new Error("Espera a que termine este chat antes de cambiar su flujo de trabajo.");
      const sourceMember = sourceTab ? [master,...workers].find(member => member.agent.profileId === sourceTab.profileId && member.agent.provider === sourceTab.kind) : null;
      if (sourceTab && !sourceMember) throw new Error("Conserva la cuenta de este chat en el principal o en uno de los subagentes para mantener su historial.");
      if (sourceTab && sourceMember) {
        const queue = await readQueuedMessages(sourceTab.id);
        if (queue.messages.length || queue.receipt || queue.outbox?.length) throw new Error("Resuelve los mensajes pendientes de la cola antes de convertir este chat en un equipo.");
        sourceMember.conversationId = sourceTab.conversationId;
        sourceMember.agent.launch = { profileId: sourceTab.profileId, profileName: sourceTab.profileName, command: sourceTab.command,
          args: sourceTab.kind === "claude" ? claudePlanningArgs(sourceTab.args, IS_WINDOWS && sourceTab.shell !== "wsl") : sourceTab.args,
          shell: sourceTab.shell, launchMode: sourceTab.launchMode, env: sourceTab.env };
      }
      const id = "team-" + crypto.randomUUID();
      let team = normalizeAgentTeam({ id, epoch: crypto.randomUUID(), master, workers, phase: "running",
        order: sourceMember ? captured!.itemIds.map(id => sourceMember.id + "::" + id) : [], initial: null, setup: { context: null }, error: null,
        ...(request.budget ? { budget: request.budget } : {}) });
      if (!team) throw new Error("La configuración del equipo no es válida.");
      // The member whose conversationId came from this chat resumes it and already has the
      // history. The setup context is for the principal's first message, so a principal
      // that is the source gets none (setup stays { context: null }); a principal that is
      // not receives it. Branch and status suffice: the principal reads diffs if needed.
      const inherited = captured && sourceMember !== master ? await prepareHandoff(captured.context, { git: "status" }) : null;
      team = { ...team, setup: { context: inherited ? { id: inherited.id, sourceLabel: inherited.sourceLabel, pending: false } : null } };
      teamConfigurationText(team,inherited?.content);
      const readyTeam = team;
      const surface = workflowSurfaceRef.current;
      setWorkflowProject(null);
      requestAnimationFrame(() => waitForMotion(surface, () => requestAnimationFrame(() => {
        if (sourceTab) {
          const current = tabsRef.current.find(tab => tab.id === sourceTab.id);
          if (current?.activity === "idle" && current.conversationId === sourceTab.conversationId) {
            setTabs(previous => previous.map(tab => tab.id === sourceTab.id ? { ...tab, ...readyTeam.master.agent.launch,
              kind: readyTeam.master.agent.provider, agentTeam: readyTeam, agentRoom: null, workflow: null, handoff: null,
              conversationId: readyTeam.master.conversationId, chatMode: "plan", chatModel: readyTeam.master.agent.model, chatEffort: readyTeam.master.agent.effort ?? null } : tab));
            setActiveTabId(sourceTab.id);
          } else showToast("El chat cambió antes de iniciar el equipo. Vuelve a configurarlo.");
        } else if (!openTab(project.id, master.agent.profileId, undefined, undefined, master.agent.model, undefined, undefined, readyTeam)) showToast("No se pudo abrir el equipo.");
        workflowStartingRef.current = false; setWorkflowSubmitting(false);
      })));
    } catch (error) {
      setWorkflowError(formatError(error)); workflowStartingRef.current = false; setWorkflowSubmitting(false);
    }
  };

  const implementWorkflow = useCallback(async (tabId: string, runId: string, context?: HandoffContext): Promise<void> => {
    const source = tabsRef.current.find(tab => tab.id === tabId);
    const workflow = source?.workflow;
    if (!source || !workflow || workflow.id !== runId || workflow.role !== "planner" || workflowTransfersRef.current.has(runId)) return;
    // Un destino ya reservado siempre se reutiliza, incluso tras restaurar las pestañas.
    const existing = tabsRef.current.find(tab => tab.workflow?.id === runId && tab.workflow.role === "executor");
    if (existing) { setActiveTabId(existing.id); return; }
    if (workflow.peerTabId) { changeWorkflow(tabId, runId, { status: "paused", error: "El ejecutor ya se abrió y su pestaña está cerrada. Recupera esa conversación para revisar su progreso." }); return; }
    if (context && workflow.status !== "planning" && workflow.status !== "waiting") return;
    if (!context && !workflow.plan) return;
    workflowTransfersRef.current.add(runId);
    changeWorkflow(tabId, runId, { status: "transferring", error: null });
    try {
      // Plan, request and tasks for the executor: branch and status suffice, it inspects the diffs itself.
      const prepared = context ? await prepareHandoff(context, { git: "status" }) : null;
      const current = tabsRef.current.find(tab => tab.id === tabId);
      if (current?.workflow?.id !== runId || current.workflow.status !== "transferring") return;
      const plan: HandoffReference = prepared ? { id: prepared.id, sourceLabel: workflow.planner.profileName, pending: true, instruction: IMPLEMENTATION_INSTRUCTION } : { ...workflow.plan!, pending: true };
      changeWorkflow(tabId, runId, { plan });
      const executor: AgentWorkflow = { ...workflow, role: "executor", status: "executing", plan, peerTabId: tabId, error: null };
      const targetId = openTab(source.projectId, workflow.executor.profileId, undefined, plan, workflow.executor.model, executor);
      if (!targetId) throw new Error("No se pudo abrir el ejecutor: el proyecto ya no está disponible.");
      changeWorkflow(tabId, runId, { status: "executing", peerTabId: targetId, error: null });
    } catch (error) {
      changeWorkflow(tabId, runId, { status: "failed", error: `No se pudo entregar el plan: ${formatError(error)}` });
    } finally { workflowTransfersRef.current.delete(runId); }
  }, [changeWorkflow, openTab]);

  const workflowStatus = useCallback((tabId: string, runId: string, status: AgentWorkflow["status"], error: string | null = null) => {
    changeWorkflow(tabId, runId, { status, error }, status === "paused" || status === "completed" || status === "failed");
  }, [changeWorkflow]);

  const selectWorkflowPeer = useCallback((id: string) => {
    const tab = tabsRef.current.find(item => item.id === id);
    if (!tab) { showToast("La otra conversación ya no está abierta."); return; }
    setConfig(previous => previous && { ...previous, ui: { ...previous.ui, activeProjectId: tab.projectId } });
    setActiveTabId(id);
  }, [showToast]);

  const selectPaneSession = (index: number, id: string): void => {
    if (!split || !projectTabs.some(tab => tab.id === id)) return;
    const next = replaceSplitPane(split, index, id);
    if (next === split) return;
    updateSplit(next);
    setActiveTabId(id);
    if (paneExpanded) setExpandedPaneId(id);
  };

  const newPaneSession = (index: number, profileId: string | null): void => {
    if (!split || !activeProjectId) return;
    const id = openTab(activeProjectId, profileId);
    if (id) {
      updateSplit(replaceSplitPane(split, index, id));
      if (paneExpanded) setExpandedPaneId(id);
    }
  };

  /** `confirmed`: ya se confirmó en otro sitio (el control remoto pregunta en el móvil). */
  const closeTab = useCallback(async (tabId: string, trigger?: HTMLElement, confirmed = false) => {
    const tab = tabsRef.current.find((item) => item.id === tabId);
    if (!tab) return;

    const settings = configRef.current?.settings;
    if (!confirmed && settings?.confirmCloseTab && !tab.exited) {
      const ok = await dialog.confirm({
        trigger,
        title: `Cerrar «${sessionLabel(tab)}»`,
        message: "El proceso que se está ejecutando en esta pestaña se terminará.",
        detail: "Puedes volver a abrirla cuando quieras desde Nueva sesión (+).",
        confirmLabel: "Cerrar pestaña",
        cancelLabel: "Cancelar",
        tone: "danger",
      });
      if (!ok) return;
    }

    closingTabIdsRef.current.add(tabId);
    try {
      await ptyKill(tabId);
    } catch {
      /* la sesión puede haber terminado ya */
    }
    endChromeSession(tabId);

    const next = tabsRef.current.filter((item) => item.id !== tabId);
    tabsRef.current = next;
    closingTabIdsRef.current.delete(tabId);
    setTabs(next);
    if (activeTabIdRef.current === tabId) {
      const paneIds = configRef.current?.ui.splitLayouts[tab.projectId]?.panes;
      const lastOfProject = [...next].reverse().find(item => item.projectId === tab.projectId && paneIds?.includes(item.id)) ??
        [...next].reverse().find(item => item.projectId === tab.projectId);
      const nextActive = lastOfProject ? lastOfProject.id : null;
      activeTabIdRef.current = nextActive;
      setActiveTabId(nextActive);
    }
  }, [dialog]);

  const renameTab = useCallback((tabId: string, subtitle: string) => {
    setTabs((prev) =>
      prev.map((tab) => (tab.id === tabId ? { ...tab, subtitle } : tab)),
    );
  }, []);

  const closeActiveTab = useCallback(() => {
    const id = activeTabIdRef.current;
    if (id) void closeTab(id, document.querySelector<HTMLElement>(".session-row.active .session-close") ?? undefined);
  }, [closeTab]);

  const cycleTab = useCallback((direction: 1 | -1) => {
    const currentConfig = configRef.current;
    if (!currentConfig) return;
    const list = tabsRef.current.filter(
      (tab) => tab.projectId === currentConfig.ui.activeProjectId,
    );
    if (list.length === 0) return;
    const currentIndex = list.findIndex((tab) => tab.id === activeTabIdRef.current);
    const nextIndex =
      currentIndex === -1 ? 0 : (currentIndex + direction + list.length) % list.length;
    setOfficeOpen(false);
    setActiveTabId(list[nextIndex].id);
  }, []);

  const selectTabByIndex = useCallback((index: number) => {
    const currentConfig = configRef.current;
    if (!currentConfig) return;
    const list = tabsRef.current.filter(
      (tab) => tab.projectId === currentConfig.ui.activeProjectId,
    );
    if (index < 0 || index >= list.length) return;
    setOfficeOpen(false);
    setActiveTabId(list[index].id);
  }, []);

  const handleTabExit = useCallback((tabId: string, code: number | null) => {
    setTabs((prev) =>
      prev.map((tab) => (tab.id === tabId ? { ...tab, exited: true, exitCode: code, activity: "idle" } : tab)),
    );
  }, []);

  const handleTabRunning = useCallback((tabId: string) => {
    setTabs(prev => {
      const tab = prev.find(item => item.id === tabId);
      if (!tab || (!tab.exited && tab.exitCode === null)) return prev;
      return prev.map(item => item.id === tabId ? { ...item, exited: false, exitCode: null } : item);
    });
  }, []);

  const handleTabActivity = useCallback((tabId: string, activity: AgentActivity) => {
    setTabs(prev => {
      const tab = prev.find(item => item.id === tabId);
      if (!tab || tab.activity === activity) return prev;
      return prev.map(item => item.id === tabId ? { ...item, activity } : item);
    });
  }, []);

  const handleAgentNotice = useCallback((tabId: string, kind: AgentNoticeKind) => {
    const tab = tabsRef.current.find(item => item.id === tabId);
    const project = configRef.current?.projects.find(item => item.id === tab?.projectId);
    if (!tab || tab.kind === "shell" || !project || closingTabIdsRef.current.has(tabId)) return;
    const notice: AgentNotice = { id: ++noticeIdRef.current, tabId, projectId: project.id,
      sessionName: sessionLabel(tab), projectName: project.name, provider: tab.kind, kind, createdAt: Date.now(), read: false };
    setNotices(previous => [notice, ...previous].slice(0, 50));
    void playNotificationSound();
    const settings = configRef.current?.settings;
    if (settings) void showDesktopNotice(notice,settings).catch(error => console.warn("Notificación del escritorio:",formatError(error)));
    // Al móvil, si lo pidió. De los chats del servidor ya avisa él, y los avisos «dudosos» solo se ven aquí.
    if (!serverChats.has(tabId)) void invoke("remote_notify", { session: tabId, title: `${notice.sessionName} · ${notice.projectName}`, body: noticeLabel(kind) }).catch(() => undefined);
  }, [playNotificationSound]);

  const openNotice = useCallback((notice: AgentNotice) => {
    setNotices(previous => previous.map(item => item.id === notice.id ? { ...item, read: true } : item));
    const tab = tabsRef.current.find(item => item.id === notice.tabId);
    if (tab) {
      setSearch("");
      selectProject(tab.projectId);
      setActiveTabId(tab.id);
    } else if (notice.kind === "answer" && configRef.current?.projects.some(project => project.id === notice.projectId)) {
      // Respuesta cuyo chat se cerró: la recoge cualquier chat de ese proyecto.
      setSearch("");
      selectProject(notice.projectId);
      showToast(`La respuesta espera en la pestaña «Preguntas» de cualquier chat de ${notice.projectName}.`);
    } else showToast("Esta sesión ya se cerró.");
  }, [selectProject, showToast]);

  /** Una respuesta de otro proyecto llegó cuando el chat que preguntó ya estaba cerrado. */
  const handleOrphanAnswer = useCallback((request: ProjectRequest) => {
    const current = configRef.current;
    const project = current?.projects.find(item => projectKey(item.path) === projectKey(request.fromProject));
    if (!current || !project) return;
    const profile = current.settings.profiles.find(item => item.id === request.answerProfile);
    const notice: AgentNotice = { id: ++noticeIdRef.current, tabId: "", projectId: project.id, sessionName: `${request.toName} contestó a un chat que ya no está abierto`,
      projectName: project.name, provider: profile?.provider ?? "claude", kind: "answer", createdAt: Date.now(), read: false };
    setNotices(previous => [notice, ...previous].slice(0, 50));
    void playNotificationSound();
    void showDesktopNotice(notice, current.settings).catch(error => console.warn("Notificación del escritorio:", formatError(error)));
  }, [playNotificationSound]);

  /** Muestra una pestaña por su sesión (el chat de otro proyecto que hace un encargo). */
  const openSession = useCallback((session: string) => {
    const tab = tabsRef.current.find(item => item.id === session);
    if (!tab) { showToast("Ese chat ya se cerró."); return; }
    setSearch("");
    selectProject(tab.projectId);
    setActiveTabId(tab.id);
  }, [selectProject, showToast]);

  const openWorkspaceMessage = useCallback(async (match: MessageMatch) => {
    const location = match.location;
    const current = configRef.current;
    const project = current?.projects.find(item => item.id === location.projectId);
    const profile = current && profilesForInstallation(current.settings, trexInstalledRef.current)
      .find(item => item.id === location.profileId);
    const existing = tabsRef.current.find(tab => !tab.exited && tab.projectId === location.projectId
      && tab.profileId === location.profileId && tab.conversationId === location.conversationId);
    const workspace = existing || !project || location.cwd === project.path ? undefined : await availableWorktree(location.cwd);
    const session = existing?.id ?? (project && profile ? openTab(project.id, profile.id, {
      id: location.conversationId, provider: profile.provider, title: location.title,
      cwd: workspace ?? project.path, updatedAt: Date.now(),
    }, undefined, undefined, undefined, undefined, undefined, false, workspace
      ? { id: newSessionId(), title: location.title, workspace } : undefined) : undefined);
    if (!session) { showToast("El proyecto o la cuenta de esta conversación ya no están disponibles."); return; }
    setChatJump({ session, jump: { itemId: match.itemId, snippet: match.snippet, role: match.role, file: match.file } });
    openSession(session);
  }, [openSession, openTab, showToast]);

  /** Un chat nuevo en otro proyecto para un encargo, sin cambiar de pestaña. Devuelve su sesión. Usa la cuenta
   *  del último chat abierto en ese proyecto o, si no hay ninguno, la predeterminada; su modo es el de siempre. */
  const openProjectChat = useCallback((projectId: string, delegated?: { id: string; title: string }): string | null => {
    const settings = configRef.current?.settings;
    if (!settings) return null;
    const profiles = profilesForInstallation(settings, trexInstalledRef.current);
    const recent = [...tabsRef.current].reverse().find(tab => tab.projectId === projectId && usesChatView(tab) && !tab.agentTeam && !tab.agentRoom && !tab.workflow);
    const profile = (delegated ? undefined : profiles.find(entry => entry.id === recent?.profileId)) ?? defaultProfile({ ...settings, profiles });
    if (delegated && profile.provider === "codex" && !codexChatSupported(profile.args)) return null;
    return openTab(projectId, profile.id, undefined, undefined, undefined, undefined, undefined, undefined, true, delegated) ?? null;
  }, [openTab]);

  /** «Abrir la conversación» de una respuesta: el chat que contestó, como un chat normal en su proyecto. */
  const openProjectAnswer = useCallback(async (request: ProjectRequest) => {
    const current = configRef.current;
    if (!current || !request.conversation || !request.answerProfile) return;
    const project = current.projects.find(item => item.id === request.toProjectId);
    const profile = profilesForInstallation(current.settings, trexInstalledRef.current).find(item => item.id === request.answerProfile);
    if (!project) { showToast(`«${request.toName}» ya no está en trex.`); return; }
    if (!profile) { showToast("La cuenta que contestó ya no existe: no se puede abrir su conversación."); return; }
    const existing = tabsRef.current.find(tab => !tab.exited && tab.profileId === profile.id && tab.conversationId === request.conversation);
    setSearch("");
    if (existing) { selectProject(existing.projectId); setActiveTabId(existing.id); return; }
    const workspace = await availableWorktree(request.workspace);
    openTab(project.id, profile.id, { id: request.conversation, provider: profile.provider, title: request.chatTitle ?? `Pregunta de ${request.fromName}`,
      cwd: workspace ?? project.path, updatedAt: request.finishedAt ?? request.updatedAt },
      undefined, undefined, undefined, undefined, undefined, false, request.chatTitle
        ? { id: newSessionId(), title: request.chatTitle, workspace } : undefined);
  }, [openTab, selectProject, showToast]);

  const toggleNotificationSound = useCallback(() => {
    setConfig(previous => previous ? { ...previous, ui: { ...previous.ui, notificationSound: !previous.ui.notificationSound } } : previous);
  }, []);

  /** El chat guarda su conversación para reanudarla al reabrir trex. */
  const handleConversation = useCallback((tabId: string, conversationId: string) => {
    setTabs(prev => prev.some(tab => tab.id === tabId && tab.conversationId !== conversationId)
      ? prev.map(tab => tab.id === tabId ? { ...tab, conversationId } : tab) : prev);
  }, []);

  /** Como en las apps de chat, la sesión toma el nombre del primer mensaje si no se renombró. */
  const handleChatMode = useCallback((tabId: string, provider: AgentProvider, mode: string) => {
    setTabs(prev => prev.some(tab => tab.id === tabId && tab.chatMode !== mode)
      ? prev.map(tab => tab.id === tabId ? { ...tab, chatMode: mode } : tab) : prev);
    // Planificar es pasajero: los chats nuevos heredan el último modo de trabajo.
    if (mode === "plan" || tabsRef.current.find(tab => tab.id === tabId)?.workflow) return;
    setConfig(previous => !previous || previous.ui.chatModes?.[provider] === mode ? previous
      : { ...previous, ui: { ...previous.ui, chatModes: { ...previous.ui.chatModes, [provider]: mode } } });
  }, []);

  const handleChatModel = useCallback((tabId: string, model: string | null) => {
    setTabs(previous => previous.some(tab => tab.id === tabId && (tab.chatModel ?? null) !== model)
      ? previous.map(tab => tab.id === tabId ? { ...tab, chatModel: model } : tab) : previous);
  }, []);

  const handleChatEffort = useCallback((tabId: string, effort: string | null) => {
    const choice = normalizeEffortChoice(effort);
    setTabs(previous => previous.some(tab => tab.id === tabId && (tab.chatEffort ?? null) !== choice)
      ? previous.map(tab => tab.id === tabId ? { ...tab, chatEffort: choice } : tab) : previous);
  }, []);

  const handleChatTitle = useCallback((tabId: string, title: string) => {
    setTabs(prev => prev.map(tab => {
      const name = tab.profileName ?? "";
      const automatic = !!name && (tab.subtitle === name || (tab.subtitle.startsWith(`${name} `) && /^\d+$/.test(tab.subtitle.slice(name.length + 1))));
      return tab.id === tabId && title && automatic ? { ...tab, subtitle: title } : tab;
    }));
  }, []);

  const handleTabTitle = useCallback((tabId: string, title: string) => {
    setTabs((prev) => {
      const tab = prev.find(item => item.id === tabId);
      if (!tab || tab.oscTitle === title) return prev;
      return prev.map(item => item.id === tabId ? { ...item, oscTitle: title } : item);
    });
  }, []);

  // --- Ajustes y tipografía ------------------------------------------------------

  const updateSettings = useCallback(
    (next: Settings) => {
      setConfig((prev) => (prev ? { ...prev, settings: next } : prev));
      setSettingsOpen(false);
      showToast("Ajustes guardados");
    },
    [showToast],
  );

  /** Alterna claro ↔ oscuro (Ctrl+Shift+L) y lo persiste con el resto de ajustes. */
  const toggleTheme = useCallback(() => {
    const next = getThemeMode() === "light" ? "dark" : "light";
    setConfig((prev) =>
      prev ? { ...prev, settings: { ...prev.settings, appearance: next } } : prev,
    );
    showToast(next === "light" ? "Modo claro activado" : "Modo oscuro activado");
  }, [showToast]);

  const changeFontSize = useCallback((delta: number) => {
    setConfig((prev) =>
      prev
        ? {
            ...prev,
            settings: {
              ...prev.settings,
              fontSize: clamp(prev.settings.fontSize + delta, 10, 24),
            },
          }
        : prev,
    );
  }, []);

  const resetFontSize = useCallback(() => {
    setConfig((prev) =>
      prev ? { ...prev, settings: { ...prev.settings, fontSize: DEFAULT_SETTINGS.fontSize } } : prev,
    );
  }, []);

  const setSidebarWidth = useCallback((width: number) => {
    setConfig((prev) =>
      prev ? { ...prev, ui: { ...prev.ui, sidebarWidth: clamp(width, 180, 520) } } : prev,
    );
  }, []);

  /**
   * Muestra u oculta la barra lateral (cabecera de proyectos, botón flotante y
   * Ctrl+B / ⌘B). El estado vive en "ui", así que se persiste con el resto de
   * la configuración y se recuerda en el siguiente arranque.
   */
  const toggleSidebar = useCallback(() => {
    const collapsed = !configRef.current?.ui.sidebarCollapsed;
    const moveFocus = document.activeElement instanceof Element &&
      document.activeElement.closest(".sidebar, .sidebar-reopen") !== null;
    setConfig((prev) =>
      prev
        ? { ...prev, ui: { ...prev.ui, sidebarCollapsed: !prev.ui.sidebarCollapsed } }
        : prev,
    );
    if (moveFocus) requestAnimationFrame(() => {
      document.querySelector<HTMLButtonElement>(collapsed ? ".sidebar-reopen" : ".sidebar-collapse")?.focus({ preventScroll: true });
    });
  }, []);

  /**
   * Alterna el ocultado automático de la barra superior (Ctrl+Shift+B o la
   * entrada del menú "⋯"). Se persiste en "ui" igual que la barra lateral.
   */
  const toggleTopBar = useCallback(() => {
    setConfig((prev) =>
      prev ? { ...prev, ui: { ...prev.ui, autoHideTopBar: !prev.ui.autoHideTopBar } } : prev,
    );
  }, []);

  // --- Oficina ----------------------------------------------------------------------

  // Cuándo estuvo a la vista cada chat: la oficina distingue lo que terminó sin que lo vieras.
  const seenTabs = useRef(new Map<string, number>());
  const shownTabs = officeOpen ? "" : (displayedSplit?.panes.filter(id => id !== null) ?? [activeTabId]).join("\n");
  useEffect(() => {
    const mark = (): void => { for (const id of shownTabs.split("\n")) seenTabs.current.set(id, Date.now()); };
    mark();
    return mark;
  }, [shownTabs]);
  const tabSeenAt = useCallback((id: string) => seenTabs.current.get(id) ?? 0, []);
  const shownTabsRef = useRef(shownTabs); shownTabsRef.current = shownTabs;
  const toggleOffice = useCallback(() => {
    // Antes de abrirla: lo que terminó mientras lo mirabas ya está visto.
    for (const id of shownTabsRef.current.split("\n")) seenTabs.current.set(id, Date.now());
    setOfficeVisit(null);
    setOfficeOpen(open => !open);
  }, []);

  // --- Atajos de teclado -----------------------------------------------------------

  useShortcuts(
    {
      newClaudeTab: () => {
        const projectId = configRef.current?.ui.activeProjectId;
        const settings = configRef.current?.settings;
        if (projectId && settings) openTab(projectId, defaultProfile({ ...settings, profiles: profilesForInstallation(settings, trexInstalledRef.current) }).id);
      },
      newGeneralChat: openGeneralChat,
      newShellTab: () => {
        const projectId = configRef.current?.ui.activeProjectId;
        if (projectId) openTab(projectId, null);
      },
      focusSearch,
      commandPalette: () => setPaletteOpen(true),
      openProject: () => setLauncherOpen(true),
      recoverSessions: () => openRecovery(),
      toggleSplit,
      focusOtherPane,
      toggleSidebar,
      toggleTopBar,
      // Con la oficina delante no se ve qué chat se cerraría: el atajo cierra la oficina.
      closeTab: officeOpen ? toggleOffice : closeActiveTab,
      nextTab: () => cycleTab(1),
      prevTab: () => cycleTab(-1),
      selectTab: selectTabByIndex,
      toggleOffice,
      toggleSettings: () => {
        if (settingsOpen) window.dispatchEvent(new Event("trex:settings-close"));
        else openSettings();
      },
      toggleTheme,
      openInExplorer: () => {
        const projectId = configRef.current?.ui.activeProjectId;
        if (projectId) revealProject(projectId);
      },
      increaseFont: () => changeFontSize(1),
      decreaseFont: () => changeFontSize(-1),
      resetFont: resetFontSize,
    },
    { enabled: config !== null && workspaceReady, settingsOpen: settingsPresence.value !== null,
      modalOpen: workspacePresence.value !== null || palettePresence.value !== null || launcherPresence.value !== null || usagePresence.value !== null || recoveryPresence.value !== null || imagePreviewPresence.value !== null || handoffPresence.value !== null || workflowPresence.value !== null,
      bindings:config?.settings.shortcuts,
      // Sin carpetas de proyectos el atajo no existe: la combinación sigue llegando a la terminal.
      inactive: config?.settings.projectLauncher.roots.length ? undefined : LAUNCHER_INACTIVE },
  );

  // --- Datos derivados para la interfaz ---------------------------------------------

  /** Proyectos visibles: filtrado en vivo por nombre y por ruta, sin acentos. */
  const visibleProjects = useMemo(() => {
    const all = config ? filterProjects(userProjects(config.projects), config.ui.projectFilter) : [];
    const needle = normalizeText(search);
    if (!needle) return all;
    return all.filter(
      (project) =>
        normalizeText(project.name).includes(needle) ||
        normalizeText(project.path).includes(needle) ||
        tabs.some((tab) => tab.projectId === project.id && normalizeText(sessionLabel(tab)).includes(needle)),
    );
  }, [config?.projects, config?.ui.projectFilter, search, tabs]);
  // La oficina tiene las mismas plantas que proyectos hay en la barra. La búsqueda no cuenta: solo dura mientras se escribe.
  const officeProjects = useMemo(() => {
    if (!config) return [];
    const general = config.settings.showGeneral || isGeneral(activeProjectId) ? config.projects.filter(project => isGeneral(project.id)) : [];
    return [...general, ...shelfOf(userProjects(config.projects), config.ui.projectFilter)].map(project => project.id);
  }, [config?.projects, config?.ui.projectFilter, config?.settings.showGeneral, activeProjectId]);
  // El menú de la bandeja dice cuántos agentes trabajan; solo se avisa cuando cambia la cuenta.
  const trayCounts = trayActivity(tabs);
  useEffect(() => {
    if (IS_WINDOWS) reportTrayActivity({ working: trayCounts.working, waiting: trayCounts.waiting });
  }, [trayCounts.working, trayCounts.waiting]);
  // El móvil agrupa las sesiones por proyecto en el mismo orden que la barra lateral, con General delante.
  useEffect(() => { remoteBridge.setProjectOrder([GENERAL_ID, ...userProjects(config?.projects ?? NO_PROJECTS).map(project => project.id)]); }, [config?.projects]);
  // Encargos y mensajes entre proyectos: los chats abiertos que pueden recibir uno.
  useEffect(() => {
    projectChatsStore.set(tabs.filter(usesChatView).filter(tab => !tab.agentTeam && !tab.agentRoom && !tab.workflow && !tab.exited)
      .map(tab => ({ session: tab.id, projectId: tab.projectId, label: sessionLabel(tab), provider: tab.kind, busy: tab.activity !== "idle" })));
  }, [tabs]);
  // Un encargo llega sin tarjeta de aprobación: trex le da el chat libre de ese proyecto o abre uno sin cambiar
  // de pestaña (también si el agente pidió un chat nuevo). Lo frenan, si acaso, los permisos de ese chat. Si
  // guardarlo falla, se repite con el mismo chat.
  const assignedChanges = useRef(new Map<string, string | null>());
  const provisionProject = useCallback((request: ProjectRequest) => {
    if (assignedChanges.current.has(request.id)) return;
    assignedChanges.current.set(request.id, null);
    const id = request.projectLaunchRevision ? `t-${request.id}-${request.projectLaunchRevision}` : `t-${request.id}`;
    const prepareAndOpen = async () => {
      if (!configRef.current || !saveAllowedRef.current) throw new Error("Trex no puede guardar proyectos con la configuración actual.");
      const source = tabsRef.current.find(tab => tab.id === request.fromSession);
      if (source?.chatMode === "plan" || automaticChatTurns.has(request.fromSession))
        throw new Error("Pide la creación del proyecto con un mensaje en un chat en modo de trabajo.");
      const registered = await projectRequestPrepareProject(request.id);
      if (registered === null || !projectRequestsStore.get().some(entry => entry.id === request.id && entry.status === "approved")) return;
      if (!registered) {
        const current = configRef.current;
        if (!current) return;
        const path = normalizePath(request.toProject);
        const existing = current.projects.find(project => normalizePath(project.path) === path);
        if (existing) {
          if (existing.id !== request.toProjectId) throw new Error("La carpeta ya está registrada en Trex con otro proyecto.");
          if (saveFailedRef.current) setConfig(previous => previous && { ...previous });
          return;
        }
        const project: Project = {
          id: request.toProjectId, name: request.toName, path: request.toProject,
          color: PROJECT_COLORS[userProjects(current.projects).length % PROJECT_COLORS.length],
          createdAt: request.createdAt, lastOpenedAt: null,
        };
        setConfig(previous => previous && !previous.projects.some(item => normalizePath(item.path) === path)
          ? { ...previous, projects: [...previous.projects, project],
              ui: { ...previous.ui, projectFilter: includeAddedProject(previous.ui.projectFilter, project.id) } }
          : previous);
        return;
      }
      const restored = tabsRef.current.find(tab => tab.id === id);
      const chat = restored?.id ?? openProjectChat(request.toProjectId, { id, title: request.toName });
      if (!chat) throw new Error("El proyecto ya está añadido. Trex necesita un perfil de agente compatible para abrir el chat.");
      const profile = tabsRef.current.find(tab => tab.id === chat)?.profileId ?? undefined;
      // Si el guardado de la asignación falla, la próxima vuelta reutiliza la pestaña.
      await projectRequestAssign(request.id, chat, profile).catch(error => console.warn(formatError(error)));
    };
    void prepareAndOpen().catch(error => persist(() => projectRequestFinish(request.id, "failed", formatError(error), null)))
      .finally(() => assignedChanges.current.delete(request.id));
  }, [openProjectChat]);

  useEffect(() => projectRequestsStore.subscribe(() => {
    for (const request of projectRequestsStore.get()) {
      if (request.kind !== "change" || request.status !== "approved" || request.toSession || request.createProject) continue;
      const assigned = assignedChanges.current.get(request.id);
      if (assigned === null) continue;
      if (request.chatTitle) {
        const id = `t-${request.id}`;
        const source = tabsRef.current.find(tab => tab.id === request.fromSession && tab.projectId === request.toProjectId);
        assignedChanges.current.set(request.id, null);
        void (async () => {
          const restored = tabsRef.current.find(tab => tab.id === id);
          if (!restored) {
            if (!source || !usesChatView(source) || !source.profileId || source.exited || source.agentRoom || source.agentTeam || source.workflow)
              throw new Error("El chat de origen ya no está disponible para abrir el encargo con su cuenta.");
            if (automaticChatTurns.has(source.id))
              throw new Error("Abre chats nuevos desde un encargo que hayas pedido en el chat de origen.");
            const workspace = request.isolated ? await projectRequestWorkspace(request.id, configRef.current?.settings.worktreeRoot) : source.workspace;
            if (!projectRequestsStore.get().some(entry => entry.id === request.id && entry.status === "approved")) return;
            if (!openTab(source.projectId, source.profileId, undefined, undefined, undefined, undefined, undefined, undefined, true,
              { id, title: request.chatTitle!, source, workspace }))
              throw new Error("La cuenta del chat de origen ya no está disponible.");
          }
          // Los reintentos usan siempre la misma pestaña, incluso después de restaurar Trex.
          const result = await persist(() => projectRequestAssign(request.id, id, source?.profileId ?? restored?.profileId ?? undefined));
          if (!result) assignedChanges.current.set(request.id, id);
        })().catch(error => {
          void projectRequestFinish(request.id, "failed", formatError(error), null).catch(reason => {
            assignedChanges.current.delete(request.id);
            console.warn(formatError(reason));
          });
        });
        continue;
      }
      const free = request.newChat ? null : defaultChangeChat(projectChatsStore.get(), request.toProjectId)?.session;
      const chat = assigned ?? free ?? openProjectChat(request.toProjectId);
      if (!chat) { assignedChanges.current.set(request.id, null); continue; }
      assignedChanges.current.set(request.id, null);
      void projectRequestAssign(request.id, chat).catch(error => {
        console.warn(`Encargo de ${request.fromName}: ${formatError(error)}`);
        assignedChanges.current.set(request.id, chat);
      });
    }
  }), [openProjectChat, openTab]);
  // Mensajes entre agentes: van al chat del otro proyecto que tiene sentido (el que mandó el mensaje que
  // contestan, el que ya habló con quien escribe, o el libre de ese proyecto) y pasan a otro si ese chat se
  // cerró. Sin ningún chat abierto en ese proyecto esperan a que abras uno: no se arranca un agente solo para leerlos.
  const routedMessages = useRef(new Map<string, string>());
  useEffect(() => {
    const route = (): void => {
      const all = projectRequestsStore.get(), chats = projectChatsStore.get();
      const open = (session?: string | null): session is string => !!session && chats.some(chat => chat.session === session);
      for (const request of all) {
        if (request.kind !== "message" || request.status !== "approved" || open(request.toSession)) continue;
        const recent = [...all].reverse();
        const original = request.replyTo ? all.find(entry => entry.id === request.replyTo) : undefined;
        const talked = recent.find(entry => entry.kind === "message" && entry.toSession === request.fromSession
          && projectKey(entry.fromProject) === projectKey(request.toProject) && open(entry.fromSession));
        const worked = recent.find(entry => entry.fromSession === request.fromSession && entry.toProjectId === request.toProjectId && open(entry.toSession));
        const chat = [original?.fromSession, talked?.fromSession, worked?.toSession].find(open) ?? defaultChangeChat(chats, request.toProjectId)?.session;
        if (!chat || routedMessages.current.get(request.id) === chat) continue;
        routedMessages.current.set(request.id, chat);
        void projectRequestAssign(request.id, chat).catch(error => {
          routedMessages.current.delete(request.id);
          console.warn(`Mensaje de ${request.fromName}: ${formatError(error)}`);
        });
      }
    };
    const stopRequests = projectRequestsStore.subscribe(route), stopChats = projectChatsStore.subscribe(route);
    route();
    return () => { stopRequests(); stopChats(); };
  }, []);

  // Control remoto: el móvil ve todos los proyectos (no solo los que tienen chats) y los
  // perfiles con los que puede abrir uno. Los que se abren como terminal no: el móvil no los maneja.
  useEffect(() => {
    if (!config) return;
    const installed = profilesForInstallation(config.settings, trexInstalled);
    const preferred = defaultProfile({ ...config.settings, profiles: installed });
    const catalog: RemoteCatalog = {
      projects: [...config.projects.filter(project => isGeneral(project.id)), ...userProjects(config.projects)].map((project, order) => ({ id: project.id, name: project.name, path: project.path, favorite: !!project.favorite, order })),
      profiles: installed.filter(profile => profile.provider !== "codex" || codexChatSupported(profile.args))
        .map(profile => ({ id: profile.id, name: profile.name, provider: profile.provider, isDefault: profile.id === preferred.id,
          // Los modos que no se eligen (Antigravity los consulta al conectar) no se ofrecen en el móvil.
          modes: agentPermissionOptions(profile.provider).filter(option => option.value),
          mode: config.ui.chatModes?.[profile.provider] ?? defaultAgentPermission(profile.provider) })),
    };
    remoteBridge.setCatalog(catalog);
  }, [config?.projects, config?.settings, config?.ui.chatModes, trexInstalled]);

  // Control remoto: lo que el móvil pide fuera de un chat abierto, por los mismos caminos que la interfaz.
  useEffect(() => remoteBridge.setRequestHandler(async (action: RemoteRequestAction) => {
    const current = configRef.current;
    if (!current) throw new Error("trex aún está cargando. Prueba en unos segundos.");
    const projectOf = (id: string) => {
      const found = current.projects.find(item => item.id === id);
      if (!found) throw new Error("Ese proyecto ya no existe en el PC.");
      return found;
    };
    const chatProfileOf = (id: string) => {
      const found = profilesForInstallation(current.settings, trexInstalledRef.current).find(item => item.id === id);
      if (!found) throw new Error("Ese asistente ya no está configurado en el PC.");
      if (found.provider === "codex" && !codexChatSupported(found.args)) throw new Error("Ese perfil se abre como terminal: desde el móvil solo se dirigen chats.");
      return found;
    };
    switch (action.kind) {
      case "open": {
        const project = projectOf(action.project);
        const profile = chatProfileOf(action.profile);
        // Se comprueba antes de abrir nada: un modo que el asistente no tiene no abre la pestaña.
        const mode = action.mode;
        if (mode !== null && !validAgentPermission(profile.provider, mode)) throw new Error("Ese modo de permisos no existe para este asistente.");
        let conversation: Conversation | undefined;
        if (action.conversation) {
          const { id, title } = action.conversation;
          if (!(profile.provider === "antigravity" ? validAcpId(id) : validConversationId(id))) throw new Error("Esa conversación no es válida.");
          // Si ya está abierta, se vuelve a ella en vez de abrirla dos veces (como en el escritorio).
          const existing = tabsRef.current.find(tab => !tab.exited && tab.profileId === profile.id && tab.conversationId === id);
          if (existing) return { session: existing.id };
          conversation = { id, provider: profile.provider, title: title || "Conversación", cwd: project.path, updatedAt: Date.now() };
        }
        const session = openTab(project.id, profile.id, conversation, undefined, action.model);
        if (!session) throw new Error("No se pudo abrir el chat en el PC.");
        // Esfuerzo, velocidad y permisos elegidos en el móvil: se aplican antes de que el chat arranque.
        const effort = normalizeEffortChoice(action.effort);
        if (effort || action.fast !== null || mode) {
          setTabs(previous => previous.map(tab => tab.id === session
            ? { ...tab, chatEffort: effort ?? tab.chatEffort ?? null, chatFast: action.fast ?? tab.chatFast ?? null, chatMode: mode ?? tab.chatMode } : tab));
        }
        const warning = action.text.trim() ? await sendWhenReady(session, action.text.trim()) : null;
        return warning ? { session, warning } : { session };
      }
      case "close": {
        const tab = tabsRef.current.find(item => item.id === action.session);
        if (!tab) throw new Error("Ese chat ya no está abierto en el PC.");
        if (!usesChatView(tab)) throw new Error("Desde el móvil solo se cierran chats.");
        await closeTab(tab.id, undefined, true);
        return null;
      }
      case "favorite": {
        projectOf(action.project);
        if (isGeneral(action.project)) throw new Error("General no es un proyecto: siempre aparece el primero.");
        setConfig(previous => previous ? { ...previous, projects: previous.projects.map(item =>
          item.id === action.project ? { ...item, favorite: action.favorite } : item) } : previous);
        return null;
      }
      case "conversations": {
        const project = projectOf(action.project);
        const profile = chatProfileOf(action.profile);
        if (!canResume(launchForProfile(current.settings, profile), profile.provider)) {
          throw new Error("Este perfil ya contiene opciones de recuperación o un modo especial: elige otro para retomar conversaciones.");
        }
        const list = await listProfileConversations(profile, current.settings, project.path);
        return { conversations: [...list].sort((a, b) => b.updatedAt - a.updatedAt).slice(0, 60)
          .map(item => ({ id: item.id, title: item.title, updatedAt: item.updatedAt })) };
      }
      case "models": {
        const project = projectOf(action.project);
        const profile = chatProfileOf(action.profile);
        const models = (await loadProfileModels(profile, current.settings, project.path)).filter(item => normalizeModelChoice(item.value));
        return { models: models.map(item => ({ value: item.value, label: item.value === "default" ? "Recomendado por el asistente" : modelName(item),
          description: modelDescription(item, models), featured: !!item.featured,
          // Lo mismo que ofrece el selector del chat: niveles reconocidos y la velocidad rápida si la hay.
          efforts: item.efforts.filter(level => EFFORT_LEVELS[level]).map(level => ({ value: level, label: EFFORT_LEVELS[level].label, hint: EFFORT_LEVELS[level].hint })),
          defaultEffort: item.defaultEffort && EFFORT_LEVELS[item.defaultEffort] ? item.defaultEffort : null,
          fast: item.fast ? { hint: item.fast.hint } : null })) };
      }
    }
  }), [openTab, closeTab, setTabs]);

  if (!config || !workspaceReady) return <Splash />;

  const activeProject = config.projects.find((project) => project.id === activeProjectId) ?? null;
  const availableProfiles = profilesForInstallation(config.settings, trexInstalled);
  const preferredProfile = defaultProfile({ ...config.settings, profiles: availableProfiles });
  const standardClaude = preferredProfile.provider === "claude" && preferredProfile.command === "claude";
  const claudeMissing = standardClaude && claudeInfo !== null && !claudeInfo.found;
  const listedProjects = userProjects(config.projects);
  const generalSpace = config.projects.find(project => isGeneral(project.id)) ?? null;
  // Oculto en Ajustes, vuelve a verse mientras se está usando: si no, no habría forma de situarse.
  const shownGeneral = config.settings.showGeneral || isGeneral(activeProjectId) ? generalSpace : null;
  // Sin proyectos se ve la bienvenida, salvo que se esté usando General.
  const hasProjects = listedProjects.length > 0 || activeProject !== null || tabs.length > 0;
  const selectedTab = projectTabs.find(tab => tab.id === activeTabId);
  const chatCanvas = !officeOpen && !split && !!selectedTab && usesChatView(selectedTab)
    && !(hasProjects && claudeMissing && !bannerDismissed);
  // Las claves conservan cada PTY; el orden del DOM sigue el orden visual para Tab.
  const terminalTabs = split ? [...tabs].sort((a,b) => {
    const position = (tab: TabState): number => tab.projectId === activeProjectId && split.panes.includes(tab.id) ? split.panes.indexOf(tab.id) : 4;
    return position(a) - position(b);
  }) : tabs;
  const paletteCommands: PaletteCommand[] = [
    {id:"split",label:split ? "Unir terminales" : "Dividir terminales",group:"Acciones",shortcut:config.settings.shortcuts.toggleSplit,run:toggleSplit,disabled:!activeProject || !projectTabs.length},
    {id:"grid",label:"Cuatro terminales · cuadrícula 2 × 2",group:"Acciones",run:()=>changeSplit("grid"),disabled:!activeProject || !projectTabs.length},
    {id:"rotate",label:"Cambiar división horizontal / vertical",group:"Acciones",run:()=>{if(split) changeSplit(split.direction === "columns" ? "rows" : "columns");},disabled:!split || split.direction === "grid"},
    {id:"attention",label:"Bandeja de atención",group:"Conversaciones",run:()=>setWorkspaceSection("attention")},
    {id:"search-chat-content",label:"Buscar en conversaciones",group:"Conversaciones",run:()=>setWorkspaceSection("search")},
    {id:"deliveries",label:"Entregables del proyecto",group:"Conversaciones",run:()=>setWorkspaceSection("files"),disabled:!activeProject},
    {id:"recover",label:"Recuperar conversación",group:"Acciones",shortcut:config.settings.shortcuts.recoverSessions,run:()=>openRecovery(),disabled:!activeProject},
    {id:"usage",label:"Ver uso de las cuentas",detail:"Sesión de 5 horas y semana de cada perfil",group:"Acciones",run:openUsage},
    {id:"office",label:officeOpen ? "Cerrar la oficina" : "Abrir la oficina",detail:"Todos los chats abiertos, dibujados",group:"Acciones",shortcut:config.settings.shortcuts.toggleOffice,run:toggleOffice},
    {id:"settings",label:"Abrir ajustes",group:"Acciones",shortcut:config.settings.shortcuts.toggleSettings,run:openSettings},
    {id:"theme",label:"Cambiar tema claro / oscuro",group:"Acciones",shortcut:config.settings.shortcuts.toggleTheme,run:toggleTheme},
    {id:"sidebar",label:"Mostrar / ocultar barra lateral",group:"Acciones",shortcut:config.settings.shortcuts.toggleSidebar,run:toggleSidebar},
    {id:"folder",label:"Abrir carpeta del proyecto",group:"Acciones",run:()=>{if(activeProject) revealProject(activeProject.id);},disabled:!activeProject},
    {id:"add",label:"Añadir proyecto",group:"Acciones",run:()=>void addProject()},
    {id:"launcher",label:"Abrir proyecto con un agente…",detail:config.settings.projectLauncher.roots.length ? "Busca en tus carpetas de proyectos" : "Elige antes tus carpetas de proyectos",group:"Acciones",
      shortcut:config.settings.projectLauncher.roots.length ? config.settings.shortcuts.openProject : undefined,run:()=>setLauncherOpen(true)},
    {id:"shell",label:"Nueva terminal",group:"Crear sesión",shortcut:config.settings.shortcuts.newShellTab,run:()=>{if(activeProject)openTab(activeProject.id,null);},disabled:!activeProject},
    {id:"agent-workflow",label:"Planear y ejecutar con agentes…",detail:"Elige un agente y un modelo para cada etapa",group:"Crear sesión",run:()=>{if(activeProject)openWorkflow(activeProject.id);},disabled:!activeProject || isGeneral(activeProject.id)},
    {id:"general-chat",label:"Nuevo chat en General",detail:"Fuera de tus proyectos",group:"Crear sesión",shortcut:config.settings.shortcuts.newGeneralChat,run:openGeneralChat,disabled:!generalSpace},
    ...availableProfiles.map(profile=>({id:`profile-${profile.id}`,label:`Nueva sesión · ${profile.name}`,detail:profile.command,group:"Crear sesión",run:()=>{if(activeProject)openTab(activeProject.id,profile.id);},disabled:!activeProject})),
    ...(generalSpace ? [{id:"project-general",label:GENERAL_NAME,detail:"Chats fuera de tus proyectos",group:"Proyectos",run:()=>{setSearch("");selectProject(GENERAL_ID);}}] : []),
    ...listedProjects.map(project=>({id:`project-${project.id}`,label:project.name,detail:project.path,group:"Proyectos",run:()=>{setSearch("");selectProject(project.id);}})),
    ...tabs.map(tab=>({id:`tab-${tab.id}`,label:sessionLabel(tab),detail:config.projects.find(project=>project.id===tab.projectId)?.name,group:"Sesiones abiertas",run:()=>{setSearch("");selectProject(tab.projectId);setActiveTabId(tab.id);}})),
  ];

  return (
    <div className="app">
      <Sidebar
        projects={visibleProjects}
        allProjects={listedProjects}
        general={shownGeneral}
        defaultProfileId={preferredProfile.id}
        onHideGeneral={hideGeneral}
        projectFilter={config.ui.projectFilter}
        onProjectFilterChange={setProjectFilter}
        activeProjectId={activeProjectId}
        sidebarWidth={config.ui.sidebarWidth}
        sidebarCollapsed={config.ui.sidebarCollapsed}
        claudeInfo={standardClaude ? claudeInfo : null}
        profiles={availableProfiles}
        tabs={tabs}
        activeTabId={activeTabId}
        search={search}
        shortcuts={config.settings.shortcuts}
        themeMode={themeMode}
        searchInputRef={searchInputRef}
        onSearchChange={setSearch}
        onAdd={() => void addProject()}
        onSelect={pickProject}
        onQuickOpen={(projectId, profileId) => openTab(projectId, profileId)}
        onWorkflow={projectId => openWorkflow(projectId)}
        onNewShell={projectId => openTab(projectId, null)}
        onRecover={openRecovery}
        selectedSubagent={selectedSubagent}
        onSelectSubagent={(projectId, choice) => {
          subagentTrigger.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
          selectProject(projectId);
          setActiveTabId(choice.tab);
          setSelectedSubagent(choice);
        }}
        onSelectSession={(projectId, tabId) => {
          setSelectedSubagent(undefined);
          selectProject(projectId);
          setActiveTabId(tabId);
        }}
        onCloseSession={(tabId, trigger) => void closeTab(tabId, trigger)}
        onRenameSession={renameTab}
        onReorder={reorderSidebar}
        onRename={renameProject}
        onToggleFavorite={toggleFavorite}
        onDelete={(projectId, trigger, returnFocus) => void deleteProject(projectId, trigger, returnFocus)}
        onReveal={revealProject}
        onCopyPath={copyPath}
        onOpenSettings={openSettings}
        onToggleTheme={toggleTheme}
        officeOpen={officeOpen}
        onToggleOffice={toggleOffice}
        onToggleSidebar={toggleSidebar}
        onResize={setSidebarWidth}
        updates={pendingUpdates}
        onUpdate={runUpdate}
        onDismissUpdate={dismissUpdate}
      />

      <main className={`main${chatCanvas ? " chat-canvas" : ""}`}>
        <button type="button" className="sidebar-reopen tip tip-below" hidden={!config.ui.sidebarCollapsed}
          aria-label="Mostrar barra lateral" aria-controls="workspace-sidebar" aria-expanded="false"
          data-tip={`Mostrar barra lateral (${shortcutLabel(config.settings.shortcuts.toggleSidebar)})`} onClick={toggleSidebar}>
          <PanelIcon size={18} />
        </button>
        <TerminalTabs
          chatToolsRef={setChatToolsHost}
          tabs={projectTabs}
          projects={listedProjects}
          general={shownGeneral}
          activeProjectId={activeProjectId}
          onAddProject={() => void addProject()}
          onNavigate={(projectId, tabId) => {
            setSearch("");
            setSelectedSubagent(undefined);
            selectProject(projectId);
            if (tabId) setActiveTabId(tabId);
          }}
          activeTabId={activeTabId}
          projectName={activeProject?.name ?? "trex"}
          hasProject={activeProjectId !== null}
          profiles={availableProfiles}
          defaultProfileId={preferredProfile.id}
          autoHideTopBar={config.ui.autoHideTopBar}
          onToggleTopBar={toggleTopBar}
          closeToTray={IS_WINDOWS && config.settings.closeToTray}
          onRevealProject={
            activeProjectId ? () => revealProject(activeProjectId) : null
          }
          onNew={(profileId) => {
            if (activeProjectId) openTab(activeProjectId, profileId);
          }}
          onNewShell={() => {
            if (activeProjectId) openTab(activeProjectId, null);
          }}
          onWorkflow={isGeneral(activeProjectId) ? undefined : () => { if (activeProjectId) openWorkflow(activeProjectId); }}
          onOpenSettings={openSettings}
          onOpenProfiles={openProfiles}
          onCommandPalette={() => setPaletteOpen(true)}
          onAttention={() => setWorkspaceSection("attention")}
          waitingCount={tabs.filter(tab => tab.activity === "waiting" && !tab.exited).length}
          onRecover={() => openRecovery()}
          onChangeSplit={changeSplit}
          splitDirection={displayedSplit?.direction ?? null}
          shortcuts={config.settings.shortcuts}
          notices={notices}
          soundEnabled={config.ui.notificationSound}
          liveTabIds={liveTabIds}
          onOpenNotice={openNotice}
          onMarkNoticesRead={() => setNotices(previous => previous.map(notice => ({ ...notice, read: true })))}
          onClearNotices={() => setNotices([])}
          onToggleSound={toggleNotificationSound}
          onPreviewSound={() => void playNotificationSound()}
        />

        {officeOpen && <Suspense fallback={null}><OfficeView tabs={tabs} projects={config.projects} visible={officeProjects} visit={officeVisit}
          activeProjectId={activeProjectId} profiles={availableProfiles} notices={notices} seenAt={tabSeenAt}
          onOpenChat={openSession} onOpenProject={projectId => { setSearch(""); selectProject(projectId); }} onNewChat={openTab} onClose={toggleOffice} /></Suspense>}

        {!officeOpen && hasProjects && claudeMissing && !bannerDismissed && (
          <ClaudeBanner
            hint={claudeInfo?.hint ?? null}
            onHowToInstall={openProfiles}
            onDismiss={() => setBannerDismissed(true)}
          />
        )}

        {hasProjects ? (
          // Con la oficina abierta los chats siguen montados y trabajando, solo que tapados.
          <div className={`terminals${displayedSplit ? ` split-${displayedSplit.direction}` : ""}`} hidden={officeOpen}>
            {terminalTabs.map((tab) => {
              const project = config.projects.find((item) => item.id === tab.projectId);
              if (!project) return null;
              const isActive = tab.id === activeTabId && tab.projectId === activeProjectId;
              const paneIndex = split?.panes.indexOf(tab.id) ?? -1;
              const isVisible = !officeOpen && tab.projectId === activeProjectId && (displayedSplit ? paneIndex !== -1 : isActive);
              const paneStyle = displayedSplit && isVisible ? splitPaneStyle(displayedSplit, paneIndex) : {};
              const chat = usesChatView(tab);
              const child = selectedSubagent?.tab === tab.id ? selectedSubagent : undefined;
              const nativeChild = chat && child?.source === "native" ? child : undefined;
              return (
                <div
                  key={tab.id}
                  className={`terminal-host${chat ? " chat-host" : ""}${nativeChild ? " has-native-subagent" : ""}${split && isVisible ? " split-pane" : ""}${isActive ? " focused-pane" : ""}`}
                  style={{ display: isVisible ? "block" : "none",...paneStyle }}
                  onPointerDownCapture={() => { if(isVisible) setActiveTabId(tab.id); }}
                >
                  {split && isVisible && <SplitPaneHeader layout={split} index={paneIndex} tabs={projectTabs} profiles={availableProfiles}
                    expanded={paneExpanded}
                    onSelect={id => selectPaneSession(paneIndex,id)} onNew={profileId => newPaneSession(paneIndex,profileId)}
                    onRotate={() => changeSplit(split.direction === "columns" ? "rows" : "columns")}
                    onSingle={() => { setActiveTabId(tab.id); setExpandedPaneId(paneExpanded ? null : tab.id); }} />}
                  {chat ? <SessionChat
                    room={tab.agentRoom}
                    agentTeam={tab.agentTeam}
                    selectedTeamMember={child?.source === "team" ? child.id : undefined}
                    onCloseTeamMember={() => setSelectedSubagent(current => current?.tab === tab.id ? undefined : current)}
                    onTeamChange={team => setTabs(previous => previous.map(value => value.id === tab.id && value.agentTeam?.id === team.id ? { ...value, agentTeam: team } : value))}
                    trexInstalled={trexInstalled}
                    onRoomChange={room => changeRoom(tab.id, room)}
                    projectId={project.id}
                    projectRoot={project.path}
                    projectWorktrees={projectWorktrees}
                    profileId={tab.profileId}
                    profileName={tab.profileName}
                    chatToolsHost={chatCanvas && isVisible && !nativeChild ? chatToolsHost : null}
                    sessionTitle={sessionLabel(tab)}
                    jump={chatJump?.session === tab.id ? chatJump.jump : undefined}
                    handoff={tab.handoff}
                    handoffRestored={tab.handoffRestored}
                    workflow={tab.workflow}
                    planningOnly={tab.workflow?.role === "planner"}
                    onWorkflowPlan={implementWorkflow}
                    onWorkflowStatus={workflowStatus}
                    onWorkflowPeer={selectWorkflowPeer}
                    onHandoffRequest={requestHandoff}
                    onPlanHere={tab.agentRoom || tab.agentTeam || isGeneral(project.id) ? undefined : planInChat}
                    onHandoffConsumed={handoffConsumed}
                    provider={tab.kind}
                    sessionId={tab.id}
                    cwd={tab.workspace ?? project.path}
                    projectName={project.name}
                    command={tab.command}
                    args={tab.args}
                    shell={tab.shell}
                    env={tab.env}
                    conversationId={tab.conversationId}
                    mode={tab.chatMode ?? config.ui.chatModes?.[tab.kind] ?? null}
                    model={tab.chatModel ?? null}
                    effort={tab.chatEffort ?? null}
                    fast={tab.chatFast ?? null}
                    settings={config.settings}
                    visible={isVisible}
                    focused={isActive && !nativeChild}
                    onExit={handleTabExit}
                    onRunning={handleTabRunning}
                    onActivity={handleTabActivity}
                    onNotice={handleAgentNotice}
                    onConversation={handleConversation}
                    onTitle={handleChatTitle}
                    onMode={handleChatMode}
                    onModel={handleChatModel}
                    onEffort={handleChatEffort}
                    onMessage={showToast}
                    onOpenProjectAnswer={openProjectAnswer}
                    onOpenSession={openSession}
                  /> : <TerminalTab
                    sessionId={tab.id}
                    cwd={project.path}
                    command={tab.command}
                    args={tab.args}
                    shell={tab.shell}
                    launchMode={tab.launchMode}
                    env={tab.env}
                    launchLabel={tab.profileName}
                    kind={tab.kind}
                    settings={config.settings}
                    visible={isVisible}
                    focused={isActive}
                    onImagePreview={previewImage}
                    onExit={handleTabExit}
                    onTitle={handleTabTitle}
                    onActivity={handleTabActivity}
                    onRunning={handleTabRunning}
                    onNotice={handleAgentNotice}
                    onMessage={showToast}
                  />}
                  {nativeChild && isVisible && chat && <NativeSubagentView key={nativeChild.id} tab={tab.id} id={nativeChild.id}
                    provider={tab.kind} parentLabel={sessionLabel(tab)}
                    onBack={() => { setSelectedSubagent(undefined); subagentTrigger.current?.focus(); }}
                    onOpen={id => setSelectedSubagent({ tab: tab.id, id, source: "native" })} />}
                </div>
              );
            })}
            {displayedSplit && displayedSplit.panes.map((id,index) => id === null && <div key={`empty-${index}`} className="terminal-host split-pane empty-split-pane" style={splitPaneStyle(displayedSplit,index)}>
              <SplitPaneHeader layout={displayedSplit} index={index} tabs={projectTabs} profiles={availableProfiles}
                onSelect={id => selectPaneSession(index,id)} onNew={profileId => newPaneSession(index,profileId)}
                onRotate={() => changeSplit(displayedSplit.direction === "columns" ? "rows" : "columns")} onSingle={() => changeSplit(null)} />
              <div className="split-pane-empty">
                <span className="split-empty-mark" aria-hidden="true"><TerminalIcon size={24} /></span>
                <h3>Panel {index + 1}</h3><p>Elige una sesión arriba o abre una nueva.</p>
                <div className="split-empty-actions">
                  {availableProfiles.map(profile => <button key={profile.id} className="split-empty-action" onClick={() => newPaneSession(index,profile.id)}><AgentIcon kind={profile.provider} activity="idle" /><span>{profile.name}</span></button>)}
                  <button className="split-empty-action" onClick={() => newPaneSession(index,null)}><TerminalIcon /><span>Terminal</span></button>
                </div>
              </div>
            </div>)}
            {displayedSplit && displayedSplit.direction !== "rows" && <SplitDivider layout={displayedSplit} axis="columns" onChange={updateSplit} />}
            {displayedSplit && displayedSplit.direction !== "columns" && <SplitDivider layout={displayedSplit} axis="rows" onChange={updateSplit} />}

            {activeProject && projectTabs.length === 0 && (
              <ProjectHome
                project={activeProject}
                profiles={availableProfiles}
                defaultProfileId={preferredProfile.id}
                shortcuts={config.settings.shortcuts}
                onOpen={(profileId) => openTab(activeProject.id, profileId)}
                onShell={() => openTab(activeProject.id, null)}
                onWorkflow={isGeneral(activeProject.id) ? undefined : () => openWorkflow(activeProject.id)}
                onReveal={() => revealProject(activeProject.id)}
              />
            )}

            {!activeProject && (
              <div className="terminals-empty">
                Selecciona un proyecto en la barra lateral para empezar.
              </div>
            )}
          </div>
        ) : !officeOpen && (
          <WelcomeScreen
            claudeInfo={claudeInfo}
            codexInfo={codexInfo}
            onAddProject={() => void addProject()}
            onOpenSettings={openProfiles}
            onRedetect={redetectClaude}
          />
        )}
      </main>

      {settingsPresence.value && (<Suspense fallback={null}>
        <SettingsPanel
          surfaceRef={settingsSurfaceRef}
          entering={settingsPresence.entering}
          leaving={settingsPresence.leaving}
          settings={config.settings}
          cwd={activeProject?.path}
          appInfo={appInfo}
          claudeInfo={claudeInfo}
          codexInfo={codexInfo}
          initialSection={settingsInitialSection}
          cliUpdates={cliUpdates}
          onUpdateCli={updateCli}
          onSave={updateSettings}
          onClose={() => setSettingsOpen(false)}
          onRedetect={redetectClaude}
        />
      </Suspense>)}

      {trexChecked && serverAway && <Suspense fallback={null}>
        <ProjectRequestsHost settings={config.settings} projects={config.projects} trexInstalled={trexInstalled} onOrphan={handleOrphanAnswer} onProvision={provisionProject} /></Suspense>}

      {toast && (
        <Toast key={toast.id} message={toast.message} onDismiss={() => setToast(null)} />
      )}
      {workflowPresence.value && <Suspense fallback={null}><AgentWorkflowDialog project={workflowPresence.value} profiles={availableProfiles}
        initialExecutor={(() => { const source = workflowSourceRef.current; const tab = source && tabs.find(item => item.id === source.context.source.sessionId);
          return tab?.profileId ? { profileId: tab.profileId, model: tab.chatModel ?? null, effort: tab.chatEffort ?? null } : undefined; })()}
        settings={config.settings} onClose={closeWorkflow} onStart={startWorkflow} onStartTeam={startTeam} submitting={workflowSubmitting} error={workflowError}
        entering={workflowPresence.entering} leaving={workflowPresence.leaving} surfaceRef={workflowSurfaceRef} /></Suspense>}
      {handoffPresence.value && <HandoffDialog {...handoffPresence.value}
        profiles={availableProfiles} settings={config.settings} onClose={closeHandoff}
        onContinue={continueHandoff} submitting={handoffSubmitting}
        entering={handoffPresence.entering} leaving={handoffPresence.leaving} surfaceRef={handoffSurfaceRef} />}
      {workspacePresence.value && <Suspense fallback={null}><ChatWorkspaceDialog
        initial={workspacePresence.value} onClose={() => setWorkspaceSection(null)} tabs={tabs} projects={config.projects}
        profiles={config.settings.profiles} shell={config.settings.shell}
        projectId={activeProjectId} onSession={openSession} onMessage={openWorkspaceMessage}
        surfaceRef={workspaceSurfaceRef} entering={workspacePresence.entering} leaving={workspacePresence.leaving} /></Suspense>}
      {palettePresence.value && <Suspense fallback={null}><CommandPalette commands={paletteCommands} onClose={()=>setPaletteOpen(false)}
        surfaceRef={paletteSurfaceRef} entering={palettePresence.entering} leaving={palettePresence.leaving} /></Suspense>}
      {launcherPresence.value && <Suspense fallback={null}><ProjectLauncher projects={listedProjects} roots={config.settings.projectLauncher.roots}
        profiles={availableProfiles} initialProfileId={launcherProfileId(config.settings.projectLauncher, availableProfiles.map(profile => profile.id), preferredProfile.id)}
        shortcut={config.settings.projectLauncher.roots.length ? config.settings.shortcuts.openProject : null} onLaunch={launchProject} onAddRoot={() => void addLauncherFolder()} onClose={()=>setLauncherOpen(false)}
        surfaceRef={launcherSurfaceRef} entering={launcherPresence.entering} leaving={launcherPresence.leaving} /></Suspense>}
      {usagePresence.value && <Suspense fallback={null}><UsageDialog settings={config.settings} onClose={()=>setUsageOpen(false)}
        surfaceRef={usageSurfaceRef} entering={usagePresence.entering} leaving={usagePresence.leaving} /></Suspense>}
      {recoveryPresence.value && <Suspense fallback={null}><RecoverConversations project={recoveryPresence.value} settings={config.settings} profiles={availableProfiles}
        defaultProfileId={preferredProfile.id} tabs={tabs} onClose={()=>setRecoveryProject(null)}
        surfaceRef={recoverySurfaceRef} entering={recoveryPresence.entering} leaving={recoveryPresence.leaving} onResume={(project,profile,conversation)=>{
        const surface = recoverySurfaceRef.current;
        setRecoveryProject(null);
        // La sesión recibe el foco cuando la ventana de recuperación ya ha
        // liberado el fondo, también si el proceso arranca inmediatamente.
        requestAnimationFrame(() => waitForMotion(surface, () => requestAnimationFrame(() => {
          const existing=conversationTab(tabsRef.current,profile.id,conversation.id);
          if(existing) { selectProject(existing.projectId); setActiveTabId(existing.id); }
          else { try { openTab(project.id,profile.id,conversation); } catch(error) { showToast(formatError(error)); } }
        })));
      }} /></Suspense>}
      {shownImagePreview && <FeatureDialog title="Vista previa de la captura" onClose={()=>dismissImage(false)}
        surfaceRef={imagePreviewSurfaceRef} entering={imagePreviewPresence.entering} leaving={imagePreviewPresence.leaving}
        footer={<><button className="btn btn-ghost" onClick={()=>dismissImage(false)}>Cancelar</button><button className="btn btn-primary" onClick={()=>dismissImage(true)}>Pegar imagen</button></>}>
        {shownImagePreview.image.preview ? <img className="clipboard-preview" src={shownImagePreview.image.preview} alt="Captura que se adjuntará al asistente" /> : <p>No se pudo mostrar la vista previa.</p>}
        <p className="feature-hint">{shownImagePreview.image.width} × {shownImagePreview.image.height} px · {sessionLabel(tabs.find(tab=>tab.id===shownImagePreview.tabId) ?? {subtitle:"Sesión",oscTitle:null,kind:"shell"})}</p><p className="feature-hint">Se adjunta a la sesión. El mensaje se envía cuando pulses Enter en el asistente.</p>
      </FeatureDialog>}
    </div>
  );
}

// --- Raíz: proveedor de diálogos --------------------------------------------------

/**
 * Envuelve la aplicación con el host de diálogos propios (los nativos del
 * sistema ya no se usan). Se monta una única vez para toda la vida de la app.
 */
export default function App() {
  return (
    <DialogProvider>
      <ImageViewerProvider>
        <FileViewerProvider>
          <AppShell />
        </FileViewerProvider>
      </ImageViewerProvider>
      <TooltipProvider />
    </DialogProvider>
  );
}

// --- Pantalla de carga -----------------------------------------------------------

function Splash() {
  return (
    <div className="splash">
      <div className="splash-logo"><span className="loader loader-lg" aria-hidden="true" /></div>
      <div className="splash-name">trex</div>
      <div className="splash-sub" role="status">Cargando configuración…</div>
    </div>
  );
}
