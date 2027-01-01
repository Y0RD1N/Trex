import { activeControl, controlNames } from "../controlActivity";
import { ControlActivity, ControlRegistration, WorkingTime } from "./chat/ControlActivity";
import { formatClock } from "../timeFormat";
import GitPanel from "./chat/GitPanel";
import { useChatPullRequests } from "../hooks/useChatPullRequests";
import type { ProjectWorktrees } from "../hooks/useWorktrees";
import { parseEditConflict } from "../editConflict";
import PatchConflict from "./chat/PatchConflict";
import { BranchIcon, GlobeIcon, MemoryIcon } from "./Icons";
/**
 * ChatView: sesión de Claude Code o de Codex como conversación.
 *
 * El proveedor corre en el backend sin terminal (`claude -p` con stream-json o
 * `codex app-server`); su hook traduce el protocolo a un estado común y esta
 * vista pinta el hilo, la caja de texto y la bandeja de ajustes. Igual que
 * TerminalView, se monta una vez por pestaña y el padre la oculta con
 * display:none, así que el proceso y el hilo se conservan al cambiar de sesión.
 */
import { createPortal } from "react-dom";
import { lazy, memo, Suspense, useCallback, useDeferredValue, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { formatError, gitBranch, listProjectFiles, readClipboard } from "../api";
import { MAX_IMAGES, prepareImage, readClipboardImage, readImageFile, type ChatAttachment } from "../chatImages";
import { MAX_FILES, isImagePath, pathName, saveAttachment, type ChatFile } from "../chatFiles";
import { KIND_LABELS, fileInfo, fileKind, formatBytes, openFile } from "../sharedFiles";
import { matchesPasteShortcut } from "../paste";
import {
  chatActivity, contextPercent, contextTokensLabel, conversationTitle, currentModel, effortLabel, fastSpeed, modelName, pendingPermissions,
  shownUsage, supportedEfforts, type ChatItem, type OutgoingImage, type PermissionItem, type QuestionChoice,
} from "../chatState";
import { messageAttachments } from "../chatMessages";
import { activeImageJob, imagesAllowed, placeImageJobs } from "../imageGeneration";
import { imageBridge, useImages } from "../images";
import { ImageConsent, ImageContext, ImageJobs, ImageStudio, NativeImage } from "./ImageStudio";
import { ImageIcon } from "./Icons";
import { pendingTextQuestion, textQuestionAnswer } from "../chatQuestions";
import {
  fileReference, imageReference, insertImageReferences, moveSelection, referenceParts, removeImageReference, splitAttachedFiles,
  withAttachedFiles, type TextSelection,
} from "../imageReferences";
import { completedWork, type SummaryCache } from "../workSummary";
import { resetLabel } from "../planUsage";
import { applySuggestion, buildSuggestions, findTrigger, insertTrigger, localCommand, parseCommand, type Suggestion } from "../chatCommands";
import type { AgentActivity, AgentNoticeKind, AgentProvider, Settings } from "../types";
import { isGeneral } from "../general";
import { MIN_WORK_MS } from "../agentNotices";
import { reducedMotion } from "../visualDesign";
import { enterAfterPaint } from "../motion";
import type { ChatSession, ChatSessionOptions } from "../hooks/chatSession";
import { useClaudeChat } from "../hooks/useClaudeChat";
import { useCodexChat } from "../hooks/useCodexChat";
import { useServerChat } from "../hooks/useServerChat";
import { serverOn } from "../engine";
import { useTrexChat } from "../hooks/useTrexChat";
import { useAntigravityChat } from "../hooks/useAntigravityChat";
import { useHandoffDelivery } from "../hooks/useHandoffDelivery";
import { useAgentWorkflow } from "../hooks/useAgentWorkflow";
import type { AgentWorkflow } from "../agentWorkflow";
import { dispatchQueuedMessage, INBOX_WAKE, type QueuedMessage } from "../messageQueue";
import { useTurnDelivery } from "../hooks/useTurnDelivery";
import { createHandoffContext, type HandoffContext, type HandoffReference } from "../handoff";
import AgentIcon from "./AgentIcon";
import { ChatGreeting } from "./chat/ChatGreeting";
import Select, { type SelectOption } from "./Select";
import { useDictation } from "../hooks/useDictation";
import type { VoiceDictated } from "../voice";
import { applyLiveDraft, editLiveDraft, startLiveDraft, type LiveDraft } from "../dictationDraft";
import { AlertIcon, ArrowDownIcon, ArrowUpIcon, CloseIcon, CollapseRightIcon, FolderIcon, GaugeIcon, HistoryIcon, InfoIcon, ListIcon, MapIcon, MicIcon, PaperclipIcon, PencilIcon, ProfilesIcon, RotateIcon, SessionsIcon, ShieldIcon, SparkIcon, StopIcon, TerminalIcon } from "./Icons";
import { AssistantText, Notice, PermissionCard, Thinking, ToolRow, UserMessage } from "./chat/ChatItems";
import { ModelMenu } from "./chat/ModelMenu";
import ComposerSettings, { ComposerMoreMenu, type ComposerAction } from "./chat/ComposerSettings";
import UsageMenu from "./chat/UsageMenu";
import { FileBadge, SharedFilesContext } from "./chat/SharedFiles";
import { useImageViewer } from "./ImageViewer";
import { useStableCallback } from "../hooks/useStableCallback";
import { loadedMemory, MEMORY_CHANGED, syncMemorySoon } from "../memory";
import { withSharedSkills } from "../skills";
import QuestionPanel from "./chat/QuestionPanel";
import { useRemoteSession } from "../remoteBridge";
import { chatVoiceDetail } from "../voiceContext";
import { currentActivity, lastActivityAt, pendingItem, remoteDetail, remoteNeed, remoteStatus, type RemoteFile } from "../remoteProtocol";
import Suggestions from "./chat/Suggestions";
import WorkSummary from "./chat/WorkSummary";
import { useChatGitChanges } from "../hooks/useChatGitChanges";
import { indexChat, sharedDeliveries, type ChatJump } from "../chatWorkspace";
import { GIT_BRANCH_CHANGED } from "./chat/BranchMenu";
import QueuedMessages from "./chat/QueuedMessages";
import TaskPanel from "./chat/TaskPanel";
import WindowScopeDialog from "./chat/WindowScopeDialog";
import WindowActivityDialog from "./chat/WindowActivityDialog";
import MemoryPanel from "./chat/MemoryPanel";
import { UsageToggle } from "./AccountUsage";
import AccountSummary from "./AccountSummary";
import { onUsagePanelRequest, reportLiveUsage } from "../accountUsageStore";
import SubagentActivity from "./chat/AgentActivity";
import ChatWelcome, { type ChatWelcomeContent } from "./chat/ChatWelcome";
import { approachEnd, AT_END, endGap, NEAR_END, scrollFollow, SETTLE_MS, settlesAtEnd, type ScrollFollow, type ScrollPoint } from "../chatScroll";
import { chatDisplayGroups, chatTasks, threadWindowStart, type ChatAttribution, type ChatTask } from "../chatTasks";
import "./ChatView.css";
import "./chat/MessageActions.css";
import BackgroundTerminals from "./chat/BackgroundTerminals";
import ComposerPanel from "./chat/ComposerPanel";
import type { TerminalOwner } from "../agentTerminals";
import { useCoordination, type Coordination } from "../hooks/useCoordination";
import { coordinationHub, notesBlock, notesFor, PEER_WAKE, peersOf, peerTurnNotes, WAKE_LIMIT, withNotes } from "../coordination";
import PeerReply from "./PeerReply";
import PeerSessions, { PeerMessage } from "./chat/PeerSessions";
import { noticeLayout } from "../noticeGroups";
import { DelegatedChatCard, ProjectAnswerMessage, ProjectQuestions } from "./chat/ProjectQuestions";
import { IncomingChanges, ProjectChangeMessage, ProjectMessageCard } from "./chat/ProjectChanges";
import {
  automaticChatTurns, answersMessage, answerTurn, changeTurn, messagesTurn, messageTurn, persist, projectRequestReassign, projectRequestSent, projectRequestsDelivered,
  projectRequestsSnapshot, requestChats, requestDeliverable, type ProjectRequest,
} from "../projectRequests";
import { useIncomingChanges } from "../hooks/useIncomingChanges";
import { useIncomingMessages, useProjectOrphans, useSessionRequests } from "../hooks/useSessionRequests";
import { syncChromeMode } from "../browserConnection";

const BrowserLab = lazy(() => import("./chat/BrowserLab"));

export type ChatViewProps = ChatSessionOptions & {
  toolbar?: ReactNode;
  composerLead?: ReactNode;
  terminalOwners?: TerminalOwner[];
  itemLabels?: Record<string, ChatAttribution>;
  /** Cada motor de un equipo tiene su propio turno. El botón respeta el alcance de su pausa. */
  controlSources?: { id: string; title: string; session: ChatSession; stopGroup: "Pausar equipo" | "Detener flujo" }[];
  /** Abre la conversación completa de un subagente (la tarjeta del hilo deja de mostrar sus pasos). */
  onOpenSubagent?: (memberId: string) => void;
  taskPlan?: ChatTask[];
  taskAuthor?: string;
  voiceTeam?: import("../agentTeam").AgentTeam;
  tasksPaused?: boolean;
  emptyState?: ChatWelcomeContent;
  composerPlaceholder?: string;
  inputLocked?: boolean;
  historyReadOnly?: boolean;
  /** `true`: ya se ocupó de él. `false`: que se envíe como en cualquier chat. */
  onBeforeSend?: (text: string, images: OutgoingImage[], previews: string[]) => boolean | "blocked" | Promise<boolean | "blocked">;
  onQueuedSend?: (message: QueuedMessage) => Promise<boolean>;
  queuedSendReason?: (message: QueuedMessage) => string | null;
  localCommandReason?: (name: string, args: string) => string | null;
  onPlanHere?: (context: HandoffContext, itemIds: string[]) => void;
  projectId?: string;
  projectRoot?: string;
  projectWorktrees?: ProjectWorktrees;
  profileId?: string | null;
  profileName?: string | null;
  sessionTitle?: string;
  jump?: ChatJump;
  handoff?: HandoffReference | null;
  handoffRestored?: boolean;
  workflow?: AgentWorkflow | null;
  onWorkflowPlan?: (tabId: string, runId: string, context?: HandoffContext) => void;
  onWorkflowStatus?: (tabId: string, runId: string, status: AgentWorkflow["status"], error?: string | null) => void;
  onWorkflowPeer?: (tabId: string) => void;
  onHandoffRequest?: (context: HandoffContext) => void;
  onHandoffConsumed?: (tabId: string, id: string) => void;
  provider: AgentProvider;
  projectName: string;
  chatToolsHost?: HTMLDivElement | null;
  settings: Settings;
  visible: boolean;
  focused: boolean;
  onActivity: (tabId: string, activity: AgentActivity) => void;
  onNotice: (tabId: string, kind: AgentNoticeKind) => void;
  onConversation: (tabId: string, conversationId: string) => void;
  onTitle: (tabId: string, title: string) => void;
  /** Modo de permisos elegido: se guarda con la pestaña. */
  onMode: (tabId: string, provider: AgentProvider, mode: string) => void;
  onModel?: (tabId: string, model: string | null) => void;
  onEffort?: (tabId: string, effort: string | null) => void;
  /** Aviso pasajero (toast) para lo que no debe quedar en el hilo. */
  onMessage: (message: string) => void;
  /** Abre como chat normal la conversación con la que otro proyecto contestó una pregunta de este chat. */
  onOpenProjectAnswer?: (request: ProjectRequest) => void;
  /** Muestra la pestaña de otra sesión (el chat del otro proyecto que hace un encargo). */
  onOpenSession?: (session: string) => void;
  /** Arranca el proceso aunque la pestaña no se haya mostrado (para recibir una respuesta). */
  onWake?: () => void;
};

const PROVIDERS: Record<AgentProvider, { name: string; product: string; defaultMode: string; modes: SelectOption[]; otherModes: Record<string, string> }> = {
  antigravity: { name: "Antigravity", product: "Antigravity", defaultMode: "ask", modes: [], otherModes: {} },
  trex: {
    name: "Trex", product: "Trex CLI", defaultMode: "ask",
    modes: [
      { value: "ask", label: "Preguntar", description: "Pide permiso para editar y ejecutar comandos", icon: <ShieldIcon size={13} /> },
      { value: "plan", label: "Planificar", description: "Lee e investiga el proyecto sin modificar archivos", icon: <MapIcon size={13} /> },
      { value: "full", label: "Permitir todo", description: "Edita y ejecuta sin pedir permiso", icon: <AlertIcon size={13} /> },
    ], otherModes: { auto: "Preguntar" },
  },
  claude: {
    name: "Claude", product: "Claude Code", defaultMode: "default",
    modes: [
      { value: "default", label: "Preguntar", description: "Pide permiso antes de editar o ejecutar", icon: <ShieldIcon size={13} /> },
      { value: "acceptEdits", label: "Aceptar ediciones", description: "Edita sin preguntar; pide permiso para comandos", icon: <PencilIcon size={13} /> },
      { value: "plan", label: "Planificar", description: "Investiga y propone un plan sin cambiar nada", icon: <MapIcon size={13} /> },
      { value: "bypassPermissions", label: "Permitir todo", description: "Edita y ejecuta sin preguntar nunca; úsalo con cuidado", icon: <AlertIcon size={13} /> },
    ],
    otherModes: { auto: "Automático", dontAsk: "No preguntar" },
  },
  codex: {
    name: "Codex", product: "Codex", defaultMode: "auto",
    modes: [
      { value: "read-only", label: "Solo lectura", description: "Lee el proyecto y pide permiso para editar o ejecutar", icon: <ShieldIcon size={13} /> },
      { value: "auto", label: "Automático", description: "Edita y ejecuta dentro del proyecto; pregunta antes de salir", icon: <PencilIcon size={13} /> },
      { value: "plan", label: "Planificar", description: "Investiga y propone un plan sin cambiar nada", icon: <MapIcon size={13} /> },
      { value: "full", label: "Permitir todo", description: "Acceso total, sin preguntar nunca; úsalo con cuidado", icon: <AlertIcon size={13} /> },
    ],
    otherModes: {},
  },
};

/** Atajos que ya pegan de forma nativa en una caja de texto. */
const NATIVE_PASTE = ["Ctrl+V", "Meta+V", "Shift+Insert"];
/** Imágenes que se ven en el chat; cualquier otro archivo se adjunta por su ruta. */
const SENDABLE_IMAGES = ["image/png", "image/jpeg", "image/gif", "image/webp"];
const hasFiles = (transfer: DataTransfer | null): boolean => !!transfer && Array.from(transfer.types).includes("Files");
/** Los archivos del proyecto se vuelven a leer si la lista tiene más de esto. */
const FILES_TTL_MS = 20_000;
const SKILLS_TTL_MS = 20_000;
/** Mensajes del hilo que se pintan al abrir una conversación; los anteriores se cargan al subir. */
const THREAD_WINDOW = { items: 60, rows: 40, max: 400 };
const THREAD_STEP = { items: 80, rows: 40, max: 400 };
const NO_ITEMS: ChatItem[] = [];
const scrollPoint = (element: HTMLElement): ScrollPoint => ({ top: element.scrollTop, height: element.scrollHeight, view: element.clientHeight });

/** Pestañas del panel lateral: equipo, uso, tareas, sesiones del proyecto y Git comparten un solo panel. */
type SideTab = "team" | "usage" | "tasks" | "peers" | "git" | "memory" | "lab";
/** Atajos de la caja de mensaje: los mismos disparadores que abren las sugerencias. */
const COMPOSER_HINTS = [
  { char: "/", label: "Comandos", icon: <TerminalIcon /> },
  { char: "$", label: "Skills", icon: <SparkIcon /> },
  { char: "@", label: "Archivos del proyecto", icon: <FolderIcon /> },
] as const;
const SIDE_STORE = "trex.chat-side";
const SIDE_MEMORY = 100;
/** Ancho del chat a partir del cual el panel lateral va junto al hilo; con menos, flota encima (ver `@container chat` en ChatView.css). */
const SIDE_DOCK_MIN_WIDTH = 760;
/** Pestaña recordada para este chat; sin almacenamiento disponible, ninguna. */
function storedSide(sessionId: string): SideTab | "closed" | undefined {
  try {
    const value = (JSON.parse(window.localStorage?.getItem(SIDE_STORE) ?? "{}") as Record<string, unknown>)[sessionId];
    return value === "team" || value === "usage" || value === "tasks" || value === "peers" || value === "git" || value === "lab" || value === "closed" ? value : undefined;
  } catch { return undefined; }
}
function storeSide(sessionId: string, tab: SideTab | null): void {
  try {
    const storage = window.localStorage;
    if (!storage) return;
    const all = JSON.parse(storage.getItem(SIDE_STORE) ?? "{}") as Record<string, string>;
    delete all[sessionId];
    all[sessionId] = tab ?? "closed";
    const keys = Object.keys(all);
    for (const key of keys.slice(0, Math.max(0, keys.length - SIDE_MEMORY))) delete all[key];
    storage.setItem(SIDE_STORE, JSON.stringify(all));
  } catch { /* sin almacenamiento: se recuerda mientras el chat siga abierto */ }
}

export function ChatPanel(props: ChatViewProps & { session: ChatSession; coordination?: Coordination; deferView?: boolean }) {
  const { session, sessionId, cwd, projectName, conversationId, settings, visible, focused } = props;
  const { state, provider } = session;
  const general = isGeneral(props.projectId);
  const [previousPullRequestChat, setPreviousPullRequestChat] = useState<string | null>(null);
  const pullRequests = useChatPullRequests(sessionId, JSON.stringify([provider, props.profileId, props.projectId ?? cwd]),
    state.sessionId ?? (previousPullRequestChat === conversationId ? null : conversationId), state.items, settings.integrations?.github !== false);
  const agent = PROVIDERS[provider];
  // Reserva el texto y los adjuntos al momento: dos pegados en el mismo render
  // no deben reutilizar un número ni sobrescribir las imágenes del otro.
  const [draft, updateDraft] = useState("");
  const draftRef = useRef(draft);
  const [liveDraft, updateLiveDraft] = useState<LiveDraft | null>(null);
  const liveDraftRef = useRef<LiveDraft | null>(null);
  const setLiveDraft = (value: LiveDraft | null): void => {
    if (liveDraftRef.current === value) return;
    liveDraftRef.current = value;
    updateLiveDraft(value);
  };
  const setDraft = (value: string | ((previous: string) => string), dictated = false): void => {
    const next = typeof value === "function" ? value(draftRef.current) : value;
    if (!dictated) setLiveDraft(editLiveDraft(liveDraftRef.current, draftRef.current, next));
    draftRef.current = next;
    updateDraft(next);
  };
  const [atBottom, setAtBottom] = useState(true);
  // Un solo panel lateral con pestañas; null es el panel contraído.
  const [sideTab, setSideTab] = useState<SideTab | null>(() => {
    const stored = storedSide(sessionId);
    if (stored) return stored === "closed" ? null : stored;
    return props.taskPlan !== undefined && !props.emptyState ? "tasks" : props.toolbar ? "team" : null;
  });
  const storedSideRef = useRef(sideTab);
  useEffect(() => {
    if (storedSideRef.current === sideTab) return;
    storedSideRef.current = sideTab;
    storeSide(sessionId, sideTab);
  }, [sessionId, sideTab]);
  const setTasksOpen = (open: boolean): void => setSideTab(tab => open ? "tasks" : tab === "tasks" ? null : tab);
  const gitToggle = useRef<HTMLButtonElement>(null);
  const [peerHelp, setPeerHelp] = useState(false);
  const peerHelpButton = useRef<HTMLButtonElement>(null);
  const peersToggle = useRef<HTMLButtonElement>(null);
  const memoryToggle = useRef<HTMLButtonElement>(null);
  const labToggle = useRef<HTMLButtonElement>(null);
  const teamToggle = useRef<HTMLButtonElement>(null);
  const usageToggle = useRef<HTMLButtonElement>(null);
  // «Ver uso» desde la paleta o el menú: lo abre el chat a la vista, primero el que tiene el foco.
  const shown = useRef({ visible, focused });
  shown.current = { visible, focused };
  useEffect(() => onUsagePanelRequest(focusedOnly => {
    const { visible: isVisible, focused: isFocused } = shown.current;
    if (!isVisible || focusedOnly && !isFocused) return false;
    setSideTab("usage");
    window.requestAnimationFrame(() => usageToggle.current?.focus({ preventScroll: true }));
    return true;
  }), []);
  // Lo que este chat ya sabe del uso de su cuenta pone al día la pestaña «Uso» de todos.
  const usageProfile = props.profileId ? settings.profiles.find(profile => profile.id === props.profileId) : undefined;
  useEffect(() => {
    if (usageProfile && state.plan) reportLiveUsage(usageProfile, state.plan);
  }, [usageProfile, state.plan]);
  const hadTasks = useRef(false);
  const taskToggle = useRef<HTMLButtonElement>(null);
  const revealingTask = useRef(false);
  const cancelTaskReveal = useRef<(() => void) | null>(null);
  useEffect(() => () => cancelTaskReveal.current?.(), []);
  const [attachments, updateAttachments] = useState<ChatAttachment[]>([]);
  const attachmentsRef = useRef(attachments);
  const setAttachments = (value: ChatAttachment[] | ((previous: ChatAttachment[]) => ChatAttachment[])): void => {
    attachmentsRef.current = typeof value === "function" ? value(attachmentsRef.current) : value;
    updateAttachments(attachmentsRef.current);
  };
  const [docs, updateDocs] = useState<ChatFile[]>([]);
  const docsRef = useRef(docs);
  const setDocs = (value: ChatFile[] | ((previous: ChatFile[]) => ChatFile[])): void => {
    docsRef.current = typeof value === "function" ? value(docsRef.current) : value;
    updateDocs(docsRef.current);
  };
  const preparing = attachments.filter(image => image.preparing).length + docs.filter(file => file.preparing).length;
  const nextSelectionRef = useRef<TextSelection | null>(null);
  const [dragging, setDragging] = useState(false);
  const [branch, setBranch] = useState<string | null>(null);
  const [editing, setEditing] = useState<{ id: string; draft: string; attachments: ChatAttachment[]; docs: ChatFile[] } | null>(null);
  const [submittingEdit, setSubmittingEdit] = useState(false);
  const editSendingRef = useRef(false);
  const [queueSaving, setQueueSaving] = useState(false);
  const queueSavingRef = useRef(false);
  const queueActionRef = useRef({ mounted: true, generation: 0 });
  useEffect(() => {
    queueActionRef.current.mounted = true;
    return () => { queueActionRef.current.mounted = false; queueActionRef.current.generation++; };
  }, []);
  const queueWakeRef = useRef({ armed: false, attempted: "", sending: false });
  const summaryCacheRef = useRef<SummaryCache>(new Map());
  // Sugerencias de `@`, `/` y `$`: posición del cursor, opción resaltada y menú descartado con Esc.
  const [caret, setCaret] = useState(0);
  const [active, setActive] = useState(0);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [dismissedQuestion, setDismissedQuestion] = useState<string | null>(null);
  const [files, setFiles] = useState<string[] | null>(null);
  const filesAtRef = useRef(0);
  const filesRequestRef = useRef(0);
  const skillsAtRef = useRef(0);
  const [skillsLoading, setSkillsLoading] = useState(false);
  const [skillsError, setSkillsError] = useState<string | null>(null);
  /** Abre un menú de la bandeja desde un comando (`/model`, `/effort`, `/permissions`). */
  const [menuSignal, setMenuSignal] = useState({ model: 0, effort: 0, mode: 0 });
  const [windowScopeOpen, setWindowScopeOpen] = useState(false);
  const [windowActivityOpen, setWindowActivityOpen] = useState(false);

  const callbacks = useRef(props);
  callbacks.current = props;
  const titledRef = useRef(conversationId !== null || !!props.handoff);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const threadRef = useRef<HTMLDivElement | null>(null);
  const stickRef = useRef(true);
  // Cómo se está moviendo el hilo (ver chatScroll.ts).
  const towardsRef = useRef(false);
  const seekingRef = useRef(false);
  const scrollPointRef = useRef<ScrollPoint | null>(null);
  const settleTimer = useRef<number | undefined>(undefined);
  const followFrame = useRef(0);
  const composerId = useId();
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const mirrorRef = useRef<HTMLDivElement | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);
  // Los chats restaurados siguen escuchando la cola, el remoto y los demás
  // agentes. Solo la vista y sus observadores esperan a la primera visita.
  const shownItemsRef = useRef<ChatItem[] | null>(null);
  if (visible) shownItemsRef.current = state.items;
  const viewReady = !props.deferView || shownItemsRef.current !== null;
  // Sin preferencia guardada, las tareas se abren solas solo si caben junto al hilo: en un chat
  // de ancho medio o estrecho el panel flotaría sobre las respuestas y taparía parte del texto.
  // No se guarda como decisión del usuario: el mismo chat, abierto luego con más espacio, las abre.
  useLayoutEffect(() => {
    if (!viewReady || sideTab !== "tasks" || storedSide(sessionId)) return;
    if ((rootRef.current?.clientWidth ?? Infinity) > SIDE_DOCK_MIN_WIDTH) return;
    storedSideRef.current = null;
    setSideTab(null);
  }, [viewReady]); // eslint-disable-line react-hooks/exhaustive-deps -- solo al montar la vista
  const composerRef = useRef<HTMLDivElement | null>(null);

  // Una pestaña oculta no repinta su hilo: conserva lo último que se vio y se
  // pone al día al mostrarse. Las que nunca se abrieron no pintan su historial.
  const threadItems = shownItemsRef.current ?? NO_ITEMS;
  // Datos derivados que no son urgentes (tareas, preguntas en texto): se calculan
  // con prioridad baja para que el streaming y la escritura no esperen por ellos.
  // Usan todos los mensajes: las tareas de una pestaña oculta siguen al día.
  const deferredItems = useDeferredValue(state.items);
  // Solo entran con movimiento las filas que acaban de llegar a la vista.
  // Cargar historial, volver a la pestaña o subir a leer no vuelve a animarlas.
  const previousThreadRef = useRef({ items: threadItems, visible });
  const enterFrom = visible && previousThreadRef.current.visible && atBottom
    ? Math.max(previousThreadRef.current.items.length, state.historyCount) : Infinity;
  useLayoutEffect(() => { previousThreadRef.current = { items: threadItems, visible }; });
  // Solo se pintan las filas recientes; `anchorId` fija la primera mientras se lee más arriba.
  // Siguiendo el final, la primera fila tampoco cambia con cada mensaje: se recorta por tramos.
  const [anchorId, setAnchorId] = useState<string | null>(null);
  const firstShownRef = useRef<string | null>(null);
  const recentStart = useMemo(() => threadWindowStart(threadItems, threadItems.length, THREAD_WINDOW, props.itemLabels), [threadItems, props.itemLabels]);
  const indexOf = (id: string | null): number => id === null ? -1 : threadItems.findIndex(item => item.id === id);
  const anchorIndex = indexOf(anchorId), heldIndex = anchorIndex >= 0 ? -1 : indexOf(firstShownRef.current);
  const threadStart = anchorIndex >= 0 ? anchorIndex
    : heldIndex >= 0 && heldIndex <= recentStart && recentStart - heldIndex <= THREAD_STEP.items ? heldIndex : recentStart;
  firstShownRef.current = threadItems[threadStart]?.id ?? null;
  const earlierRef = useRef<{ height: number; top: number } | null>(null);
  const showEarlier = (): void => {
    const element = scrollRef.current;
    if (!element || threadStart === 0 || earlierRef.current) return;
    earlierRef.current = { height: element.scrollHeight, top: element.scrollTop };
    setAnchorId(threadItems[threadWindowStart(threadItems, threadStart, THREAD_STEP, props.itemLabels)].id);
  };
  // Las filas nuevas entran por arriba sin mover lo que se estaba leyendo.
  useLayoutEffect(() => {
    const element = scrollRef.current, before = earlierRef.current;
    earlierRef.current = null;
    if (!element || !before) return;
    const top = before.top + element.scrollHeight - before.height;
    if (Math.abs(element.scrollTop - top) > 1) element.scrollTop = top;
  }, [threadStart]);

  useLayoutEffect(() => {
    const selection = nextSelectionRef.current;
    if (!selection) return;
    nextSelectionRef.current = null;
    inputRef.current?.setSelectionRange(selection.start, selection.end);
    setCaret(selection.start);
  }, [draft, attachments, docs]);

  // Estado hacia la app: actividad, avisos, conversación y título.
  const activity = chatActivity(state);
  const permissions = pendingPermissions(state);
  const previous = useRef({ activity: "idle" as AgentActivity, permissions: 0 });
  useEffect(() => { callbacks.current.onActivity(sessionId, activity); }, [activity, sessionId]);
  useEffect(() => {
    const before = previous.current;
    if (permissions > before.permissions) callbacks.current.onNotice(sessionId, "attention");
    if (before.activity !== "idle" && activity === "idle") syncMemorySoon(cwd);
    if (before.activity !== "idle" && activity === "idle" && state.process !== "exited") {
      const last = state.items[state.items.length - 1];
      if (last?.kind === "notice" && last.tone === "error") callbacks.current.onNotice(sessionId, "error");
      else if (last?.kind === "turn" && last.durationMs >= MIN_WORK_MS) callbacks.current.onNotice(sessionId, "ready");
    }
    previous.current = { activity, permissions };
  }, [activity, permissions, sessionId, state.items, state.process, cwd]);

  // La conversación se guarda en cuanto tiene un mensaje (Codex abre el hilo antes).
  const hasMessages = state.items.some(item => item.kind === "user");
  useEffect(() => {
    if (state.sessionId && hasMessages && state.sessionId !== callbacks.current.conversationId) callbacks.current.onConversation(sessionId, state.sessionId);
  }, [state.sessionId, hasMessages, sessionId]);

  // Desplazamiento: sigue el final mientras la persona no haya subido a leer.
  // Solo al llegar filas nuevas o al mostrarse: el crecimiento del texto en curso
  // lo sigue el ResizeObserver del hilo, sin forzar un layout por fragmento.
  const keepAtEnd = useCallback((): void => {
    const element = scrollRef.current;
    if (element && stickRef.current && !followFrame.current) element.scrollTop = element.scrollHeight;
  }, []);
  useLayoutEffect(() => { if (visible) keepAtEnd(); }, [threadItems.length, threadStart, state.pendingTurns, visible, keepAtEnd]);

  const lessMotion = (): boolean => reducedMotion(settings.motion, window.matchMedia("(prefers-reduced-motion: reduce)").matches);
  const settleScroll = useStableCallback((): void => {
    const element = scrollRef.current;
    if (!element || revealingTask.current) return;
    const now = scrollPoint(element), follow = { stick: stickRef.current, towards: towardsRef.current };
    if (!seekingRef.current && !settlesAtEnd(now, follow)) return;
    seekingRef.current = false;
    stickRef.current = true;
    // Ya en el final y sin nadie desplazándose, se vuelve a pintar solo lo reciente.
    if (endGap(now) <= AT_END) { setAnchorId(null); return; }
    if (followFrame.current) return;
    const reduce = lessMotion();
    const step = (): void => {
      followFrame.current = 0;
      if (!stickRef.current || !element.isConnected) return;
      const point = scrollPoint(element);
      element.scrollTop = reduce ? point.height : approachEnd(point);
      if (!reduce && endGap(point) > AT_END) followFrame.current = requestAnimationFrame(step);
    };
    step();
  });
  const onScroll = (): void => {
    const element = scrollRef.current;
    if (!element) return;
    const before = scrollPointRef.current, now = scrollPointRef.current = scrollPoint(element);
    if (revealingTask.current) return;
    const follow: ScrollFollow = scrollFollow(before, now, { stick: stickRef.current, towards: towardsRef.current });
    stickRef.current = follow.stick;
    towardsRef.current = follow.towards;
    if (follow.stick || !follow.towards) seekingRef.current = false;
    const near = endGap(now) < NEAR_END;
    setAtBottom(near);
    // Mientras se lee o se baja, las filas pintadas no cambian: quitarlas a mitad del
    // gesto movía el hilo. Se recortan al detenerse en el final (settleScroll).
    if (!follow.stick && anchorId === null && threadItems[threadStart]) setAnchorId(threadItems[threadStart].id);
    if (!near && element.scrollTop < 400 && threadStart > 0) showEarlier();
    window.clearTimeout(settleTimer.current);
    settleTimer.current = window.setTimeout(settleScroll, SETTLE_MS);
  };
  useEffect(() => () => {
    window.clearTimeout(settleTimer.current);
    if (followFrame.current) cancelAnimationFrame(followFrame.current);
  }, []);
  const scrollToBottom = (): void => {
    // El final se sujeta al llegar: hacerlo al arrancar cortaría el movimiento con el
    // siguiente texto del agente. Si el hilo crece por el camino, settleScroll lo completa.
    seekingRef.current = true;
    towardsRef.current = true;
    scrollRef.current?.scrollTo({ top: scrollRef.current.scrollHeight, behavior: lessMotion() ? "instant" : "smooth" });
  };

  // Foco en la caja de texto al activar la sesión.
  useEffect(() => {
    if (visible && focused && !document.querySelector(".dialog-card, [role='dialog']")) {
      inputRef.current?.focus({ preventScroll: true });
    }
  }, [visible, focused]);

  // El texto en curso se pinta a ritmo propio (ver AssistantText): el hilo sigue el final al crecer.
  useLayoutEffect(() => {
    const thread = threadRef.current, scroller = scrollRef.current;
    if (!thread || !scroller) return;
    const observer = new ResizeObserver(() => {
      keepAtEnd();
      // Leyendo cerca del final no hay desplazamiento que avise de que el hilo creció: aquí sale la flecha.
      if (!stickRef.current) setAtBottom(endGap(scrollPoint(scroller)) < NEAR_END);
    });
    observer.observe(thread);
    observer.observe(scroller);
    return () => observer.disconnect();
  }, [viewReady, keepAtEnd]);

  // El alto reservado también limita el panel de uso en ventanas estrechas.
  // Se escribe en la propia entrega del ResizeObserver, antes de pintar: un fotograma
  // después, la caja ya había tapado el hilo y cada línea nueva daba un tirón.
  useLayoutEffect(() => {
    const composer = composerRef.current, root = rootRef.current;
    if (!composer || !root) return;
    const measure = (): void => {
      root.style.setProperty("--composer-space", `${composer.offsetHeight}px`);
      keepAtEnd();
    };
    const observer = new ResizeObserver(measure);
    measure();
    observer.observe(composer);
    return () => observer.disconnect();
  }, [viewReady, keepAtEnd]);

  // Deja un píxel para el redondeo de fuentes y del escalado de Windows.
  const resizeInput = useStableCallback((): void => {
    const input = inputRef.current;
    if (!input || !input.clientWidth) return;
    input.style.overflowY = "hidden";
    input.style.height = "auto";
    const naturalHeight = Math.ceil(input.scrollHeight) + 1;
    const maxHeight = Math.max(38, Math.min(160, Math.floor((rootRef.current?.clientHeight || window.innerHeight) * 0.22)));
    input.style.height = `${Math.min(naturalHeight, maxHeight)}px`;
    input.style.overflowY = naturalHeight > maxHeight ? "auto" : "hidden";
    // El texto visible (con las citas resaltadas) va detrás y debe partir las líneas igual.
    const mirror = mirrorRef.current;
    if (mirror) { mirror.style.overflowY = input.style.overflowY; mirror.scrollTop = input.scrollTop; }
  });
  useLayoutEffect(() => { if (visible) resizeInput(); }, [draft, visible, settings.fontSize, resizeInput]);
  // Las pestañas se montan ocultas; se mide al mostrarlas, al cambiar el ancho
  // del panel y cuando terminan de cargar las fuentes.
  useLayoutEffect(() => {
    const input = inputRef.current;
    if (!input || !visible) return;
    let disposed = false;
    let frame = 0;
    let observedWidth = input.clientWidth;
    let observedHeight = rootRef.current?.clientHeight;
    const resize = (): void => { if (!disposed) resizeInput(); };
    // El alto lo ajusta resizeInput; observarlo otra vez crea un ciclo al estrechar el panel.
    const observer = new ResizeObserver(() => {
      const width = input.clientWidth;
      const height = rootRef.current?.clientHeight;
      if (width === observedWidth && height === observedHeight) return;
      observedWidth = width;
      observedHeight = height;
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(resize);
    });
    observer.observe(input);
    if (rootRef.current) observer.observe(rootRef.current);
    window.addEventListener("resize", resize);
    void document.fonts.ready.then(resize);
    return () => { disposed = true; cancelAnimationFrame(frame); observer.disconnect(); window.removeEventListener("resize", resize); };
  }, [visible, resizeInput]);

  const running = state.pendingTurns > 0;
  const gitChanges = useChatGitChanges(cwd, state, !props.historyReadOnly && !props.planningOnly);
  const indexedId = state.sessionId ?? conversationId;
  const indexedProfile = props.profileId;
  const indexedProject = props.projectId;
  const indexedTitle = props.sessionTitle;
  useEffect(() => {
    if (running || !indexedId || !indexedProfile || !indexedProject || !deferredItems.length) return;
    const timer = window.setTimeout(() => {
      void indexChat({ projectId: indexedProject, projectName, profileId: indexedProfile,
        conversationId: indexedId, sessionId, cwd, title: indexedTitle || "Conversación" }, deferredItems)
        .catch(error => console.warn("Índice de conversaciones", error));
    }, 450);
    return () => window.clearTimeout(timer);
  }, [running, indexedId, indexedProfile, indexedProject, indexedTitle, projectName, sessionId, cwd, deferredItems]);
  const workflowLocked = !!props.inputLocked || props.workflow?.role === "planner" && props.workflow.status === "transferring";
  const hasDirectQueue = !!session.queue.snapshot.outbox?.length;
  const hasQueued = session.queue.snapshot.messages.length > 0 || !!session.queue.snapshot.receipt || hasDirectQueue;
  const interrupts = provider === "trex" || provider === "antigravity";
  // Teams and rooms own their routing. Never bypass their coordinator.
  const automatic = settings.autoDeliverMessages && !props.onQueuedSend && !props.controlSources
    && !!(session.steer || session.notifyInbox);
  const delivery = useTurnDelivery(session, automatic, queueSaving || workflowLocked || submittingEdit || !!props.handoff?.pending, queueActionRef);
  const queueOnly = interrupts && !automatic;
  const sendDuringWork = queueOnly ? "queue" : delivery.mode;
  const setSendDuringWork = delivery.choose;
  const wakeQueue = useStableCallback((): void => {
    if (queueWakeRef.current.sending || queueSavingRef.current || hasDirectQueue || running || handoffPending || workflowLocked || !session.queue.ready) return;
    queueWakeRef.current.sending = true;
    void Promise.resolve(session.send(INBOX_WAKE, [], [], "Leer los mensajes en cola")).finally(() => { queueWakeRef.current.sending = false; });
  });
  // One follow-up per batch after a successful turn. A stop, failure or restored
  // tab leaves its messages pending until the user explicitly continues. The
  // provider delivers the batch itself as that turn (no wake prompt + tool call).
  // A stale unacknowledged receipt is part of the key: once its replay is
  // confirmed, messages that arrived behind it still get their own follow-up.
  useEffect(() => {
    const unread = session.queue.snapshot.messages.map(message => message.id).join(",");
    const pending = unread && `${session.queue.snapshot.receipt?.id ?? ""}|${unread}`;
    const wake = queueWakeRef.current;
    if (running && pending) wake.armed = true;
    if (running || queueSaving || hasDirectQueue || !wake.armed || !pending || wake.attempted === pending || state.process !== "ready") return;
    wake.armed = false;
    // A late steering acknowledgement can append its user bubble after the
    // terminal. Never treat a stop or error as a successful auto-continuation.
    const last = state.items[state.items.length - 1];
    if (state.lastCompletion && state.lastCompletion.status !== "completed") return;
    if (last?.kind !== "turn" && !(last?.kind === "user" && last.fromQueue && state.lastCompletion?.status === "completed")) return;
    wake.attempted = pending;
    wakeQueue();
  }, [running, queueSaving, hasDirectQueue, session.queue.snapshot.messages, session.queue.snapshot.receipt, state.items, state.lastCompletion, state.process, wakeQueue]);
  const consumeHandoff = useStableCallback((id: string) => callbacks.current.onHandoffConsumed?.(sessionId, id));
  const handoffDelivery = useHandoffDelivery({ reference: props.handoff, session, visible, conversationId,
    requireReview: props.handoffRestored, loadWhenConsumed: props.workflow?.role === "planner",
    autoSend: !props.workflow || props.workflow.status === "planning" || props.workflow.status === "executing", onConsumed: consumeHandoff });
  const handoffPending = !!props.handoff?.pending;
  // Mensajes de otras sesiones: si este chat está libre, trex lo despierta para que los lea y
  // conteste (la tarjeta del hilo muestra los avisos, no un mensaje tuyo). Tras WAKE_LIMIT turnos
  // automáticos seguidos en el proyecto la charla se pausa hasta que la persona intervenga; si
  // detuviste el chat o falló, el mensaje espera a tu próximo envío.
  const coordination = props.coordination;
  const peerWake = useRef({ sending: false, attempted: "" });
  /** Un encargo de otro proyecto se está enviando a este chat (`useIncomingChanges`, más abajo): los demás turnos automáticos esperan. */
  const changeSending = useRef<() => boolean>(() => false);
  /** Mensajes de agentes de otros proyectos que trex está entregando ahora (más abajo). */
  const messageWake = useRef({ sending: false, attempted: "", announced: "" });
  const peerNotes = coordination ? notesFor(coordination.board, coordination.session) : [];
  const peerKey = peerNotes.some(note => note.kind === "message") ? peerNotes.map(note => note.id).join(",") : "";
  const stopped = !!state.lastCompletion && state.lastCompletion.status !== "completed";
  useEffect(() => {
    const wake = peerWake.current;
    if (!coordination || !peerKey || wake.sending || wake.attempted === peerKey || changeSending.current() || messageWake.current.sending) return;
    if (running || state.process !== "ready" || props.workflow || workflowLocked || handoffPending || queueSaving || hasQueued
      || submittingEdit || !session.queue.ready) return;
    const notes = notesFor(coordination.board, coordination.session);
    const messages = notes.filter(note => note.kind === "message");
    if (stopped || !coordinationHub.spendWake(coordination.project)) {
      const why = stopped ? "Lo leerá con tu próximo mensaje."
        : `Los agentes se han escrito ${WAKE_LIMIT} veces seguidas: la conversación está en pausa. Escribe aquí para que lo lea o pulsa «Dejar que sigan» en Sesiones.`;
      for (const note of messages) coordination.announce(note, `${note.text}\n${why}`);
      return;
    }
    wake.sending = true;
    wake.attempted = peerKey;
    void Promise.resolve(session.send(withNotes(notes, PEER_WAKE), [], [], notesBlock(notes)))
      .then(accepted => { if (accepted !== false) coordination.delivered(notes.map(note => note.id)); })
      .catch(() => undefined)
      .finally(() => { wake.sending = false; });
  }, [coordination, peerKey, stopped, running, state.process, props.workflow, workflowLocked, handoffPending, queueSaving, hasQueued, submittingEdit, session]);
  // Respuestas de otros proyectos a preguntas de este chat (`trex_ask_project`): si está libre, trex
  // se las pasa en un turno propio (el hilo pinta la respuesta, no un mensaje tuyo). Cuentan como
  // turnos automáticos del proyecto: con la charla entre agentes en pausa, o si detuviste el chat,
  // esperan a que intervengas.
  const sessionRequests = useSessionRequests(coordination?.session ?? null);
  const projectOrphans = useProjectOrphans(coordination ? cwd : null);
  const answers = sessionRequests.filter(requestDeliverable);
  const answerKey = answers.map(request => request.id).join(",");
  const answerWake = useRef({ sending: false, attempted: "", announced: "" });
  // Este chat puede recibir respuestas: mientras está montado, las suyas no se quedan sin dueño.
  const requestSession = coordination?.session ?? null;
  useLayoutEffect(() => {
    if (!requestSession) return;
    for (let i = state.items.length - 1; i >= 0; i--) {
      const item = state.items[i];
      if (item.kind !== "user") continue;
      if (peerTurnNotes(item.text) || answerTurn(item.text) || changeTurn(item.text) || messageTurn(item.text)) automaticChatTurns.add(requestSession);
      else automaticChatTurns.delete(requestSession);
      break;
    }
    return () => { automaticChatTurns.delete(requestSession); };
  }, [requestSession, state.items]);
  useEffect(() => requestSession ? requestChats.register(requestSession) : undefined, [requestSession]);
  // Una pestaña restaurada que no se ha mostrado no tiene proceso: la respuesta la arranca.
  const { onWake } = props;
  useEffect(() => { if (answerKey && !visible && state.process === "starting") onWake?.(); }, [answerKey, visible, state.process, onWake]);
  useEffect(() => {
    const wake = answerWake.current;
    if (!coordination || !answerKey || wake.sending || wake.attempted === answerKey || peerWake.current.sending || changeSending.current()
      || messageWake.current.sending) return;
    if (running || state.process !== "ready" || props.workflow || workflowLocked || handoffPending || queueSaving || hasQueued
      || submittingEdit || !session.queue.ready) return;
    if (stopped || !coordinationHub.spendWake(coordination.project)) {
      if (wake.announced !== answerKey) {
        wake.announced = answerKey;
        const from = [...new Set(answers.map(request => `«${request.toName}»`))].join(", ");
        session.notice("info", stopped ? `Llegó la respuesta de ${from}. Trex se la pasará al agente cuando termine tu próximo mensaje.`
          : `Llegó la respuesta de ${from}, pero los agentes están en pausa tras ${WAKE_LIMIT} turnos automáticos seguidos. Escribe aquí o pulsa «Dejar que sigan» en Sesiones.`);
        // Espera a que intervengas: que no se quede ahí sin que lo sepas.
        props.onNotice(sessionId, "answer");
      }
      return;
    }
    wake.sending = true;
    wake.attempted = answerKey;
    void (async () => {
      // El diario manda: si el agente ya las leyó con trex_project_requests, no se le dan otra vez.
      const fresh = await projectRequestsSnapshot().catch(() => null);
      const pending = fresh ? answers.filter(request => fresh.some(entry => entry.id === request.id && requestDeliverable(entry))) : answers;
      if (!pending.length) return;
      const { text, display } = answersMessage(pending);
      const accepted = await Promise.resolve(session.send(text, [], [], display)).catch(() => false);
      // Sin entregar, se vuelve a intentar cuando el chat cambie de estado.
      if (accepted === false) { wake.attempted = ""; return; }
      await persist(() => projectRequestsDelivered(pending.map(request => request.id)));
    })().catch(() => undefined).finally(() => { wake.sending = false; });
    // `answers` cambia con `answerKey`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [coordination, answerKey, stopped, running, state.process, props.workflow, workflowLocked, handoffPending, queueSaving, hasQueued, submittingEdit, session]);
  // Respuestas de este proyecto cuyo chat se cerró: este chat las puede recoger como suyas.
  const adoptAnswer = useCallback((request: ProjectRequest) => requestSession
    ? projectRequestReassign(request.id, requestSession, cwd) : Promise.reject(new Error("este chat aún no ha arrancado")), [requestSession, cwd]);
  const dismissAnswer = useCallback((request: ProjectRequest) => projectRequestsDelivered([request.id]), []);
  // Encargos de otros proyectos para este chat, ya aprobados: llegan como un turno a la vista cuando
  // queda libre (no cuentan como charla entre agentes: los aprobó la persona).
  const incoming = useIncomingChanges(session, requestSession, {
    free: !running && !props.workflow && !workflowLocked && !handoffPending && !queueSaving && !hasQueued && !submittingEdit,
    busy: () => peerWake.current.sending || answerWake.current.sending || messageWake.current.sending, visible, onWake });
  changeSending.current = incoming.sending;
  // Mensajes de agentes de otros proyectos (`trex_message_project`): si el chat está libre, trex se los
  // pasa en un turno propio y el hilo los pinta como «Mensaje de …». Cuentan como turnos automáticos del
  // proyecto, igual que las respuestas: con la charla en pausa o el chat detenido, esperan a que intervengas.
  const incomingMessages = useIncomingMessages(requestSession);
  const messageKey = incomingMessages.map(request => request.id).join(",");
  useEffect(() => { if (messageKey && !visible && state.process === "starting") onWake?.(); }, [messageKey, visible, state.process, onWake]);
  useEffect(() => {
    const wake = messageWake.current;
    if (!coordination || !requestSession || !messageKey || wake.sending || wake.attempted === messageKey || peerWake.current.sending
      || answerWake.current.sending || changeSending.current()) return;
    if (running || state.process !== "ready" || props.workflow || workflowLocked || handoffPending || queueSaving || hasQueued
      || submittingEdit || !session.queue.ready) return;
    if (stopped || !coordinationHub.spendWake(coordination.project)) {
      if (wake.announced !== messageKey) {
        wake.announced = messageKey;
        const from = [...new Set(incomingMessages.map(request => `«${request.fromName}»`))].join(", ");
        session.notice("info", stopped ? `Llegó un mensaje de ${from}. Trex se lo pasará al agente cuando termine tu próximo mensaje.`
          : `Llegó un mensaje de ${from}, pero los agentes están en pausa tras ${WAKE_LIMIT} turnos automáticos seguidos. Escribe aquí o pulsa «Dejar que sigan» en Sesiones.`);
        props.onNotice(sessionId, "answer");
      }
      return;
    }
    wake.sending = true;
    wake.attempted = messageKey;
    const messages = incomingMessages;
    void (async () => {
      const { text, display } = messagesTurn(messages);
      const accepted = await Promise.resolve(session.send(text, [], [], display)).catch(() => false);
      if (accepted === false) { wake.attempted = ""; return; }
      for (const message of messages) await persist(() => projectRequestSent(message.id, requestSession));
    })().catch(() => undefined).finally(() => { wake.sending = false; });
    // `incomingMessages` cambia con `messageKey`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [coordination, requestSession, messageKey, stopped, running, state.process, props.workflow, workflowLocked, handoffPending, queueSaving, hasQueued, submittingEdit, session]);
  const workflowSource = useMemo(() => ({ sessionId, provider, profileId: props.profileId ?? null,
    profileName: props.profileName ?? agent.product, title: props.sessionTitle ?? "Planificación",
    projectId: props.projectId ?? "", projectName, cwd }), [sessionId, provider, props.profileId, props.profileName, props.sessionTitle, props.projectId, projectName, cwd, agent.product]);
  const workflowControl = useAgentWorkflow({ workflow: props.workflow, session, source: workflowSource, original: handoffDelivery.prepared,
    handoffPending, busy: queueSaving || hasQueued || !session.queue.ready || handoffDelivery.loading || handoffDelivery.sending || submittingEdit,
    onPlan: props.onWorkflowPlan, onStatus: props.onWorkflowStatus });
  const canHandoff = state.items.some(item => item.kind === "user" || item.kind === "text");
  const handoffDisabled = workflowLocked || running || submittingEdit || queueSaving || hasQueued || !session.queue.ready || !canHandoff || handoffDelivery.sending;
  const handoffHint = running ? "Disponible al terminar la respuesta. También puedes detenerla con Esc."
    : submittingEdit ? "Espera a que termine de enviarse la edición."
    : queueSaving ? "Espera a que se guarde el mensaje en cola."
    : !session.queue.ready ? "Cargando los mensajes pendientes de esta conversación."
    : hasQueued ? "Lee o cancela los mensajes en cola antes de cambiar de asistente."
    : !canHandoff ? "Envía un mensaje para poder continuar este trabajo con otro asistente."
    : handoffDelivery.sending ? "Espera a que termine de entregarse el contexto."
    : "Continúa este trabajo con otro perfil y conserva el contexto.";
  const requestHandoff = (): void => {
    if (running || submittingEdit || queueSavingRef.current || hasQueued || !session.queue.ready || !canHandoff || !props.projectId) return;
    callbacks.current.onHandoffRequest?.(createHandoffContext(state, {
      sessionId, provider, profileId: props.profileId ?? null, profileName: props.profileName || agent.product,
      title: props.sessionTitle || projectName, projectId: props.projectId, projectName, cwd,
    }));
  };
  const planHere = (): void => {
    if (handoffDisabled || !props.projectId) return;
    props.onPlanHere?.(createHandoffContext(state, { sessionId, provider, profileId: props.profileId ?? null,
      profileName: props.profileName || agent.product, title: props.sessionTitle || projectName,
      projectId: props.projectId, projectName, cwd }), state.items.map(item => item.id));
  };
  const summaries = useMemo(() => completedWork(threadItems, cwd, state.historyCount, summaryCacheRef.current), [threadItems, cwd, state.historyCount]);
  const responseOrigins = useMemo(() => {
    const origins = new Map<string, Extract<ChatItem, { kind: "user" }>>();
    let user: Extract<ChatItem, { kind: "user" }> | null = null;
    for (const item of threadItems) {
      if (item.kind === "user") user = item;
      else if (item.kind === "text" && user) origins.set(item.id, user);
    }
    return origins;
  }, [threadItems]);
  const cancelEdit = (): void => {
    if (!editing || editSendingRef.current) return;
    cancelDictation();
    setDraft(editing.draft);
    setAttachments(editing.attachments);
    setDocs(editing.docs);
    setEditing(null);
    backToInput();
  };
  const beginEdit = useStableCallback((id: string): void => {
    if (handoffPending || running || hasQueued || !session.queue.ready || editSendingRef.current || preparing) return;
    const item = state.items.find(item => item.kind === "user" && item.id === id);
    if (item?.kind !== "user") return;
    try {
      const images = messageAttachments(item);
      const message = splitAttachedFiles(item.text);
      cancelDictation();
      setEditing(previous => ({ id, draft: previous?.draft ?? draft, attachments: previous?.attachments ?? attachments,
        docs: previous?.docs ?? docsRef.current }));
      setDraft(message.text);
      setAttachments(images);
      setDocs(message.files.map((path, index) => ({ id: `${id}-file-${index}`, name: pathName(path), path, size: -1 })));
      setDismissed(null);
      requestAnimationFrame(() => {
        inputRef.current?.focus({ preventScroll: true });
        inputRef.current?.setSelectionRange(message.text.length, message.text.length);
      });
    } catch (error) { callbacks.current.onMessage(formatError(error)); }
  });
  const stopResponse = useStableCallback((): void => {
    queueActionRef.current.generation++;
    workflowControl.stop();
  });
  const queueAction = async (work: () => Promise<unknown>): Promise<void> => {
    if (queueSavingRef.current || !session.queue.ready || workflowLocked || handoffPending || submittingEdit) throw new Error("Espera a que termine la operación pendiente de la conversación.");
    queueSavingRef.current = true; setQueueSaving(true);
    try { await work(); }
    finally {
      queueSavingRef.current = false;
      if (queueActionRef.current.mounted) {
        setQueueSaving(false);
        void session.queue.reload().catch(() => undefined);
      }
    }
  };
  const sendQueuedNow = (message: QueuedMessage): Promise<void> => queueAction(async () => {
    if (session.queue.snapshot.outbox?.length) throw new Error("Revisa el envío directo pendiente antes de enviar otro mensaje de la cola.");
    const reason = callbacks.current.queuedSendReason?.(message);
    if (reason) throw new Error(reason);
    const generation = ++queueActionRef.current.generation;
    queueWakeRef.current.armed = false;
    await dispatchQueuedMessage(session.queue.client, message, value => {
      if (callbacks.current.onQueuedSend) return callbacks.current.onQueuedSend(value);
      return session.sendNow
        ? session.sendNow(value.text, value.images, value.previews, undefined,
          session.provider === "trex" ? workflowControl.supersedeActiveTurn : undefined)
        : session.send(value.text, value.images, value.previews);
    },
    () => queueActionRef.current.mounted && queueActionRef.current.generation === generation);
  });
  const resendMessage = useStableCallback((id: string): void => {
    if (handoffPending || running || hasQueued || !session.queue.ready || editSendingRef.current || preparing) return;
    const item = state.items.find(item => item.kind === "user" && item.id === id);
    if (item?.kind !== "user") return;
    try {
      const images = messageAttachments(item);
      if (editing) cancelEdit();
      stickRef.current = true;
      session.send(item.text, images, images.map(image => image.preview));
      backToInput();
    } catch (error) { callbacks.current.onMessage(formatError(error)); }
  });
  const regenerateMessage = useStableCallback((id: string): void => {
    if (handoffPending || running || hasQueued || !session.queue.ready || editSendingRef.current || preparing) return;
    const item = state.items.find(item => item.kind === "user" && item.id === id);
    if (item?.kind !== "user") return;
    editSendingRef.current = true;
    setSubmittingEdit(true);
    try {
      const images = messageAttachments(item);
      stickRef.current = true;
      void session.edit(id, item.text, images, images.map(image => image.preview))
        .catch(error => callbacks.current.onMessage(formatError(error)))
        .finally(() => { editSendingRef.current = false; setSubmittingEdit(false); });
    } catch (error) {
      editSendingRef.current = false;
      setSubmittingEdit(false);
      callbacks.current.onMessage(formatError(error));
    }
  });

  // Rama de git: al mostrar la sesión y al terminar cada respuesta (el asistente puede cambiarla).
  useEffect(() => {
    let cancelled = false;
    let request = 0;
    const refresh = (): void => {
      // General no es un repositorio: ni se consulta.
      if (!visible || running || general) return;
      const next = ++request;
      void gitBranch(cwd).then(name => { if (!cancelled && next === request) setBranch(name); }).catch(() => undefined);
    };
    const changed = (event: Event): void => {
      if ((event as CustomEvent<{ cwd: string }>).detail?.cwd !== cwd) return;
      setFiles(null);
      filesAtRef.current = 0;
      filesRequestRef.current++;
      refresh();
    };
    refresh();
    window.addEventListener("focus", refresh);
    window.addEventListener(GIT_BRANCH_CHANGED, changed);
    return () => { cancelled = true; window.removeEventListener("focus", refresh); window.removeEventListener(GIT_BRANCH_CHANGED, changed); };
  }, [cwd, visible, running]);

  // Si aún no se ha pintado la selección de una inserción anterior, se sigue desde ella.
  const insertionPoint = () => ({ text: draftRef.current,
    start: nextSelectionRef.current?.start ?? inputRef.current?.selectionStart ?? draftRef.current.length,
    end: nextSelectionRef.current?.end ?? inputRef.current?.selectionEnd ?? draftRef.current.length });
  const composingVoice = useRef(false);
  const pendingVoice = useRef<VoiceDictated[]>([]);
  const applyDictation = useStableCallback((event: VoiceDictated) => {
    if (event.kind === "ended") { setLiveDraft(null); return; }
    if (event.kind === "started") return;
    const point = insertionPoint();
    const next = applyLiveDraft(point.text, liveDraftRef.current, point, event);
    setLiveDraft(next.live);
    if (next.text !== point.text) {
      nextSelectionRef.current = next.selection;
      setDraft(next.text, true);
    }
  });
  const dictation = useDictation(sessionId, event => {
    if (!composingVoice.current) { applyDictation(event); return; }
    const pending = pendingVoice.current;
    const last = pending[pending.length - 1];
    if (last?.kind === "partial" && (event.kind === "partial" || event.kind === "final") && last.segment === event.segment) {
      pending[pending.length - 1] = event;
    } else pending.push(event);
  });
  const cancelDictation = (): void => {
    dictation.cancel();
    pendingVoice.current = [];
    nextSelectionRef.current = null;
    setLiveDraft(null);
  };
  const toggleDictation = (): void => {
    if (!dictation.active && !dictation.starting) {
      setLiveDraft(startLiveDraft(insertionPoint()));
      inputRef.current?.focus({ preventScroll: true });
    }
    dictation.toggle();
  };
  const removeImage = (id: string): void => {
    const current = attachmentsRef.current;
    const index = current.findIndex(image => image.id === id);
    if (index < 0) return;
    const next = removeImageReference(draftRef.current, insertionPoint(), index, current.length);
    nextSelectionRef.current = next.selection;
    setDraft(next.text);
    setAttachments(current.filter(image => image.id !== id));
  };

  /** Reserva las citas antes de comprimir: los pegados rápidos conservan su lugar y su orden. */
  const addImages = async (sources: (Blob | { mediaType: string; data: string; name: string })[], point = insertionPoint()): Promise<void> => {
    if (editSendingRef.current || !sources.length) return;
    const current = attachmentsRef.current;
    const room = MAX_IMAGES - current.length;
    if (room <= 0) {
      callbacks.current.onMessage(`Puedes adjuntar hasta ${MAX_IMAGES} imágenes por mensaje.`);
      return;
    }
    const accepted = sources.slice(0, room);
    const placeholders = accepted.map(source => ({ id: crypto.randomUUID(), preparing: true, data: "", mediaType: "", preview: "",
      name: source instanceof Blob ? source instanceof File && source.name || "Imagen pegada" : source.name }));
    const selection = moveSelection(point.text, draftRef.current, point);
    const next = insertImageReferences(draftRef.current, selection, current.length, placeholders.length);
    nextSelectionRef.current = next.selection;
    setDraft(next.text);
    setAttachments([...current, ...placeholders]);
    inputRef.current?.focus({ preventScroll: true });
    for (const [index, source] of accepted.entries()) {
      const id = placeholders[index].id;
      if (!attachmentsRef.current.some(image => image.id === id)) continue;
      try {
        const image = await prepareImage(source);
        setAttachments(previous => previous.map(item => item.id === id ? { ...image, id } : item));
      } catch (error) {
        if (attachmentsRef.current.some(image => image.id === id)) {
          removeImage(id);
          callbacks.current.onMessage(formatError(error));
        }
      }
    }
  };

  const removeDoc = (id: string): void => {
    const current = docsRef.current;
    const index = current.findIndex(file => file.id === id);
    if (index < 0) return;
    const next = removeImageReference(draftRef.current, insertionPoint(), index, current.length, "Archivo");
    nextSelectionRef.current = next.selection;
    setDraft(next.text);
    setDocs(current.filter(file => file.id !== id));
  };

  /** Archivos de cualquier tipo: rutas elegidas en el diálogo o archivos sin ruta (arrastrados o pegados). */
  const addDocs = async (sources: (File | string)[], point = insertionPoint()): Promise<void> => {
    if (editSendingRef.current || !sources.length) return;
    const current = docsRef.current;
    const fresh = sources.filter(source => typeof source !== "string" || !current.some(file => file.path === source));
    const room = MAX_FILES - current.length;
    if (fresh.length > room) callbacks.current.onMessage(`Puedes adjuntar hasta ${MAX_FILES} archivos por mensaje.`);
    const accepted = fresh.slice(0, Math.max(0, room));
    if (!accepted.length) return;
    const placeholders: ChatFile[] = accepted.map(source => typeof source === "string"
      ? { id: crypto.randomUUID(), name: pathName(source), path: source, size: -1 }
      : { id: crypto.randomUUID(), name: source.name || "archivo", path: "", size: source.size, preparing: true });
    const selection = moveSelection(point.text, draftRef.current, point);
    const next = insertImageReferences(draftRef.current, selection, current.length, placeholders.length, "Archivo");
    nextSelectionRef.current = next.selection;
    setDraft(next.text);
    setDocs([...current, ...placeholders]);
    inputRef.current?.focus({ preventScroll: true });
    await Promise.all(accepted.map(async (source, index) => {
      const id = placeholders[index].id;
      try {
        if (typeof source === "string") {
          const info = await fileInfo(source);
          if (!info?.exists || info.isDir) throw new Error(`«${pathName(source)}» no es un archivo que se pueda adjuntar.`);
          setDocs(previous => previous.map(file => file.id === id ? { ...file, size: info.size } : file));
        } else {
          const path = await saveAttachment(source);
          setDocs(previous => previous.map(file => file.id === id ? { ...file, path, preparing: false } : file));
        }
      } catch (error) {
        if (docsRef.current.some(file => file.id === id)) {
          removeDoc(id);
          callbacks.current.onMessage(formatError(error));
        }
      }
    }));
  };

  /** Lo que llega arrastrado o pegado: las imágenes se ven en el chat; el resto va como archivo. */
  const addDropped = (files: File[]): void => {
    const images = files.filter(file => SENDABLE_IMAGES.includes(file.type));
    const others = files.filter(file => !images.includes(file));
    if (images.length) void addImages(images);
    if (others.length) void addDocs(others);
  };

  const pasteFromClipboard = async (): Promise<void> => {
    const point = insertionPoint();
    const image = await readClipboardImage().catch(() => null);
    if (image) return addImages([image], point);
    const content = await readClipboard().catch(() => null);
    const input = inputRef.current;
    if (content?.kind !== "text" || !content.text || !input) return;
    const { selectionStart, selectionEnd } = input;
    setDraft(value => value.slice(0, selectionStart) + content.text + value.slice(selectionEnd));
    requestAnimationFrame(() => input.setSelectionRange(selectionStart + content.text.length, selectionStart + content.text.length));
  };

  const attachFiles = async (): Promise<void> => {
    const point = insertionPoint();
    const selected = await open({ multiple: true, title: "Adjuntar imágenes o archivos" }).catch(() => null);
    const paths = Array.isArray(selected) ? selected : selected ? [selected] : [];
    const images = [], others: string[] = [];
    for (const path of paths) {
      // Una imagen que no se puede mostrar (muy grande o dañada) se adjunta como archivo.
      if (isImagePath(path)) {
        try { images.push(await readImageFile(path)); continue; } catch { /* va como archivo */ }
      }
      others.push(path);
    }
    if (images.length) void addImages(images, point);
    if (others.length) await addDocs(others, images.length ? insertionPoint() : point);
  };

  const mode = state.permissionMode === "manual" ? "default" : state.permissionMode ?? agent.defaultMode;
  const studio = useImages({ session: sessionId, settings, provider, cwd, mode,
    nativeHome: props.env?.CODEX_HOME, blocked: !!(props.planningOnly || props.peerReply || props.inputLocked), server: session.onServer });
  // El navegador de la persona sigue al modo del chat: al entrar o salir de planificar, sus herramientas
  // pasan de mirar a manejar sin reiniciar el agente (si la función está apagada, no hace nada).
  useEffect(() => { syncChromeMode(sessionId, mode, !!props.planningOnly); }, [sessionId, mode, props.planningOnly]);
  // El modo elegido se guarda con la pestaña: sigue igual al volver a abrir la app.
  useEffect(() => {
    if (state.modeChoice) callbacks.current.onMode(sessionId, provider, state.modeChoice);
  }, [state.modeChoice, sessionId, provider]);
  useEffect(() => {
    callbacks.current.onModel?.(sessionId, state.modelChoice);
  }, [state.modelChoice, sessionId]);
  useEffect(() => {
    callbacks.current.onEffort?.(sessionId, state.effortChoice);
  }, [state.effortChoice, sessionId]);
  /** Modo de trabajo al que se vuelve al poner en marcha un plan. */
  const workModeRef = useRef(mode === "plan" ? agent.defaultMode : mode);
  useEffect(() => { if (mode !== "plan") workModeRef.current = mode; }, [mode]);
  const nativeModes = session.modes ?? agent.modes;
  // Rendimiento: mientras llega texto, el panel se repinta con cada tanda (~20 veces por segundo).
  // Los menús y paneles del compositor están memorizados; aquí se les da datos y funciones con
  // identidad estable para que solo se repinten cuando cambia lo que muestran.
  const modeOptions = useMemo(() => {
    const availableModes = props.planningOnly ? nativeModes.filter(option => option.value === "plan") : nativeModes;
    return availableModes.some(option => option.value === mode) ? availableModes
      : [...availableModes, { value: mode, label: agent.otherModes[mode] ?? mode, icon: <ShieldIcon size={13} /> }];
  }, [nativeModes, props.planningOnly, mode, agent.otherModes]);
  const efforts = useMemo(() => supportedEfforts(state.models, state.model, state.modelChoice), [state.models, state.model, state.modelChoice]);
  const filesContext = useMemo(() => ({ cwd, streaming: false }), [cwd]);
  const viewer = useImageViewer();
  const speed = useMemo(() => fastSpeed(state.models, state.model, state.modelChoice), [state.models, state.model, state.modelChoice]);
  const usage = useMemo(() => shownUsage(state), [state.usage, state.models, state.model, state.modelChoice]); // eslint-disable-line react-hooks/exhaustive-deps -- shownUsage solo lee esos campos
  const relayMessage = useCallback((message: string) => callbacks.current.onMessage(message), []);
  const focusComposer = useCallback(() => inputRef.current?.focus({ preventScroll: true }), []);
  const terminalOwners = useMemo(() => props.terminalOwners ?? (session.terminals ? [{ id: sessionId, label: props.profileName ?? agent.name, provider, session: session.terminals }] : []),
    [props.terminalOwners, session.terminals, sessionId, props.profileName, agent.name, provider]);

  const statusText = (): string => {
    const model = currentModel(state.models, state.model, state.modelChoice);
    const percent = contextPercent(usage);
    return [
      `Estado de ${agent.product}`,
      `Modelo: ${model ? modelName(model) : state.model ?? "sin datos"}`,
      ...(state.effort ? [`Esfuerzo: ${effortLabel(state.effort)}`] : []),
      ...(speed ? [`Velocidad: ${state.fast ? "rápida" : "estándar"}`] : []),
      `Permisos: ${modeOptions.find(option => option.value === mode)?.label ?? mode}`,
      ...(usage ? [`Contexto: ${contextTokensLabel(usage)}${percent !== null ? ` (${Math.round(percent)} %)` : ""}`] : []),
      ...(state.plan?.windows ?? []).map(window => `${window.label}: ${window.percent} %${window.resetsAt !== null ? ` (${resetLabel(window.resetsAt, Date.now(), props.settings.timeFormat)})` : ""}`),
      ...(state.sessionId ? [`Conversación: ${state.sessionId}`] : []),
    ].join("\n");
  };

  /** Comandos que resuelve el chat; el resto se envía al asistente como mensaje. */
  const runLocal = (name: string, args: string): boolean => {
    const local = localCommand(provider, name);
    if (!local) return false;
    stickRef.current = true;
    const wanted = args.toLowerCase();
    switch (local) {
      case "clear": case "new":
        if (!session.queue.ready) { session.notice("info", "Espera a que termine de cargar la cola antes de empezar otra conversación."); return true; }
        if (hasQueued) { session.notice("info", "Lee o cancela los mensajes en cola antes de empezar otra conversación."); return true; }
        if (props.workflow) props.onWorkflowStatus?.(sessionId, props.workflow.id, "paused", "Flujo pausado al empezar otra conversación.");
        cancelDictation();
        setPreviousPullRequestChat(conversationId);
        session.reset();
        titledRef.current = false;
        return true;
      case "model": {
        const match = wanted ? state.models.find(model => model.value.toLowerCase() === wanted || model.displayName.toLowerCase() === wanted) : null;
        if (match) session.setModel(match.value);
        else setMenuSignal(signal => ({ ...signal, model: signal.model + 1 }));
        return true;
      }
      case "effort":
        if (efforts.includes(wanted)) session.setEffort(wanted);
        else if (efforts.length || speed) setMenuSignal(signal => ({ ...signal, effort: signal.effort + 1 }));
        else session.notice("info", "El modelo elegido no tiene niveles de esfuerzo.");
        return true;
      case "fast": {
        if (!speed) { session.notice("info", "El modelo elegido no tiene velocidad rápida."); return true; }
        const fast = ["on", "si", "sí"].includes(wanted) ? true : wanted === "off" || wanted === "no" ? false : !state.fast;
        if (fast !== state.fast) session.setFast(fast);
        session.notice("info", fast ? `Velocidad rápida activada: ${speed.hint}` : "Velocidad estándar.");
        return true;
      }
      case "permissions":
        setMenuSignal(signal => ({ ...signal, mode: signal.mode + 1 }));
        return true;
      case "status":
        session.notice("info", statusText());
        return true;
      default:
        return session.runCommand(local, args);
    }
  };

  const flushingSend = useRef(false);
  const currentTurn = useStableCallback(() => state.pendingMessageIds[0]);
  /** `checked`: quien reparte los mensajes (`onBeforeSend`) ya dijo que este siga su camino. */
  const send = (override?: string, checked = false): void => {
    if (workflowLocked || handoffPending || queueSavingRef.current || flushingSend.current || composingVoice.current) return;
    if (editSendingRef.current || attachmentsRef.current.some(image => image.preparing) || docsRef.current.some(file => file.preparing)) return;
    const finishing = dictation.stop();
    if (finishing) {
      flushingSend.current = true;
      const generation = queueActionRef.current.generation;
      void finishing.then(ok => {
        flushingSend.current = false;
        if (ok && queueActionRef.current.mounted && generation === queueActionRef.current.generation) sendCurrent(override);
      });
      return;
    }
    const text = (override ?? draftRef.current).trim();
    const images = attachmentsRef.current;
    const attached = docsRef.current;
    if ((!text && !images.length && !attached.length) || images.some(image => image.preparing)
      || attached.some(file => file.preparing) || editSendingRef.current) return;
    const message = withAttachedFiles(text, attached.map(file => file.path));
    if (editing) {
      if (running) return;
      editSendingRef.current = true;
      setSubmittingEdit(true);
      stickRef.current = true;
      void session.edit(editing.id, message, images, images.map(image => image.preview)).then(() => {
        setDraft(editing.draft);
        setAttachments(editing.attachments);
        setDocs(editing.docs);
        setEditing(null);
      }).catch(error => {
        callbacks.current.onMessage(formatError(error));
        if (!callbacks.current.session.state.items.some(item => item.kind === "user" && item.id === editing.id)) setEditing(null);
      }).finally(() => { editSendingRef.current = false; setSubmittingEdit(false); });
      return;
    }
    const command = images.length || attached.length ? null : parseCommand(text);
    setDismissed(null);
    const localReason = command ? props.localCommandReason?.(command.name, command.args) : null;
    if (localReason) { callbacks.current.onMessage(localReason); return; }
    if (command && runLocal(command.name, command.args)) {
      setDraft("");
      return;
    }
    const intercepted = !checked && props.onBeforeSend?.(message, images.map(({ mediaType, data }) => ({ mediaType, data })), images.map(image => image.preview));
    if (intercepted) {
      const originalDraft = draftRef.current;
      const accept = (result: boolean | "blocked"): void => {
        if (result === "blocked" || draftRef.current !== originalDraft || attachmentsRef.current !== images || docsRef.current !== attached) return;
        if (!result) { sendCurrent(override, true); return; }
        setDraft(""); setAttachments([]); setDocs([]); stickRef.current = true;
      };
      if (typeof intercepted === "object") {
        // Mientras lo piensa, otra pulsación no manda el mismo mensaje dos veces.
        flushingSend.current = true;
        void intercepted.finally(() => { flushingSend.current = false; }).then(accept).catch(error => callbacks.current.onMessage(formatError(error)));
      } else accept(intercepted);
      return;
    }
    if (!session.queue.ready) {
      callbacks.current.onMessage("Espera a que termine de cargar la cola antes de enviar el mensaje.");
      return;
    }
    // La persona interviene: la conversación entre agentes vuelve a tener margen.
    if (props.coordination) coordinationHub.resetWakes(props.coordination.project);
    if ((running || hasQueued) && sendDuringWork !== "now") {
      if (running) queueWakeRef.current.armed = true;
      queueSavingRef.current = true;
      editSendingRef.current = true;
      setQueueSaving(true);
      void delivery.enqueue(message, images.map(({ mediaType, data }) => ({ mediaType, data })), images.map(image => image.preview)).then(() => {
        setDraft(""); setAttachments([]); setDocs([]); setDismissed(null);
      }).catch(error => callbacks.current.onMessage(`No se pudo guardar el mensaje en cola: ${formatError(error)}`))
        .finally(() => { queueSavingRef.current = false; editSendingRef.current = false; setQueueSaving(false); });
      return;
    }
    const unsent = { draft: draftRef.current, images, attached };
    const immediate = automatic && running && sendDuringWork === "now";
    const generation = queueActionRef.current.generation;
    if (automatic && sendDuringWork === "now") setSendDuringWork(null);
    setDraft("");
    setAttachments([]);
    setDocs([]);
    stickRef.current = true;
    // Un comando no da título a la conversación: lo dará el primer mensaje de verdad.
    if (!titledRef.current && !command) {
      titledRef.current = true;
      callbacks.current.onTitle(sessionId, conversationTitle(text || (attached.length === 1 && !images.length ? attached[0].name
        : attached.length ? "Archivos adjuntos" : images.length === 1 ? "Imagen" : "Imágenes")));
    }
    const restoreUnsent = (): void => {
      if (!draftRef.current && !attachmentsRef.current.length && !docsRef.current.length) {
        setDraft(unsent.draft); setAttachments(unsent.images); setDocs(unsent.attached);
      }
    };
    void (async () => {
      // Avisos de otras sesiones del proyecto: van delante del mensaje para el modelo; el hilo
      // muestra solo lo que escribió la persona. Un comando del proveedor va tal cual.
      const coordination = props.coordination;
      const notes = coordination && !command ? await coordination.pending().catch(() => []) : [];
      await gitChanges.prepare();
      if (immediate && (!queueActionRef.current.mounted || generation !== queueActionRef.current.generation
        || currentTurn() !== state.pendingMessageIds[0])) {
        if (queueActionRef.current.mounted) {
          restoreUnsent();
          callbacks.current.onMessage("El turno cambió. Revisa el mensaje antes de enviarlo de nuevo.");
        }
        return;
      }
      const payload = images.map(({ mediaType, data }) => ({ mediaType, data }));
      const previews = images.map(image => image.preview);
      const accepted = immediate && session.sendNow
        ? await session.sendNow(withNotes(notes, message), payload, previews, notes.length ? message : undefined,
            provider === "trex" ? workflowControl.supersedeActiveTurn : undefined)
        : await session.send(withNotes(notes, message), payload, previews, notes.length ? message : undefined);
      if (accepted === false) restoreUnsent();
      else if (notes.length) coordination?.delivered(notes.map(note => note.id));
    })().catch(error => { restoreUnsent(); callbacks.current.onMessage(formatError(error)); });
  };

  const sendCurrent = useStableCallback(send);

  // --- Sugerencias ------------------------------------------------------------
  const trigger = findTrigger(draft, caret, "@/$");
  const triggerKey = trigger ? `${trigger.char}:${trigger.start}` : null;
  const suggesting = trigger !== null && triggerKey !== dismissed;
  const wantsFiles = suggesting && trigger?.char === "@";
  const wantsSkills = suggesting && trigger?.char === "$";
  const [catalog, setCatalog] = useState(() => loadedMemory(cwd)?.skills);
  useEffect(() => {
    if (!wantsSkills) return;
    const refresh = () => setCatalog(loadedMemory(cwd)?.skills);
    refresh();
    window.addEventListener(MEMORY_CHANGED, refresh);
    return () => window.removeEventListener(MEMORY_CHANGED, refresh);
  }, [wantsSkills, cwd]);
  const suggestions = useMemo(() => suggesting && trigger
    ? buildSuggestions(trigger, { provider, files, agents: state.agents, commands: state.commands, skills: wantsSkills ? withSharedSkills(state.skills, catalog) : state.skills }) : [],
  // eslint-disable-next-line react-hooks/exhaustive-deps
  [suggesting, trigger?.char, trigger?.query, provider, files, state.agents, state.commands, state.skills, wantsSkills, catalog]);
  const showSuggestions = suggesting && (suggestions.length > 0 || (wantsFiles && files === null) || wantsSkills);
  const selectedSuggestion = suggestions[active] ? active : 0;
  const loadingSuggestions = wantsSkills ? skillsLoading || state.process === "starting" : wantsFiles && files === null;

  useEffect(() => { setActive(0); }, [trigger?.char, trigger?.query]);

  // La lista de archivos se lee al escribir `@` y se refresca si es antigua.
  useEffect(() => {
    if (!wantsFiles || Date.now() - filesAtRef.current < FILES_TTL_MS) return;
    filesAtRef.current = Date.now();
    const request = ++filesRequestRef.current;
    void listProjectFiles(cwd).then(next => { if (request === filesRequestRef.current) setFiles(next); })
      .catch(() => { if (request === filesRequestRef.current) setFiles(previous => previous ?? []); });
  }, [wantsFiles, cwd, files]);

  // Catálogo de la propia sesión: respeta el proyecto, la cuenta y los plugins del perfil.
  useEffect(() => {
    if (!wantsSkills || !visible || state.process !== "ready" || Date.now() - skillsAtRef.current < SKILLS_TTL_MS) return;
    skillsAtRef.current = Date.now();
    setSkillsLoading(true);
    setSkillsError(null);
    let cancelled = false;
    void session.refreshSkills().catch(error => {
      skillsAtRef.current = 0;
      if (!cancelled) setSkillsError(`No se pudieron cargar las skills: ${formatError(error)}`);
    }).finally(() => { if (rootRef.current) setSkillsLoading(false); });
    return () => { cancelled = true; };
  }, [wantsSkills, triggerKey, visible, state.process, session.refreshSkills]);

  /** Pone la sugerencia en el mensaje; una carpeta con Tab sigue abierta para entrar en ella. */
  const pick = (item: Suggestion, drill: boolean): void => {
    if (!trigger) return;
    if (item.kind === "command" && item.run) {
      send(item.insert.trim());
      return;
    }
    const next = applySuggestion(draft, trigger, item.kind === "folder" && !drill ? `${item.insert} ` : item.insert);
    setDraft(next.text);
    setCaret(next.caret);
    setActive(0);
    requestAnimationFrame(() => {
      const input = inputRef.current;
      if (!input) return;
      input.focus({ preventScroll: true });
      input.setSelectionRange(next.caret, next.caret);
    });
  };

  // Tras elegir en un selector, se sigue escribiendo en la caja.
  const backToInput = (): void => { requestAnimationFrame(() => inputRef.current?.focus({ preventScroll: true })); };

  // Una pregunta con viñetas también se puede contestar si el agente no usó su herramienta.
  const textQuestion = useMemo(() => pendingTextQuestion(deferredItems), [deferredItems]);

  // Identidad fija: las filas del hilo están memorizadas y no deben repintarse por ella.
  const answer = useStableCallback((item: PermissionItem, allowed: boolean, remember: boolean, choices?: QuestionChoice[]): void => {
    if (workflowLocked) return;
    if (item.id === textQuestion?.id) {
      setDismissedQuestion(item.id);
      const response = allowed ? textQuestionAnswer(choices ?? []) : "";
      if (response) session.send(response, [], []);
    } else session.answer(item, allowed, remember, choices);
    stickRef.current = true;
    // La caja vuelve a la vista en el siguiente render (si era una pregunta, ocupaba su sitio).
    backToInput();
  });

  /** Pregunta del asistente que espera respuesta: ocupa el sitio de la caja de mensaje. */
  const question = state.items.find((item): item is PermissionItem =>
    item.kind === "permission" && item.state === "pending" && item.toolName === "AskUserQuestion")
    ?? (!editing && textQuestion?.id !== dismissedQuestion ? textQuestion : null);

  const lastItem = state.items[state.items.length - 1];
  const thinking = !lastItem || lastItem.kind === "user" || lastItem.kind === "thinking";
  const controlProject = props.projectId ?? cwd;
  const controlRows = useMemo(() => {
    if (!running) return [];
    const sources = props.controlSources ?? [{ id: sessionId, session, title: props.taskAuthor ?? props.sessionTitle ?? "", stopGroup: undefined }];
    return sources.flatMap(({ id, session: source, title, stopGroup }) => {
      const current = source.state;
      const control = current.pendingTurns > 0 && !pendingPermissions(current) ? activeControl(current.items) : null;
      return control ? [{ ...control, sessionId: id, project: controlProject, name: controlNames[source.provider],
        title, since: current.turnStartedAt, stop: stopResponse, stopGroup }] : [];
    });
  }, [running, sessionId, controlProject, props.taskAuthor, props.sessionTitle, props.controlSources, session, stopResponse]);
  // El subchat de solo lectura usa los anclajes que ya publica el equipo en su panel principal.
  const showingControls = controlRows.length > 0 || (props.controlSources?.length === 0 && running && !!activeControl(state.items));
  const empty = state.items.length === 0 && studio.jobs.length === 0;
  // Solo la lista de tareas y el plan más recientes se muestran enteros; los anteriores quedan plegados.
  const { latestTodos, latestPlan, planIndex } = useMemo(() => {
    let todos: string | undefined, plan: string | undefined, index = -1;
    for (let at = threadItems.length - 1; at >= 0 && (!todos || !plan); at--) {
      const item = threadItems[at];
      if (item.kind !== "tool") continue;
      if (!todos && item.name === "TodoWrite") todos = item.id;
      if (!plan && item.name === "ExitPlanMode") { plan = item.id; index = at; }
    }
    return { latestTodos: todos, latestPlan: provider === "codex" ? plan : undefined, planIndex: index };
  }, [threadItems, provider]);
  // El plan se puede poner en marcha cuando es lo último que propuso Codex.
  const planReady = !props.planningOnly && !handoffPending && !running && mode === "plan" && latestPlan !== undefined
    && !threadItems.slice(planIndex + 1).some(item => item.kind === "user");
  const implementPlan = useStableCallback((): void => {
    if (handoffPending) return;
    session.setMode(workModeRef.current);
    stickRef.current = true;
    session.send("Implementa el plan.", [], []);
  });

  // Filas del hilo: se rehacen solo cuando cambia algo que muestran, no con cada tecla en la caja.
  const editingId = editing?.id ?? null;
  const busy = workflowLocked || preparing > 0 || handoffPending || hasQueued || !session.queue.ready;
  const tasks = useMemo(() => props.taskPlan ?? chatTasks(deferredItems, props.profileName ?? agent.name), [props.taskPlan, deferredItems, props.profileName, agent.name]);

  // Control remoto: el móvil ve esta sesión y la dirige por los mismos caminos que el teclado.
  // Sin ningún móvil conectado el puente no calcula nada (ver remoteBridge.ts).
  const remoteLock = workflowLocked ? "Un flujo de trabajo controla esta sesión ahora mismo." : handoffPending ? "Esta sesión tiene un traspaso pendiente." : null;
  const remoteQueues = (running || hasQueued) && (automatic || sendDuringWork !== "now" || interrupts);
  const remoteSend = async (text: string, files: RemoteFile[]): Promise<"queued" | "accepted"> => {
    if (remoteLock) throw new Error(remoteLock);
    if (!session.queue.ready) throw new Error("La cola de la sesión aún se está cargando. Prueba en unos segundos.");
    // Lo que sube el móvil ya está guardado en el PC: las imágenes se leen como en el escritorio
    // (el móvil ya las redujo) y el resto viaja como ruta al final del mensaje.
    const pictures = files.filter(file => file.image).slice(0, MAX_IMAGES);
    const docs = files.filter(file => !pictures.includes(file)).slice(0, MAX_FILES);
    const loaded = await Promise.all(pictures.map(file => readImageFile(file.path).catch(() => { throw new Error(`No se pudo abrir «${file.name}» en el PC.`); })));
    const images = loaded.map(({ mediaType, data }) => ({ mediaType, data }));
    const previews = loaded.map(({ mediaType, data }) => `data:${mediaType};base64,${data}`);
    const message = withAttachedFiles(text.trim(), docs.map(file => file.path));
    if (props.coordination) coordinationHub.resetWakes(props.coordination.project);
    if (remoteQueues) {
      if (running) queueWakeRef.current.armed = true;
      await delivery.enqueue(message, images, previews, "remote");
      return "queued";
    }
    stickRef.current = true;
    if (!titledRef.current) {
      titledRef.current = true;
      callbacks.current.onTitle(sessionId, conversationTitle(text.trim() || (docs.length === 1 && !images.length ? docs[0].name
        : docs.length ? "Archivos adjuntos" : images.length === 1 ? "Imagen" : "Imágenes")));
    }
    const coordination = props.coordination;
    const notes = coordination ? await coordination.pending().catch(() => []) : [];
    const accepted = await session.send(withNotes(notes, message), images, previews, notes.length ? message : undefined);
    if (accepted === false) throw new Error("El asistente no aceptó el mensaje. Revísalo en el PC.");
    if (notes.length) coordination?.delivered(notes.map(note => note.id));
    return "accepted";
  };
  useRemoteSession(sessionId, {
    summary: () => {
      const model = currentModel(state.models, state.model, state.modelChoice);
      return {
        id: sessionId, title: props.sessionTitle || "Sesión nueva", project: { id: props.projectId ?? cwd, name: projectName, path: cwd, order: 0 }, provider,
        agent: props.profileName ?? agent.name, model: model ? modelName(model) : state.model, status: remoteStatus(state),
        need: remoteNeed(pendingItem(state.items), cwd), activity: currentActivity(state.items, cwd), updatedAt: lastActivityAt(state, 0),
      };
    },
    detail: () => remoteDetail({ id: sessionId, state, cwd, tasks, queues: remoteQueues, queued: session.queue.snapshot.messages.length,
      dormant: state.process === "starting" && state.items.length === 0 && !!conversationId, locked: remoteLock }),
    voiceDetail: () => state.process === "starting" && !state.items.length && conversationId ? null
      : chatVoiceDetail(state, cwd, tasks, gitChanges.turns, sessionRequests),
    voiceSnapshot: () => ({ state, ready: session.queue.ready, team: props.voiceTeam, pending: remoteNeed(pendingItem(state.items), cwd)?.kind }),
    voiceSend: text => remoteSend(text, []),
    run: async action => {
      if (action.kind === "send") { await remoteSend(action.text, action.files); return; }
      if (action.kind === "interrupt") {
        if (!running) throw new Error("La sesión ya no está trabajando.");
        stopResponse();
        return;
      }
      const item = state.items.find((value): value is PermissionItem => value.kind === "permission" && value.id === action.item);
      if (!item || item.state !== "pending") throw new Error("Esa petición ya se respondió.");
      if (remoteLock) throw new Error(remoteLock);
      answer(item, action.allowed, action.remember, action.choices ?? undefined);
    },
  }, [state.items, state.pendingTurns, state.lastCompletion, state.process, state.model, tasks, remoteQueues, session.queue.snapshot, props.sessionTitle, remoteLock, projectName, props.voiceTeam?.phase]);
  useEffect(() => {
    // Al aparecer las primeras tareas el panel se abre solo si cabe junto al hilo; en un chat
    // más estrecho flotaría sobre la respuesta. El botón «Tareas» con su recuento sigue a la vista.
    if (tasks.length && !hadTasks.current && (rootRef.current?.clientWidth ?? Infinity) > SIDE_DOCK_MIN_WIDTH) setTasksOpen(true);
    hadTasks.current = tasks.length > 0;
  }, [tasks.length]);
  const revealTask = (task: ChatTask): void => {
    if (task.memberId && props.onOpenSubagent) { props.onOpenSubagent(task.memberId); return; }
    const matches = threadItems.filter(item => task.memberId ? props.itemLabels?.[item.id]?.memberId === task.memberId : item.id === task.sourceId);
    const target = matches[matches.length - 1];
    if (!target) { props.onMessage("La actividad aparecerá cuando se inicie esta tarea."); return; }
    cancelTaskReveal.current?.();
    revealingTask.current = true;
    const index = threadItems.indexOf(target);
    if (index < threadStart) setAnchorId(target.id);
    if ((rootRef.current?.clientWidth ?? Infinity) <= SIDE_DOCK_MIN_WIDTH) {
      setTasksOpen(false);
      taskToggle.current?.focus({ preventScroll: true });
    }
    stickRef.current = false;
    setAtBottom(false);
    // Prepending older rows can emit a scroll event at the former bottom.
    // Retain the requested window until its activity is mounted and positioned.
    cancelTaskReveal.current = enterAfterPaint(() => {
      cancelTaskReveal.current = null;
      const elements = rootRef.current?.querySelectorAll<HTMLElement>(task.memberId ? ".chat-agent-activity" : "[data-plan-source]");
      const matching = elements ? [...elements].filter(element => task.memberId ? element.dataset.memberId === task.memberId : element.dataset.planSource === task.sourceId) : [];
      const node = matching[matching.length - 1];
      if (node instanceof HTMLDetailsElement) node.open = true;
      node?.scrollIntoView({ block: "nearest", behavior: "auto" });
      revealingTask.current = false;
    });
  };
  const jump = props.jump;
  const target = useMemo(() => {
    if (!visible || !jump) return null;
    const exact = threadItems.find(item => item.id === jump.itemId);
    if (exact) return exact.id;
    const query = jump.snippet.replace(/^…/, "").trim().slice(0, 45).toLowerCase();
    if (jump.file && !jump.file.capture) {
      return threadItems.find(item => item.kind === "text" && sharedDeliveries(item.text, cwd).some(file => file.path === jump.file!.path))?.id ?? null;
    }
    if (!query || jump.file) return null;
    return threadItems.find(item => item.kind === jump.role && (item.kind === "user" || item.kind === "text")
      && item.text.toLowerCase().includes(query))?.id ?? null;
  }, [jump, visible, threadItems, cwd]);
  const lastJump = useRef<ChatJump | null>(null);
  useEffect(() => {
    if (!visible || !jump || target || state.process !== "ready" || lastJump.current === jump) return;
    const timer = window.setTimeout(() => {
      lastJump.current = jump;
      callbacks.current.onMessage("Se abrió la conversación. El mensaje no está entre los que cargó el proveedor.");
    }, 3500);
    return () => window.clearTimeout(timer);
  }, [visible, jump, target, state.process]);
  useLayoutEffect(() => {
    if (!jump || !target || lastJump.current === jump) return;
    if (threadItems.findIndex(item => item.id === target) < threadStart) { setAnchorId(target); return; }
    const frame = requestAnimationFrame(() => {
      const element = threadRef.current?.querySelector<HTMLElement>("[data-workspace-target]");
      if (!element) return;
      lastJump.current = jump;
      element.scrollIntoView({ block: "center" });
      element.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [jump, target, threadItems, threadStart]);

  const jobSpotsRef = useRef(new Map<string, string>());
  const rows = useMemo(() => {
    // Las filas de herramientas con un permiso pendiente se sustituyen por la tarjeta.
    const askingFor = new Set(threadItems.flatMap(item => item.kind === "permission" && item.state === "pending" && item.toolUseId ? [item.toolUseId] : []));
    const asked = (id: string): boolean => askingFor.has(id) || askingFor.has(id.split("#")[0]);
    const canEdit = (item: Extract<ChatItem, { kind: "user" }>): boolean =>
      !props.historyReadOnly && !item.fromQueue && !peerTurnNotes(item.text) && !answerTurn(item.text) && !changeTurn(item.text) && !messageTurn(item.text) && (provider === "codex" ? !!item.providerTurnId : /^[\da-f-]{36}$/i.test(item.id));
    const visibleItems = threadItems.slice(threadStart);
    const notices = noticeLayout(visibleItems, props.itemLabels, target);
    const rendered = visibleItems.map((item, offset) => {
      const animate = threadStart + offset >= enterFrom;
      const row = notices.get(offset);
      if (row === null) return null;
      if (row?.kind === "peer") return <PeerMessage key={item.id} notes={row.notes} at={row.at} animate={animate} />;
      const next = threadItems[threadStart + offset + 1];
      switch (item.kind) {
        case "user": {
          const answered = answerTurn(item.text);
          if (answered) return <ProjectAnswerMessage key={item.id} answers={answered} at={item.at} animate={animate} onOpen={props.onOpenProjectAnswer} onOpenSession={props.onOpenSession} />;
          const messages = messageTurn(item.text);
          if (messages) return <ProjectMessageCard key={item.id} messages={messages} at={item.at} animate={animate} />;
          const change = changeTurn(item.text);
          if (change) return <ProjectChangeMessage key={item.id} change={change} at={item.at} animate={animate} />;
          return <UserMessage key={item.id} id={item.id} text={item.text} images={item.images} previews={item.previews} at={item.at}
            onEdit={beginEdit} onResend={resendMessage} editing={editingId === item.id} editable={canEdit(item)} fromQueue={item.fromQueue}
            disabled={props.historyReadOnly || running || submittingEdit || busy} animate={animate} />;
        }
        case "text": {
          if (!item.text.trim()) return null;
          const user = responseOrigins.get(item.id);
          const label = props.itemLabels?.[item.id];
          const displayedText = label && /^\s*<trex_plan>[\s\S]*<\/trex_plan>\s*$/.test(item.text)
            ? item.text.replace(/^\s*<trex_plan>\s*/, "").replace(/\s*<\/trex_plan>\s*$/, "") : item.text;
          const response = <AssistantText key={item.id} text={displayedText} streaming={!item.final} animate={animate}
            regenerateId={user && canEdit(user) && user.images === user.previews.length ? user.id : undefined}
            onRegenerate={regenerateMessage} disabled={running || submittingEdit || busy || editingId !== null}
            actions={item.final && (next ? next.kind === "turn" || next.kind === "user" : !running)} />;
          return label ? <div key={item.id} className="chat-attributed-message">
            <div className="chat-message-author"><AgentIcon kind={label.provider} size={13} /><span>{label.label}</span></div>{response}</div> : response;
        }
        case "thinking": return <Thinking key={item.id} text={item.text} />;
        case "tool": {
          const tool = item.name.replace(/^.*__/, "");
          const delegated = tool === "trex_open_chat" || tool === "trex_create_project"
            ? sessionRequests.find(request => (tool === "trex_create_project" ? request.createProject : request.chatTitle)
              && request.key === item.input.key) : undefined;
          if (delegated) return <DelegatedChatCard key={item.id} request={delegated} onOpen={props.onOpenSession} />;
          const conflicts = item.name === "TrexPatch" && item.status === "error" ? parseEditConflict(item.output) : [];
          if (conflicts.length) return <PatchConflict key={item.id} files={conflicts} onResolve={props.historyReadOnly || props.inputLocked ? undefined : () => {
            const paths = conflicts.map(file => file.path).join(", ");
            const request = `Revisa el parche pendiente en ${paths}. Vuelve a leer los archivos, conserva los cambios existentes y resuelve los bloques de conflicto antes de intentar aplicar el parche de nuevo.`;
            setDraft(previous => previous.trim() ? `${previous}\n\n${request}` : request);
            inputRef.current?.focus();
          }} />;
          return asked(item.id) ? null : <div key={item.id} data-plan-source={["TodoWrite", "TaskCreate", "TaskUpdate"].includes(item.name) ? item.id : undefined}><ToolRow item={item} cwd={cwd}
          expanded={!tasks.length && item.id === latestTodos || item.id === latestPlan}
          onImplement={item.id === latestPlan && planReady ? implementPlan : undefined} />
            {item.name === "GenerateImage" && item.status === "done" && <NativeImage item={item} />}</div>;
        }
        // Las preguntas se responden en el panel que sustituye a la caja de mensaje.
        case "permission": return item.state !== "pending" || item.toolName === "AskUserQuestion" ? null
          : <PermissionCard key={item.id} item={item} cwd={cwd} agent={agent.name} onAnswer={answer} />;
        case "notice": return <Notice key={item.id} tone={item.tone} text={item.text}
          row={row?.kind === "standard" && row.count === 1 ? undefined : row} />;
        case "turn": return <WorkSummary key={item.id} summary={summaries.get(item.id)!} durationMs={item.durationMs}
          startedAt={item.startedAt} endedAt={item.endedAt} usage={item.usage} animate={animate} observed={gitChanges.turns[item.id.replace(/^history-/, "")]} />;
      }
    });
    const targetIndex = target ? visibleItems.findIndex(item => item.id === target) : -1;
    if (targetIndex >= 0) rendered[targetIndex] = <div key={target} data-workspace-target tabIndex={-1}
      className="chat-workspace-target">{rendered[targetIndex]}</div>;
    const groups = chatDisplayGroups(visibleItems, props.itemLabels, target);
    // Cada imagen va bajo el paso o el mensaje en que se pidió. Las de mensajes anteriores que no
    // están a la vista se quedan con ellos, salvo las que siguen en marcha: esas abren el hilo.
    const imagesAfter = new Map<number, string[]>();
    const places = placeImageJobs(threadItems, studio.jobs, jobSpotsRef.current);
    for (const job of studio.jobs) {
      const at = places.get(job.id)! - threadStart;
      if (at < 0 && threadStart > 0 && !activeImageJob(job)) continue;
      const group = at < 0 ? -1 : groups.findIndex(entry => at < entry.end);
      imagesAfter.set(group, [...imagesAfter.get(group) ?? [], job.id]);
    }
    const imagesAt = (group: number): ReactNode => {
      const ids = imagesAfter.get(group);
      return ids && <ImageJobs key={`images-${ids[0]}`} ids={ids} />;
    };
    const shownGroups = groups.map(group => {
      if (!group.author) {
        const count = group.end - group.start;
        if (count === 1) return rendered[group.start];
        return <details className="chat-commands" key={`commands-${visibleItems[group.start].id}`}>
          <summary><TerminalIcon size={15} />{count} comandos completados</summary>
          {rendered.slice(group.start, group.end)}
        </details>;
      }
      const items = visibleItems.slice(group.start, group.end);
      const live = !!group.author.busy && !visibleItems.slice(group.end).some(item => props.itemLabels?.[item.id]?.memberId === group.author!.memberId);
      // Sus permisos y preguntas pendientes se quedan en este hilo: la tarjeta avisa de que hay una.
      const attention = visibleItems.some(item => item.kind === "permission" && item.state === "pending" && props.itemLabels?.[item.id]?.memberId === group.author!.memberId);
      return <SubagentActivity key={items[0].id} author={group.author} items={items} live={live} attention={attention} onOpen={props.onOpenSubagent}>
        {props.onOpenSubagent ? null : rendered.slice(group.start, group.end).filter((_row, at) => items[at].kind !== "user")}</SubagentActivity>;
    });
    return [imagesAt(-1), ...shownGroups.flatMap((row, index) => imagesAfter.has(index) ? [row, imagesAt(index)] : [row])];
  }, [threadItems, studio.jobs, threadStart, enterFrom, provider, editingId, running, submittingEdit, busy, responseOrigins, summaries, latestTodos, latestPlan,
    planReady, cwd, agent.name, beginEdit, resendMessage, regenerateMessage, implementPlan, answer, props.historyReadOnly, props.itemLabels, props.onOpenSubagent, props.planningOnly, mode, session, tasks.length, target, gitChanges.turns, sessionRequests, props.onOpenSession]);
  const stderrTail = state.stderr.slice(-6).join("\n");
  // Una pestaña sin contenido (sin equipo o sin repositorio) no se muestra.
  // Otras sesiones vivas en este proyecto: su pestaña solo existe mientras las haya.
  const peers = coordination ? peersOf(coordination.board, coordination.session) : [];
  const gitAvailable = !general && (!!branch || pullRequests.links.length > 0);
  const activeSide = sideTab === "git" && !gitAvailable || sideTab === "team" && !props.toolbar || sideTab === "peers" && !peers.length ? null : sideTab;
  const tasksOpen = activeSide === "tasks", gitOpen = activeSide === "git", usageOpen = activeSide === "usage", peersOpen = activeSide === "peers", memoryOpen = activeSide === "memory";
  const tasksDone = tasks.filter(task => task.status === "completed").length;
  const sideToggle = (tab: SideTab): { current: HTMLButtonElement | null } =>
    tab === "lab" ? labToggle : tab === "team" ? teamToggle : tab === "git" ? gitToggle : tab === "usage" ? usageToggle : tab === "peers" ? peersToggle : tab === "memory" ? memoryToggle : taskToggle;
  const sideTip = (tab: SideTab, text: string): string => activeSide !== tab ? text : "Contraer panel · Esc";
  const header = visible && !activeSide ? props.chatToolsHost : null;
  // Al pasar de la cabecera al panel (y de vuelta) se montan botones nuevos.
  const pendingSideFocus = useRef<{ current: HTMLButtonElement | null } | null>(null);
  useLayoutEffect(() => {
    pendingSideFocus.current?.current?.focus({ preventScroll: true });
    pendingSideFocus.current = null;
  }, [activeSide]);
  const toggleSide = (side: SideTab): void => {
    pendingSideFocus.current = sideToggle(side);
    setSideTab(tab => tab === side ? null : side);
  };
  const closeSide = (focus: { current: HTMLButtonElement | null }): void => {
    pendingSideFocus.current = focus;
    setSideTab(null);
  };
  // Acciones con identidad fija para los paneles memorizados (ver `modeOptions` más arriba).
  const removeQueued = useStableCallback((id: string): void => {
    void queueAction(() => session.queue.client.remove(id)).catch(error => callbacks.current.onMessage(formatError(error)));
  });
  const editQueued = useStableCallback((id: string, text: string, expectedText: string) => queueAction(() => session.queue.client.update(id, text, expectedText)));
  const sendQueued = useStableCallback((message: QueuedMessage) => sendQueuedNow(message));
  const restoreQueued = useStableCallback((id: string) => queueAction(() => session.queue.client.restoreDirect(id)));
  const queuedBlockedReason = useStableCallback((message: QueuedMessage): string | null =>
    hasDirectQueue ? "Revisa el envío directo pendiente antes de enviar otro mensaje." : props.queuedSendReason?.(message) ?? null);
  const chooseModel = useStableCallback((model: string): void => { session.setModel(model); backToInput(); });
  const openEffort = useStableCallback(() => setMenuSignal(signal => ({ ...signal, effort: signal.effort + 1 })));
  const openAllUsage = useStableCallback((): void => setSideTab("usage"));
  const compactNow = useStableCallback((): void => {
    stickRef.current = true;
    // Claude Code resume con su propio `/compact`; Codex, con su petición.
    if (!runLocal("compact", "")) session.send("/compact", [], []);
    backToInput();
  });
  const closeGit = useStableCallback((): void => closeSide(gitToggle));
  const openUsage = useRef<() => void>(null);
  const git = useMemo(() => branch ? { cwd, branch, busy: running || submittingEdit, visible,
    onChange: setBranch, onMessage: relayMessage } : undefined, [branch, cwd, running, submittingEdit, visible, relayMessage]);
  if (!viewReady) return null;
  const locked = !!question || workflowLocked || submittingEdit || queueSaving || handoffPending;
  const hasDraft = !!draft.trim() || attachments.length > 0 || docs.length > 0;
  const dictating = dictation.active || dictation.starting || dictation.finishing;
  const canDeliver = (running || hasQueued) && !editing && !question;
  const sendLabel = editing ? "Guardar y regenerar" : !canDeliver ? "Enviar"
    : sendDuringWork === "queue" ? "Añadir a la cola" : sendDuringWork === "after" ? "Enviar cuando termine"
    : sendDuringWork === "auto" ? "Entregar durante la tarea" : interrupts && running ? "Interrumpir y enviar" : "Enviar ahora";
  const deliveryOptions = [
    ...(automatic ? [
      { value: "auto", label: "Automático", description: "Incorpora tu indicación durante la tarea, sin detenerla" },
      { value: "after", label: "Después", description: "Guarda este mensaje para el siguiente turno" },
    ] : [{ value: "queue", label: "En cola", description: "El agente decide cuándo leer el mensaje" }]),
    { value: "now", label: "Enviar ahora", description: interrupts ? "Interrumpe la tarea actual para enviar el mensaje" : "Entrega el mensaje durante el trabajo en curso" },
  ];
  const openShortcut = (char: typeof COMPOSER_HINTS[number]["char"]): void => {
    const { text, start } = insertionPoint();
    const next = insertTrigger(text, start, char);
    if (next.text !== text) {
      nextSelectionRef.current = { start: next.caret, end: next.caret };
      setDraft(next.text);
    }
    setCaret(next.caret);
    setDismissed(null);
    backToInput();
  };
  const moreActions: ComposerAction[] = [
    { id: "attach", label: "Adjuntar archivo", icon: <PaperclipIcon />, disabled: locked, run: () => void attachFiles() },
    ...(studio.enabled ? [{ id: "images", label: "Imágenes con Codex", hint: "Generar, editar y abrir la biblioteca", icon: <ImageIcon />,
      disabled: locked || !studio.ready, run: () => studio.open({ prompt: draft }) }] : []),
    ...COMPOSER_HINTS.map(({ char, label, icon }) => ({
      id: char, label, icon, shortcut: char, disabled: locked || (char === "/" && hasDraft),
      hint: char === "/" && hasDraft ? "Los comandos se inician con el mensaje vacío." : undefined,
      run: () => openShortcut(char),
    })),
    { id: "usage", label: branch ? "Uso y rama" : "Uso y contexto", icon: <GaugeIcon />, run: () => openUsage.current?.() },
    ...(hasDraft && !dictating && !question ? [{ id: "dictate", label: "Dictar por voz", icon: <MicIcon />, disabled: locked, run: toggleDictation }] : []),
    ...(canDeliver && !queueOnly ? deliveryOptions.filter(o => o.value !== sendDuringWork).map(o => ({
      id: `delivery-${o.value}`, label: o.value === "now" && interrupts ? "Interrumpir y enviar" : `Entrega · ${o.label}`,
      icon: <HistoryIcon />, run: () => { setSendDuringWork(o.value); backToInput(); },
    })) : []),
    ...(props.a11yEnabled || state.items.some(item => item.kind === "tool" && item.a11yEvents?.length)
      ? [{ id: "window-activity", label: "Actividad por ventana", icon: <ListIcon size={14} />,
        run: () => setWindowActivityOpen(true) }] : []),
    ...(props.a11yEnabled ? [{ id: "window-scope", label: "Ventanas compartidas", icon: <SessionsIcon size={14} />,
      run: () => setWindowScopeOpen(true) }] : []),
    ...(props.onPlanHere && provider !== "antigravity" ? [{ id: "plan", label: "Planear aquí", icon: <MapIcon size={14} />,
      hint: handoffDisabled ? handoffHint : "Prepara un plan con otro agente sin salir de este chat.", disabled: handoffDisabled, run: planHere }] : []),
    ...(props.onHandoffRequest ? [{ id: "handoff", label: "Continuar con otro agente", icon: <RotateIcon size={14} />,
      hint: handoffHint, disabled: handoffDisabled, run: requestHandoff }] : []),
  ];

  const sideTabs = (
    <div className="chat-side-tabs" role="group" aria-label="Paneles del chat"
      onKeyDown={event => {
        if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
        const tabs = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button[aria-expanded]"));
        const current = tabs.indexOf(event.target as HTMLButtonElement);
        if (current < 0) return;
        event.preventDefault();
        const next = event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1
          : (current + tabs.length + (event.key === "ArrowRight" ? 1 : -1)) % tabs.length;
        tabs[next].focus({ preventScroll: true });
      }}>
      {props.toolbar && <button ref={teamToggle} type="button" className="chat-side-tab chat-team-toggle tip-below" aria-label="Equipo"
        data-tip={sideTip("team", "Equipo")} aria-expanded={activeSide === "team"} aria-controls={activeSide === "team" ? `team-${sessionId}` : undefined}
        onClick={() => toggleSide("team")}>
        <ProfilesIcon size={18} /><span className="chat-side-label">Equipo</span>
        {running && activeSide !== "team" && <span className="activity-mark" aria-hidden="true" />}</button>}
      <UsageToggle ref={usageToggle} profiles={props.settings.profiles} expanded={usageOpen} controls={usageOpen ? `usage-${sessionId}` : undefined}
        onClick={() => toggleSide("usage")} />
      <button ref={taskToggle} type="button" className="chat-task-toggle tip-below" aria-label={tasks.length ? `Tareas: ${tasksDone} de ${tasks.length} completadas` : "Tareas"}
        data-tip={sideTip("tasks", tasks.length ? `Tareas · ${tasksDone} de ${tasks.length}` : "Tareas")} aria-expanded={tasksOpen} aria-controls={tasksOpen ? `tasks-${sessionId}` : undefined}
        onClick={() => toggleSide("tasks")}>
        <ListIcon size={18} /><span className="chat-side-label">Tareas</span>{tasks.length > 0 && <small>{tasksDone}/{tasks.length}</small>}</button>
      {peers.length > 0 && <button ref={peersToggle} type="button" className="chat-task-toggle chat-peers-toggle tip-below"
        data-tip={sideTip("peers", peers.length === 1 ? "Sesiones · otra sesión en este proyecto" : `Sesiones · ${peers.length} más en este proyecto`)}
        aria-label={peers.length === 1 ? "Sesiones: otra sesión trabaja en este proyecto" : `Sesiones: ${peers.length} sesiones más trabajan en este proyecto`}
        aria-expanded={peersOpen} aria-controls={peersOpen ? `peers-${sessionId}` : undefined}
        onClick={() => { setPeerHelp(false); toggleSide("peers"); }}>
        <SessionsIcon size={18} /><span className="chat-side-label">Sesiones</span><small>{peers.length}</small>
        {!peersOpen && peers.some(peer => peer.working) && <span className="activity-mark" aria-hidden="true" />}</button>}
      {peersOpen && <button type="button" className="chat-help-toggle tip-below" ref={peerHelpButton}
        data-tip="Cómo se coordinan" aria-label="Cómo se coordinan" aria-pressed={peerHelp} aria-controls={`peer-help-${sessionId}`}
        onClick={() => setPeerHelp(open => !open)}><InfoIcon size={15} /></button>}
      {gitAvailable && <button ref={gitToggle} type="button" className="chat-task-toggle chat-git-toggle tip-below" aria-label={branch ? `Git · ${branch}` : "Git"} data-tip={branch ? `Git · ${branch}` : "Git"}
        aria-expanded={gitOpen} aria-controls={gitOpen ? `git-${sessionId}` : undefined}
        onClick={() => toggleSide("git")}>
        <BranchIcon size={18} /><span className="chat-side-label">Git</span></button>}
      <button ref={memoryToggle} type="button" className="chat-task-toggle chat-memory-toggle tip-below" aria-label="Memoria compartida de los agentes"
        data-tip={sideTip("memory", "Memoria · lo que recuerdan todos los agentes")} aria-expanded={memoryOpen} aria-controls={memoryOpen ? `memory-${sessionId}` : undefined}
        onClick={() => toggleSide("memory")}>
        <MemoryIcon size={18} /><span className="chat-side-label">Memoria</span></button>
      <button ref={labToggle} type="button" className="chat-task-toggle tip-below" aria-label="Navegador de pruebas"
        data-tip={sideTip("lab", "Navegador de pruebas · Chromium aislado")} aria-expanded={activeSide === "lab"}
        aria-controls={activeSide === "lab" ? `lab-${sessionId}` : undefined} onClick={() => toggleSide("lab")}>
        <GlobeIcon size={18} /><span className="chat-side-label">Navegador</span></button>
      {activeSide && <button type="button" className="chat-side-fold tip-below" aria-label="Contraer barra"
        data-tip="Contraer barra · Esc" onClick={() => closeSide(sideToggle(activeSide))}>
        <CollapseRightIcon /></button>}
    </div>
  );

  return <ImageContext.Provider value={{ studio, canAttach: !locked && attachments.length < MAX_IMAGES,
    attach: async photo => addImages([await readImageFile(photo.path)]) }}>
    {visible && studio.ready && studio.draft && <ImageStudio attachments={attachments} />}
    <div ref={rootRef} className={`chat${empty ? " is-empty" : ""}${dragging ? " is-dragging" : ""}${activeSide ? " has-side" : ""}`}
    style={{ "--chat-font-size": `${settings.fontSize}px` } as CSSProperties}
    onDragOver={event => { if (hasFiles(event.dataTransfer)) { event.preventDefault(); setDragging(true); } }}
    onDragLeave={event => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDragging(false); }}
    onDrop={event => {
      if (!hasFiles(event.dataTransfer)) return;
      event.preventDefault();
      setDragging(false);
      addDropped(Array.from(event.dataTransfer.files));
    }}>
    {visible && windowScopeOpen && <WindowScopeDialog sessionId={sessionId} onClose={() => setWindowScopeOpen(false)} />}
    {visible && windowActivityOpen && <WindowActivityDialog items={state.items} onClose={() => setWindowActivityOpen(false)} />}
    <div className="chat-workspace"><div className="chat-main">
    <div className="chat-scroll" ref={scrollRef} onScroll={onScroll}>
      <SharedFilesContext.Provider value={filesContext}>
      <div className="chat-thread" ref={threadRef} onClickCapture={event => {
        // Keep the expanded summary in place even when the thread was following new output.
        if (!stickRef.current || !(event.target instanceof Element) ||
          !event.target.closest(".peer-exchange summary, .peer-read, .chat-notice summary, .chat-patch-conflict summary")) return;
        stickRef.current = false;
        requestAnimationFrame(onScroll);
      }}>
        {props.workflow && <div className={`chat-workflow is-${props.workflow.status}`} aria-label="Control entre agentes">
          <div className="chat-workflow-route">
            <span className={props.workflow.role === "planner" ? "current" : ""}><MapIcon size={13} />
              <span><small>Planificación</small><strong>{props.workflow.planner.profileName}</strong><em>{props.workflow.planner.model ?? "Modelo del perfil"}{props.workflow.planner.effort ? ` · ${effortLabel(props.workflow.planner.effort)}` : ""}</em></span></span>
            <i className="chat-workflow-arrow" aria-hidden="true"><ArrowDownIcon size={13} /></i>
            <span className={props.workflow.role === "executor" ? "current" : ""}><AgentIcon kind={props.workflow.executor.provider} size={14} />
              <span><small>Implementación</small><strong>{props.workflow.executor.profileName}</strong><em>{props.workflow.executor.model ?? "Modelo del perfil"}{props.workflow.executor.effort ? ` · ${effortLabel(props.workflow.executor.effort)}` : ""}</em></span></span>
          </div>
          <div className="chat-workflow-state" role="status">
            <span>{props.workflow.error ?? ({ planning: "Preparando el plan · implementación automática al terminar", waiting: "Esperando el plan definitivo",
              transferring: "Guardando el plan y preparando al ejecutor…", executing: props.workflow.role === "planner" ? "Plan entregado al ejecutor" : "Implementando el plan",
              completed: "Respuesta del ejecutor lista", paused: "Flujo pausado", failed: "Flujo detenido por un error" })[props.workflow.status]}</span>
            <div className="chat-workflow-actions">
              {props.workflow.peerTabId && <button type="button" onClick={() => props.onWorkflowPeer?.(props.workflow!.peerTabId!)}>
                {props.workflow.role === "planner" ? "Ver implementación" : "Ver planificación"}</button>}
              {["planning", "waiting", "transferring", "executing"].includes(props.workflow.status)
                ? <button type="button" onClick={stopResponse}>Detener flujo</button>
                : props.workflow.status !== "completed" && !(props.workflow.role === "planner" && props.workflow.peerTabId)
                  && !handoffPending && <button type="button" disabled={running || queueSaving || hasQueued || !session.queue.ready || handoffDelivery.loading}
                    onClick={() => void workflowControl.resume()}>{props.workflow.role === "planner" && props.workflow.plan ? "Reintentar implementación" : "Reanudar flujo"}</button>}
            </div>
          </div>
        </div>}
        {empty && !handoffPending && (props.emptyState ? <ChatWelcome content={props.emptyState} provider={provider} /> : <ChatGreeting
          variant={settings.chatWelcome} projectName={projectName} cwd={cwd} provider={provider} activity={activity} general={general}
        />)}
        {threadStart > 0 && <button type="button" className="chat-earlier" onClick={showEarlier}>
          Mostrar mensajes anteriores
        </button>}
        {rows}
        {controlRows.map(row => <ControlRegistration key={row.sessionId} row={row} />)}
        {visible && !empty && <ControlActivity current={sessionId} project={controlProject} />}
        {running && permissions === 0 && !showingControls && <div className="chat-working" role="status">
          <span className="activity-mark" aria-hidden="true" />
          <span className="chat-working-label">{thinking ? "Pensando…" : "Trabajando…"}</span>
          {state.turnStartedAt !== null && <WorkingTime since={state.turnStartedAt} live={visible} />}
          {state.turnStartedAt !== null && <span className="chat-working-since">desde las {formatClock(state.turnStartedAt, props.settings.timeFormat)}</span>}
          <span className="chat-working-hint">Esc para detener</span>
        </div>}
        {handoffPending && <div className="chat-handoff-status" role={handoffDelivery.error ? "alert" : "status"}>
          <div className="chat-handoff-heading"><RotateIcon size={16} /><strong>Continuación de {props.handoff?.sourceLabel}</strong></div>
          <p>{handoffDelivery.error ?? (handoffDelivery.sending ? "Entregando el contexto al asistente…"
            : handoffDelivery.loading ? "Recuperando el contexto guardado…"
            : props.workflow?.status === "paused" ? "Flujo pausado. El contexto se enviará al reanudar."
            : handoffDelivery.requiresReview ? "El contexto sigue disponible. Revisa el historial antes de volver a enviarlo."
            : "Preparando al asistente para continuar el trabajo…")}</p>
          {(handoffDelivery.error || handoffDelivery.requiresReview || props.workflow?.status === "paused" || props.workflow?.status === "failed" || state.process === "failed" || state.process === "exited") &&
            <button type="button" className="btn btn-small" disabled={handoffDelivery.loading || handoffDelivery.sending || running}
              onClick={() => {
                if (props.workflow) props.onWorkflowStatus?.(sessionId, props.workflow.id, props.workflow.role === "planner" ? "planning" : "executing");
                handoffDelivery.retry();
              }}>{props.workflow?.status === "paused" ? "Reanudar flujo" : handoffDelivery.requiresReview && !handoffDelivery.error ? "Enviar contexto" : "Reintentar continuación"}</button>}
        </div>}
        {!handoffPending && session.setup && state.process !== "exited" && state.process !== "failed" && <div className="chat-ended">
          <p>{session.setup.description}</p>{session.setup.actions.map(action => <button key={action.label} type="button" className="btn btn-small" disabled={session.setup!.busy}
            onClick={() => void action.run()}>{session.setup!.busy ? "Conectando…" : action.label}</button>)}
        </div>}
        {!handoffPending && (state.process === "exited" || state.process === "failed") && <div
          className={`chat-ended${state.process === "failed" || state.exitCode !== null && state.exitCode !== 0 ? " is-error" : ""}`}
          role={state.process === "failed" ? "alert" : "status"}>
          <div>
            <strong>{state.process === "failed" ? `${agent.product} no pudo arrancar` : `La sesión de ${agent.product} se cerró`}</strong>
            {state.exitCode !== null && state.exitCode !== 0 && <span> · código {state.exitCode}</span>}
          </div>
          {stderrTail && <pre>{stderrTail}</pre>}
          {session.setup && <><p>{session.setup.description}</p>{session.setup.actions.map(action => <button key={action.label} type="button" className="btn btn-small" disabled={session.setup!.busy}
            onClick={() => void action.run()}>{session.setup!.busy ? "Conectando…" : action.label}</button>)}</>}
          <button type="button" className="btn btn-small" disabled={session.setup?.busy} onClick={() => void session.start().catch(error => session.notice("error", formatError(error)))}>
            {state.process === "failed" ? "Reintentar" : "Reanudar conversación"}
          </button>
        </div>}
      </div>
      </SharedFilesContext.Provider>
    </div>

    <div className="chat-composer-wrap" ref={composerRef}>
     {!atBottom && !empty && <button type="button" className="chat-to-bottom" aria-label="Ir al final" data-tip="Ir al final" onClick={scrollToBottom}>
       <ArrowDownIcon size={17} />
     </button>}
     <div className="chat-composer-accessories">
      <div className="composer-tools" role="group" aria-label="Actividad del chat">
       {props.composerLead && <ComposerPanel label="Planificación" title="Planificación y ejecución" icon={<MapIcon size={13} />}>{props.composerLead}</ComposerPanel>}
       <BackgroundTerminals owners={terminalOwners} />
       <ProjectQuestions requests={sessionRequests} orphans={projectOrphans} onAdopt={adoptAnswer} onDismiss={dismissAnswer} onOpenSession={props.onOpenSession} />
       <IncomingChanges requests={incoming.requests} />
       {delivery.received && <span className="chat-delivery-confirmed" role="status">{provider === "claude" ? "Enviado" : "Recibido"}</span>}
       <QueuedMessages compact onFocusComposer={focusComposer} queue={session.queue} running={running} busy={queueSaving || submittingEdit || handoffPending || workflowLocked}
         delivering={delivery.sending} interrupts={interrupts && running}
         onContinue={wakeQueue} onRemove={removeQueued} onEdit={editQueued} onSendNow={sendQueued} onRestoreDirect={restoreQueued}
         directDisabledReason={queuedBlockedReason} />
      </div>
     </div>
     <div className="chat-dock">
      <ImageConsent />
      {showSuggestions && !question && <Suggestions id={`${sessionId}-suggestions`} items={suggestions} active={selectedSuggestion} loading={loadingSuggestions}
        loadingLabel={wantsSkills ? "Cargando skills…" : "Buscando archivos…"}
        emptyLabel={wantsSkills ? skillsError ?? (state.skills.length || catalog?.entries.length ? "No hay skills que coincidan con tu búsqueda." : "No hay skills disponibles en esta sesión.") : undefined}
        onPick={pick} onHover={setActive} />}
      {question && <QuestionPanel key={question.id} item={question} agent={agent.name} active={visible && focused} onAnswer={answer} />}
      {/* Mientras hay una pregunta, la caja se oculta sin desmontarse: lo escrito sigue ahí al volver. */}
      <form id={composerId} className="chat-composer" hidden={!!question} onSubmit={event => { event.preventDefault(); send(); }}>
        {editing && <div className="chat-edit-banner" role="status">
          <PencilIcon size={14} /><span><strong>Editar mensaje</strong><small>Regenera las respuestas desde este punto</small></span>
          <button type="button" className="chat-copy tip" aria-label="Cancelar edición" data-tip="Cancelar edición (Esc)"
            disabled={submittingEdit} onClick={cancelEdit}><CloseIcon size={14} /></button>
        </div>}
        {(attachments.length > 0 || docs.length > 0) && <div className="chat-attachments">
          {attachments.map((image, index) => <div key={image.id} className={`chat-attachment${image.preparing ? " loading" : ""}`}>
            <button type="button" className="chat-attachment-view" aria-label={`Ver imagen ${index + 1}: ${image.name}`}
              title={`${imageReference(index)} · ${image.name}`} disabled={image.preparing}
              onClick={() => {
                const ready = attachments.filter(item => !item.preparing);
                viewer.open(ready.map(item => ({ src: item.preview, name: `${imageReference(attachments.indexOf(item))} · ${item.name}` })), ready.indexOf(image));
              }}>
              {image.preparing ? <span className="chat-spinner" aria-label="Preparando imagen" /> : <img src={image.preview} alt={image.name} />}
              <span className="chat-image-number" aria-hidden="true">{index + 1}</span>
            </button>
            <button type="button" className="chat-attachment-remove" aria-label={`Quitar imagen ${index + 1}: ${image.name}`}
              disabled={submittingEdit} onClick={() => removeImage(image.id)}><CloseIcon size={11} strokeWidth={2.2} /></button>
          </div>)}
          {docs.map((file, index) => <div key={file.id} className={`chat-attachment chat-attachment-file${file.preparing ? " loading" : ""}`}>
            <button type="button" className="chat-attachment-view" aria-label={`Abrir archivo ${index + 1}: ${file.name}`}
              title={`${fileReference(index)} · ${file.path || file.name}`} disabled={file.preparing}
              onClick={() => void openFile(file.path).catch(error => callbacks.current.onMessage(formatError(error)))}>
              <span className="chat-attachment-icon">
                {file.preparing ? <span className="chat-spinner" aria-label="Preparando archivo" /> : <FileBadge name={file.name} dir={false} />}
                <span className="chat-image-number" aria-hidden="true">{index + 1}</span>
              </span>
              <span className="chat-attachment-text">
                <span className="chat-attachment-name">{file.name}</span>
                <span className="chat-attachment-detail">{file.preparing ? "Preparando…"
                  : [KIND_LABELS[fileKind(file.name)], file.size >= 0 ? formatBytes(file.size) : ""].filter(Boolean).join(" · ")}</span>
              </span>
            </button>
            <button type="button" className="chat-attachment-remove" aria-label={`Quitar archivo ${index + 1}: ${file.name}`}
              disabled={submittingEdit} onClick={() => removeDoc(file.id)}><CloseIcon size={11} strokeWidth={2.2} /></button>
          </div>)}
        </div>}
        {(dictation.starting || dictation.active || dictation.error) && <div
          className={`chat-dictation-status${dictation.error ? " is-error" : ""}`} role={dictation.error ? "alert" : "status"}>
          {dictation.error ?? (dictation.finishing ? "Finalizando dictado…" : dictation.starting ? "Abriendo micrófono…" : "Dictando")}
        </div>}
        <div className="chat-input-row">
        <div className="chat-input-field">
        {/* El campo sigue siendo un textarea editable. El espejo colorea sus tramos. */}
        <div ref={mirrorRef} className="chat-input-mirror" aria-hidden="true">
          {(() => {
            let offset = 0;
            return referenceParts(draft, { Imagen: attachments.length, Archivo: docs.length }).map((part, index) => {
              const start = offset;
              offset += part.text.length;
              if ("kind" in part) return <mark key={index} className="chat-ref" data-kind={part.kind}><span>[</span>{part.text.slice(1, -1)}<span>]</span></mark>;
              if (!liveDraft?.preview || liveDraft.start >= offset || liveDraft.end <= start) return part.text;
              const from = Math.max(0, liveDraft.start - start);
              const to = Math.min(part.text.length, liveDraft.end - start);
              return <span key={index}>{part.text.slice(0, from)}<mark className="chat-dictated-preview">{part.text.slice(from, to)}</mark>{part.text.slice(to)}</span>;
            });
          })()}
          {draft.endsWith("\n") ? "​" : ""}
        </div>
        <textarea ref={inputRef} rows={1} value={draft} readOnly={locked} aria-label={`Mensaje para ${agent.name}`}
          aria-describedby={`${sessionId}-input-hints`}
          aria-autocomplete="list" aria-expanded={showSuggestions} aria-controls={showSuggestions ? `${sessionId}-suggestions` : undefined}
          aria-activedescendant={showSuggestions && suggestions.length ? `${sessionId}-suggestions-${selectedSuggestion}` : undefined}
          placeholder={running
            ? sendDuringWork === "queue" ? "Añade un mensaje a la cola…" : sendDuringWork === "after" ? "Escribe para el siguiente turno…" : "Envía una indicación…"
            : props.composerPlaceholder??"Escribe un mensaje…"}
          onChange={event => {
            nextSelectionRef.current = null;
            setDraft(event.target.value);
            setCaret(event.target.selectionStart);
            if (!event.target.value) setDismissed(null);
          }}
          onCompositionStart={() => { composingVoice.current = true; }}
          onCompositionEnd={() => {
            composingVoice.current = false;
            queueMicrotask(() => {
              if (composingVoice.current) return;
              for (const event of pendingVoice.current.splice(0)) applyDictation(event);
            });
          }}
          onSelect={event => setCaret(event.currentTarget.selectionStart)}
          onScroll={event => { if (mirrorRef.current) mirrorRef.current.scrollTop = event.currentTarget.scrollTop; }}
          onPaste={event => {
            const files = Array.from(event.clipboardData.items)
              .filter(item => item.kind === "file")
              .map(item => item.getAsFile()).filter((file): file is File => !!file);
            if (files.length) {
              event.preventDefault();
              addDropped(files);
            } else if (!event.clipboardData.getData("text/plain")) {
              // WebKitGTK no siempre entrega las capturas al evento: se leen del portapapeles nativo.
              event.preventDefault();
              void pasteFromClipboard();
            }
          }}
          onKeyDown={event => {
            // Con sugerencias abiertas, las flechas, Enter, Tab y Esc son suyas.
            if (showSuggestions && !event.nativeEvent.isComposing) {
              const count = suggestions.length;
              if ((event.key === "ArrowDown" || event.key === "ArrowUp") && count) {
                event.preventDefault();
                setActive(index => (index + (event.key === "ArrowDown" ? 1 : -1) + count) % count);
                return;
              }
              if (((event.key === "Enter" && !event.shiftKey) || event.key === "Tab") && suggestions[selectedSuggestion]) {
                event.preventDefault();
                pick(suggestions[selectedSuggestion], event.key === "Tab");
                return;
              }
              if (event.key === "Enter" && !event.shiftKey && wantsSkills) { event.preventDefault(); return; }
              if (event.key === "Escape") {
                event.preventDefault();
                setDismissed(triggerKey);
                return;
              }
            }
            if (!NATIVE_PASTE.includes(settings.pasteShortcut) && matchesPasteShortcut(event.nativeEvent, settings.pasteShortcut)) {
              event.preventDefault();
              void pasteFromClipboard();
            } else if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault();
              send();
            } else if (event.key === "Escape" && editing) {
              event.preventDefault();
              cancelEdit();
            } else if (event.key === "Escape" && running) {
              event.preventDefault();
              stopResponse();
            }
          }} />
        <span id={`${sessionId}-input-hints`} className="sr-only">Escribe / para comandos, $ para skills y @ para citar archivos o carpetas.</span>
        </div>
        </div>
      </form>
      <div className="chat-controls">
        <div className="chat-tray">
          <ComposerMoreMenu actions={moreActions} />
          <ModelMenu provider={provider} models={state.models} model={state.model} choice={state.modelChoice}
            effort={state.effort} onOpenEffort={efforts.length ? openEffort : undefined}
            onModel={chooseModel} openSignal={menuSignal.model} triggerClassName="chat-composer-model" />
          <ComposerSettings mode={mode} modes={modeOptions} onMode={session.setMode}
            levels={efforts} effort={state.effort} onEffort={session.setEffort} speed={speed} fast={state.fast} onFast={session.setFast}
            openSignal={menuSignal} />
        </div>
        <div className="chat-input-actions">
          <UsageMenu openRef={openUsage} git={git} usage={usage} plan={state.plan} apiUsage={state.apiUsage} costUsd={state.costUsd} product={agent.product} busy={handoffPending || running || state.process !== "ready"}
            controls={session.usageControls} canCompact={session.supportsCompact} autoCompactAt={session.autoCompactAt} showUnavailable={provider === "trex" || provider === "antigravity"}
            onOpenAll={openAllUsage} onCompact={compactNow} />
          {!question && <>
            {(!hasDraft || dictating) && <button type="button" className={`chat-icon-btn chat-dictate tip${dictation.active ? " is-active" : ""}`} aria-pressed={dictation.active}
              data-tip={dictation.error ?? (dictation.active ? "Dejar de dictar" : "Dictar por voz")} aria-label={dictation.active ? "Dejar de dictar" : "Dictar por voz"}
              disabled={dictation.starting || dictation.finishing || locked}
              onClick={toggleDictation}><MicIcon size={20} /></button>}
            {canDeliver && hasDraft && !dictating && (queueOnly ? <span className="chat-tray-chip chat-message-delivery" title={provider === "antigravity" ? "Los mensajes en cola se entregan con sus adjuntos al terminar la respuesta" : "El agente consulta tus mensajes en cola cuando llega a un punto adecuado"}>En cola</span> : <Select className="chat-tray-chip chat-tray-select chat-message-delivery" menuClassName="chat-glass-menu" value={sendDuringWork}
              options={deliveryOptions} align="end" onChange={setSendDuringWork}
              data-compact-label={{ now: "Ahora", queue: "En cola", auto: "Auto", after: "Después" }[sendDuringWork]}
              aria-label={`Entrega del mensaje · ${sendLabel}`} />)}
            {running && !dictation.active && !dictation.starting && !hasDraft
              ? <button type="button" className="chat-send stop tip" aria-label="Detener" data-tip="Detener (Esc)" onClick={stopResponse}><StopIcon /></button>
              : <button type="submit" form={composerId} className="chat-send tip" aria-label={sendLabel} data-tip={sendLabel}
                disabled={locked || !session.queue.ready || (!dictation.active && !dictation.starting && !hasDraft) || preparing > 0 || (!!editing && running)}>
                  {submittingEdit || queueSaving || dictation.finishing ? <span className="chat-spinner" /> : <ArrowUpIcon />}</button>}
          </>}
        </div>
      </div>
     </div>
    </div>
    </div>
    {/* Equipo, uso, tareas y Git: un solo panel con pestañas. Contraído, queda un riel de iconos. */}
    <div className={`chat-side${activeSide ? " is-open" : ""}`} hidden={!!header} data-side={activeSide ?? undefined}
      onKeyDown={event => {
        if (event.key !== "Escape" || event.defaultPrevented || !activeSide) return;
        event.preventDefault();
        if (peersOpen && peerHelp) { setPeerHelp(false); peerHelpButton.current?.focus(); return; }
        closeSide(sideToggle(activeSide));
      }}>
      {header ? createPortal(<div className="chat-side">{sideTabs}</div>, header) : sideTabs}
      {props.toolbar && <div id={`team-${sessionId}`} className="chat-side-team" hidden={activeSide !== "team"}>{props.toolbar}</div>}
      {usageOpen && <AccountSummary id={`usage-${sessionId}`} profiles={settings.profiles} />}
      {tasksOpen && <TaskPanel panelId={`tasks-${sessionId}`} tasks={tasks} author={props.taskAuthor ?? props.profileName ?? agent.name} paused={props.tasksPaused}
        onReveal={revealTask} />}
      {peersOpen && coordination && <PeerSessions panelId={`peers-${sessionId}`} board={coordination.board} session={coordination.session}
        project={coordination.project} helpId={`peer-help-${sessionId}`} showHelp={peerHelp}
        closeHelp={() => { setPeerHelp(false); peerHelpButton.current?.focus(); }} />}
      {memoryOpen && <MemoryPanel panelId={`memory-${sessionId}`} project={cwd} onClose={() => closeSide(memoryToggle)} />}
      {activeSide === "lab" && <Suspense fallback={<span role="status">Abriendo panel…</span>}>
        <BrowserLab key={sessionId} session={sessionId} projectId={props.projectId} provider={provider} visible={visible} />
      </Suspense>}
      {gitAvailable && <GitPanel key={cwd} panelId={`git-${sessionId}`} cwd={cwd} branch={branch} busy={running || submittingEdit} open={gitOpen} visible={visible && gitOpen}
        pullRequests={pullRequests} projectRoot={props.projectRoot} projectWorktrees={props.projectWorktrees}
        onBranch={setBranch} onMessage={relayMessage} onClose={closeGit} />}
    </div>
    </div>
  </div></ImageContext.Provider>;
}

/** Cómo se ve este chat desde fuera (otras sesiones, el navegador): perfil y título. */
const chatLabel = (input: ChatViewProps): string =>
  [input.profileName ?? (input.provider === "claude" ? "Claude Code" : input.provider === "codex" ? "Codex" : input.provider === "antigravity" ? "Antigravity" : "Trex CLI"), input.sessionTitle].filter(Boolean).join(" · ");

/** Panel de un chat normal, coordinado con las demás sesiones del proyecto. */
function CoordinatedPanel({ session, ...props }: ChatViewProps & { session: ChatSession; historyReadOnly?: boolean }) {
  const coordination = useCoordination(session, { id: props.queueId ?? props.sessionId, project: props.cwd, label: chatLabel(props), autoReply: true });
  return <>
    <ChatPanel {...props} session={session} coordination={coordination} deferView />
    {!props.workflow && <PeerReply key={coordination.session} coordination={coordination} parent={session} options={props} />}
  </>;
}

/** El proceso arranca al mostrarse la pestaña o cuando trex lo despierta (`awake`) para entregarle algo. */
type SessionProps = ChatViewProps & { awake: boolean };
const started = (props: SessionProps): SessionProps => props.awake && !props.visible ? { ...props, visible: true } : props;

function ClaudeChat(props: SessionProps) {
  return <CoordinatedPanel {...props} session={useClaudeChat(started(props))} />;
}

function CodexChat(props: SessionProps) {
  return <CoordinatedPanel {...props} session={useCodexChat(started(props))} />;
}

/** Vive en el servidor de este equipo: sigue si se cierra trex. */
function ServerChatView(props: SessionProps) {
  const session = useServerChat(started(props), props.provider);
  return <CoordinatedPanel {...props} historyReadOnly={props.provider === "trex" || props.provider === "antigravity"} session={session} />;
}

function ChatView(input: ChatViewProps) {
  const desktopEnabled = useRef(input.settings.desktopEnabled).current;
  const desktopFast = useRef(input.settings.desktopFast === true).current;
  const desktopAssist = useRef(input.settings.desktopAssist === true).current;
  // Experimental; en equipos y salas cada agente reserva las ventanas en las que actúa.
  const a11yEnabled = useRef(input.settings.a11yEnabled === true).current;
  const [awake, setAwake] = useState(false);
  const wake = useCallback(() => setAwake(true), []);
  // Una pestaña normal: recibe respuestas y encargos de otros proyectos, así que puede pedirlos.
  const imageServer = input.provider !== "codex" && !input.planningOnly && !input.peerReply && imagesAllowed(input.settings, input.provider)
    ? () => imageBridge(input.sessionId).catch(reason => { input.onMessage("No se conectaron las imágenes. " + formatError(reason)); return null; })
    : undefined;
  const props = { ...input, imageServer, chatLabel: chatLabel(input), desktopEnabled, desktopFast, desktopAssist, a11yEnabled, integrations: input.settings.integrations, autoCompact: input.settings.autoCompact,
    awake, onWake: wake, projectRequests: true, worktreeRoot: input.settings.worktreeRoot, general: isGeneral(input.projectId) };
  // Se elige al abrirlo: cambiar el ajuste no mueve de sitio una conversación en marcha.
  const server = useRef(serverOn()).current;
  if (server) return <ServerChatView {...props} />;
  return props.provider === "antigravity" ? <AntigravityChat {...props} /> : props.provider === "trex" ? <TrexChat {...props} /> : props.provider === "codex" ? <CodexChat {...props} /> : <ClaudeChat {...props} />;
}

function TrexChat(props: SessionProps) {
  return <CoordinatedPanel {...props} historyReadOnly session={useTrexChat(started(props))} />;
}
function AntigravityChat(props: SessionProps) {
  return <CoordinatedPanel {...props} historyReadOnly session={useAntigravityChat(started(props))} />;
}

export default memo(ChatView);
