import ChromeBridgeSettings from "./ChromeBridgeSettings";
import IntegrationSettings, { ApplicationSettings } from "./IntegrationSettings";
import ImageSettings from "./ImageSettings";
import RemoteSettings from "./RemoteSettings";
import VoiceSettings from "./VoiceSettings";
/** Ajustes por tema, con cambios en borrador y opciones técnicas desplegables. */
import { cloneElement, isValidElement, useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type KeyboardEvent, type ReactNode, type RefObject } from "react";
import { DEFAULT_FONT_FAMILY, clamp } from "../api";
import { onServerStatus, serverStatus, type ServerStatus } from "../engine";
import AccentPicker from "./AccentPicker";
import { APPEARANCE_OPTIONS, applyTheme, normalizeAppearance, type Appearance } from "../theme";
import { getInterfaceZoom, INTERFACE_ZOOM_LEVELS, onInterfaceZoomChange, setInterfaceZoom } from "../interfaceZoom";
import type { AppInfo, ClaudeInfo, Settings } from "../types";
import { useDialog } from "./DialogProvider";
import { open as openFolderDialog } from "@tauri-apps/plugin-dialog";
import { addLauncherRoot, MAX_LAUNCHER_ROOTS, type ProjectLauncherSettings } from "../projectLauncher";
import { shortcutLabel } from "../shortcuts";
import { CheckIcon, ChevronIcon, CloseIcon, CopyIcon, FolderIcon, TrashIcon, SettingsIcon, GridIcon, PhoneIcon, GlobeIcon, InfoIcon, KeyboardIcon, MicIcon, MinusIcon, MoonIcon, PlusIcon, ProfilesIcon, SunIcon, SystemIcon, TerminalIcon } from "./Icons";
import Select from "./Select";
import LauncherProfiles from "./LauncherProfiles";
import AutoCompactSettings from "./AutoCompactSettings";
import CursorSettings from "./CursorSettings";
import WorkspaceAppearance from "./WorkspaceAppearance";
import { ChatGreetingPicker } from "./chat/ChatGreeting";
import { applyDesign, normalizeDesign } from "../visualDesign";
import { syncWindowMaterial } from "../windowMaterial";
import { profilesError } from "../profiles";
import { parseShortcut } from "../paste";
import { bindingError, matchesShortcut } from "../shortcuts";
import ShortcutSettings from "./ShortcutSettings";
import NotificationsSettings from "./NotificationsSettings";
import MemorySettings from "./MemorySettings";
import SkillSettings from "./SkillSettings";
import AgentIcon from "./AgentIcon";
import BrandMark from "./BrandMark";
import SettingInfo from "./SettingInfo";
import type { CliUpdates } from "../hooks/useCliUpdates";
import type { CliId } from "../cliUpdates";
import SettingsSearch, { useSettingTarget } from "./SettingsSearch";
import { ABOUT, GROUPS, SECTIONS, SECTION_NAMES, groupOf, type SectionId, type SettingResult } from "../settingsNavigation";
import TonePicker from "./TonePicker";
import "./SettingsPanel.css";
import { formatClock } from "../timeFormat";
import { IS_WINDOWS } from "../platform";

type Props = {
  entering: boolean;
  leaving: boolean;
  surfaceRef?: RefObject<HTMLDivElement | null>;
  settings: Settings;
  cwd?: string;
  appInfo: AppInfo | null;
  claudeInfo: ClaudeInfo | null;
  codexInfo: ClaudeInfo | null;
  initialSection?: "appearance" | "profiles";
  onSave: (settings: Settings) => void;
  onClose: () => void;
  onRedetect: () => void;
  cliUpdates: CliUpdates;
  onUpdateCli: (id: CliId) => void;
};

const icons: Partial<Record<SectionId, ReactNode>> = {
  appearance: <SettingsIcon />, terminal: <TerminalIcon />, shortcuts: <KeyboardIcon />, profiles: <ProfilesIcon />,
  projects: <FolderIcon />, voice: <MicIcon />, integrations: <SystemIcon />, browser: <GlobeIcon />,
  apps: <GridIcon />, remote: <PhoneIcon />, about: <InfoIcon />,
};

export default function SettingsPanel({ entering, leaving, surfaceRef, settings, cwd, appInfo, claudeInfo, codexInfo, initialSection = "appearance", onSave, onClose, onRedetect, cliUpdates, onUpdateCli }: Props) {
  const interfaceZoom = useSyncExternalStore(onInterfaceZoomChange, getInterfaceZoom);
  const server = useSyncExternalStore(onServerStatus, serverStatus);
  const dialog = useDialog();
  const id = useId();
  const [draft, setDraft] = useState<Settings>(settings);
  const draftRef = useRef(draft);
  draftRef.current = draft;
  const [section, setSection] = useState<SectionId>(initialSection);
  const searchRef = useRef<HTMLInputElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const [result, setResult] = useState<SettingResult | null>(null);
  const [terminalAdvanced, setTerminalAdvanced] = useState(false);
  const [scrollbackText, setScrollbackText] = useState(String(settings.scrollback));
  const [copied, setCopied] = useState(false);
  const [profileBusy, setProfileBusy] = useState(false);
  const profileBusyRef = useRef(false);
  const changeProfileBusy = (busy: boolean): void => { profileBusyRef.current = busy; setProfileBusy(busy); };
  const [compact, setCompact] = useState(() => window.matchMedia("(max-width: 760px), (max-height: 520px)").matches);
  const modalRef = useRef<HTMLDivElement>(null);
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const historyRef = useRef<HTMLInputElement>(null);
  const copyTimer = useRef<number | undefined>(undefined);
  const closePending = useRef(false);
  const savedThemeRef = useRef(settings);
  savedThemeRef.current = settings;

  useEffect(() => {
    const media = window.matchMedia("(max-width: 760px), (max-height: 520px)");
    const update = (): void => setCompact(media.matches);
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, []);

  useLayoutEffect(() => {
    if (leaving) return;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    closeButtonRef.current?.focus({ preventScroll: true });
    return () => {
      if (previous?.isConnected && !previous.closest("[inert]") && previous.getClientRects().length) previous.focus({ preventScroll: true });
      else document.querySelector<HTMLButtonElement>(".sidebar:not(.collapsed) .sidebar-collapse, .sidebar.peek .sidebar-collapse, .sidebar-reopen:not([hidden])")?.focus({ preventScroll: true });
    };
  }, [leaving]);

  useEffect(() => { applyTheme(draft.appearance, draft.theme, draft.colorScheme, { hue: draft.surfaceHue, tint: draft.surfaceTint }); }, [draft.appearance, draft.theme, draft.colorScheme, draft.surfaceHue, draft.surfaceTint]);
  useEffect(() => { applyDesign(draft); }, [draft.terminalRadius, draft.terminalMargin, draft.terminalBorder, draft.autoHideScrollbars, draft.motion, draft.glass, draft.materialTint]);
  useEffect(() => { syncWindowMaterial(draft.glass, draft.windowBackdrop); }, [draft.glass, draft.windowBackdrop]);
  useEffect(() => () => {
    const saved = savedThemeRef.current;
    applyTheme(saved.appearance, saved.theme, saved.colorScheme, { hue: saved.surfaceHue, tint: saved.surfaceTint });
    applyDesign(saved);
    syncWindowMaterial(saved.glass, saved.windowBackdrop);
    window.clearTimeout(copyTimer.current);
  }, []);

  const scrollback = Number(scrollbackText);
  const validHistory = scrollbackText.trim() !== "" && Number.isInteger(scrollback) && scrollback >= 200 && scrollback <= 200000;
  const profileError = profilesError(draft.profiles);
  const shortcutError = bindingError(draft.shortcuts,draft.pasteShortcut);
  const dirty = useMemo(() => JSON.stringify(draft) !== JSON.stringify(settings) || scrollback !== settings.scrollback,
    [draft, settings, scrollback]);
  const patch = (partial: Partial<Settings>): void => setDraft(previous => ({ ...previous, ...partial }));
  const patchLauncher = (partial: Partial<ProjectLauncherSettings>): void =>
    setDraft(previous => ({ ...previous, projectLauncher: { ...previous.projectLauncher, ...partial } }));
  const [rootNotice, setRootNotice] = useState("");
  const [worktreeNotice, setWorktreeNotice] = useState("");
  const chooseWorktreeRoot = async (): Promise<void> => {
    setWorktreeNotice("");
    try {
      const folder = await openFolderDialog({ directory: true, multiple: false, title: "Carpeta para worktrees de Trex" });
      if (typeof folder === "string" && folder) patch({ worktreeRoot: folder });
    } catch { setWorktreeNotice("No se pudo abrir el selector de carpetas."); }
  };
  const addRoot = async (): Promise<void> => {
    setRootNotice("");
    let folder: string | string[] | null = null;
    try { folder = await openFolderDialog({ directory: true, multiple: false, title: "Carpeta donde guardas tus proyectos" }); }
    catch { setRootNotice("No se pudo abrir el selector de carpetas. Vuelve a intentarlo."); return; }
    if (typeof folder !== "string" || !folder) return;
    // El selector es modal: el borrador no cambia mientras está abierto.
    const next = addLauncherRoot(draftRef.current.projectLauncher, folder);
    if (next) patchLauncher({ roots: next.roots });
    else setRootNotice(draftRef.current.projectLauncher.roots.length >= MAX_LAUNCHER_ROOTS
      ? `Caben ${MAX_LAUNCHER_ROOTS} carpetas como máximo.` : "Esa carpeta ya está en la lista.");
  };
  const shellOptions = appInfo?.shellOptions.length ? appInfo.shellOptions : [{ id: "default", label: "Shell del sistema", available: true, program: "" }];

  useLayoutEffect(() => {
    if (contentRef.current) contentRef.current.scrollTop = 0;
    setResult(current => current?.page === section ? current : null);
  }, [section]);
  useSettingTarget(contentRef, result?.page === section ? result : null);

  const selectResult = (entry: SettingResult) => {
    if (entry.target === "font" || entry.target === "history") setTerminalAdvanced(true);
    setSection(entry.page);
    setResult({ ...entry });
  };

  const requestClose = useCallback((trigger: HTMLElement | null = closeButtonRef.current) => {
    if (leaving || closePending.current || profileBusyRef.current) return;
    if (!dirty) { onClose(); return; }
    closePending.current = true;
    void dialog.confirm({
      trigger,
      title: "¿Descartar los cambios?",
      message: "Tus ajustes todavía no se han guardado.",
      detail: "Si sales, se recupera la configuración anterior.",
      confirmLabel: "Descartar",
      cancelLabel: "Seguir editando",
      tone: "danger",
    }).then(ok => { if (ok) onClose(); }).finally(() => { closePending.current = false; });
  }, [dialog, dirty, leaving, onClose]);

  useEffect(() => {
    if (leaving) return;
    const onKey = (event: globalThis.KeyboardEvent): void => {
      if (event.defaultPrevented || event.isComposing || document.querySelector('[role="alertdialog"]')) return;
      if (matchesShortcut(event, "Ctrl+K") && !(event.target instanceof Element && event.target.closest("[data-shortcut-recorder]"))) {
        event.preventDefault();
        searchRef.current?.focus();
        searchRef.current?.select();
      } else if (event.key === "Escape") {
        event.preventDefault();
        requestClose();
      }
    };
    window.addEventListener("keydown", onKey);
    const onCloseRequest = (): void => requestClose();
    window.addEventListener("trex:settings-close", onCloseRequest);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("trex:settings-close", onCloseRequest);
    };
  }, [requestClose, leaving]);

  const save = (): void => {
    if (profileBusyRef.current || !dirty || !validHistory || profileError || shortcutError) return;
    onSave({ ...draft,
      profiles: draft.profiles.map(profile => ({ ...profile, name: profile.name.trim(), command: profile.command.trim(), args: profile.args.trim(), configDir: profile.configDir.trim() })),
      claudeCommand: draft.claudeCommand.trim() || "claude",
      claudeArgs: draft.claudeArgs.trim(),
      fontSize: clamp(Math.round(draft.fontSize), 10, 24),
      scrollback,
      shell: draft.shell || "default",
      launchMode: draft.launchMode === "inject" ? "inject" : "arg",
      appearance: normalizeAppearance(draft.appearance),
      ...normalizeDesign(draft),
      pasteShortcut: parseShortcut(draft.pasteShortcut)!,
    });
  };

  const trapFocus = (event: KeyboardEvent<HTMLDivElement>): void => {
    if (event.key !== "Tab") return;
    const items = Array.from(modalRef.current?.querySelectorAll<HTMLElement>('button:not(:disabled):not([tabindex="-1"]), input:not(:disabled), select:not(:disabled), summary, [tabindex="0"]') ?? [])
      .filter(item => !item.closest("[inert]") && item.getClientRects().length > 0);
    const first = items[0], last = items[items.length - 1];
    if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
    else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
  };

  const navigate = (event: KeyboardEvent<HTMLButtonElement>, index: number): void => {
    let next: number;
    if (["ArrowDown", "ArrowRight"].includes(event.key)) next = (index + 1) % GROUPS.length;
    else if (["ArrowUp", "ArrowLeft"].includes(event.key)) next = (index - 1 + GROUPS.length) % GROUPS.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = GROUPS.length - 1;
    else return;
    event.preventDefault();
    setSection(GROUPS[next].pages[0]);
    document.getElementById(`${id}-tab-${GROUPS[next].pages[0]}`)?.focus();
  };
  const group = groupOf(section);

  const switchTab = (page: SectionId) => {
    setSection(page);
    requestAnimationFrame(() => {
      const active = ".settings-page:not([hidden]) .settings-subtabs [aria-pressed=true]";
      contentRef.current?.querySelector<HTMLButtonElement>(active)?.focus({ preventScroll: true });
    });
  };

  // Mantener una sola instancia de voz mientras cambiamos sus pestañas conserva el
  // progreso de las descargas y evita duplicar las suscripciones de Tauri.
  const voicePage = group.pages[0] === "voice" ? section : "voice";
  const panels = SECTIONS.filter(item => item.group.pages[0] !== "voice" || item.id === voicePage);

  const reviewHistory = (): void => {
    setSection("terminal");
    setTerminalAdvanced(true);
    requestAnimationFrame(() => historyRef.current?.focus());
  };

  const copyPath = (): void => {
    if (!appInfo?.configPath) return;
    void navigator.clipboard.writeText(appInfo.configPath).then(() => {
      setCopied(true);
      window.clearTimeout(copyTimer.current);
      copyTimer.current = window.setTimeout(() => setCopied(false), 1800);
    }).catch(() => setCopied(false));
  };


  return (
    <div ref={surfaceRef} className={`modal-backdrop settings-backdrop${entering ? " entering" : ""}${leaving ? " leaving" : ""}`}
      inert={leaving} aria-hidden={leaving || undefined}
      onMouseDown={event => { if (event.target === event.currentTarget) requestClose(); }}>
      <div ref={modalRef} data-motion-surface className="modal settings-modal" role="dialog" aria-modal="true" aria-labelledby={`${id}-title`} onKeyDown={trapFocus}>
        <button ref={closeButtonRef} type="button" className="icon-btn settings-close" disabled={profileBusy} aria-label="Cerrar ajustes" title="Cerrar (Esc)" onClick={event => requestClose(event.currentTarget)}><CloseIcon size={18} /></button>

        <div className="settings-layout">
          <div className="settings-sidebar">
            <div className="settings-sidebar-heading"><SettingsIcon size={21} /><h2 id={`${id}-title`}>Ajustes</h2></div>
            <SettingsSearch inputRef={searchRef} onPick={selectResult} />
            {compact ? <Select className="settings-section-select" aria-label="Sección de ajustes" align="start" value={group.pages[0]}
              options={[...GROUPS, ABOUT].map((item, index) => ({
                value: item.pages[0], label: item.label, icon: icons[item.pages[0]],
                group: item.category !== GROUPS[index - 1]?.category ? item.category : undefined,
              }))}
              onChange={value => setSection(([...GROUPS, ABOUT].find(item => item.pages[0] === value) ?? GROUPS[0]).pages[0])} />
            : <nav className="settings-nav" role="tablist" aria-label="Secciones de ajustes" aria-orientation="vertical">
              {GROUPS.map((item, index) => {
                const primary = item.pages[0];
                return <div role="presentation" key={primary}>
                  {item.category !== GROUPS[index - 1]?.category && <div className="settings-category">{item.category}</div>}
                  <button type="button" role="tab" id={`${id}-tab-${primary}`} aria-selected={group === item}
                    aria-controls={`${id}-panel-${group === item ? section : primary}`} tabIndex={group === item || (group === ABOUT && index === 0) ? 0 : -1}
                    className={`settings-nav-item${group === item ? " active" : ""}`}
                    onClick={() => { if (group !== item) setSection(primary); }} onKeyDown={event => navigate(event, index)}>
                    <span aria-hidden="true">{icons[primary]}</span>{item.label}
                  </button>
                </div>;
              })}
            </nav>}
            {!compact && <button type="button" aria-label="Acerca de trex" className={`settings-sidebar-version${section === "about" ? " active" : ""}`} onClick={() => setSection("about")}>
              <InfoIcon size={16} />Acerca de trex <span>{appInfo?.version}</span>
            </button>}
          </div>

          <div className="settings-content" ref={contentRef}>
            {panels.map(item => <section
              key={item.group.pages[0] === "voice" ? "voice" : item.id} hidden={section !== item.id}
              className={`settings-page settings-page-${item.id}${item.id === "terminal" || item.id === "cursor" ? " settings-terminal-page" : ""}`}
              role="tabpanel" tabIndex={0} id={`${id}-panel-${item.id}`} aria-label={item.group.pages.length > 1 ? `${item.group.label}, ${item.label}` : item.label}>
              <div className="settings-page-heading">
                {item.group.category === "Conexiones" && <span className="settings-crumb"><GlobeIcon size={15} />Conexiones</span>}
                <h3>{item.group.label}</h3>
                {item.group.pages.length > 1 && <div className="settings-subtabs" role="group" aria-label={`Páginas de ${item.group.label}`}>
                  {item.group.pages.map(page => <button key={page} type="button" aria-pressed={page === item.id}
                    onClick={() => switchTab(page)}>
                    {SECTION_NAMES[page]}</button>)}
                </div>}
              </div>

              {item.id === "appearance" && <>
                <div className="settings-surface">
                  <div className="settings-block setting-inline" data-setting="theme">
                    <h4 id={`${id}-theme`}>Tema</h4>
                    <AppearanceControl value={normalizeAppearance(draft.appearance)} labelledBy={`${id}-theme`} onChange={appearance => patch({ appearance })} />
                  </div>
                  <div className="settings-block setting-inline" data-setting="accent">
                    <h4 id={`${id}-accent`}>Color de acento<SettingInfo text="Colorea la bienvenida del chat, los controles y el cursor del terminal. Si se confunde con el fondo, trex lo aclara u oscurece lo justo para que se lea." /></h4>
                    <AccentPicker value={draft.theme} labelledBy={`${id}-accent`} onChange={theme => patch({ theme })} />
                  </div>
                  <TonePicker settings={draft} onChange={patch} />
                </div>
                <h4 className="settings-section-heading">Interfaz</h4>
                <div className="settings-surface">
                  <ChatGreetingPicker value={draft.chatWelcome} onChange={chatWelcome => patch({ chatWelcome })} />
                  <div className="settings-block">
                    <SettingField target="zoom" label="Zoom de la interfaz" info="También puedes usar Ctrl + rueda del ratón.">
                      <Select aria-label="Zoom de la interfaz" value={String(interfaceZoom)} onChange={value => setInterfaceZoom(Number(value))}
                        options={INTERFACE_ZOOM_LEVELS.map(level => ({ value: String(level), label: `${level} %` }))} />
                    </SettingField>
                  </div>
                  <div className="settings-block">
                    <SettingField target="clock" label="Formato de hora">
                      <Select aria-label="Formato de hora" value={draft.timeFormat} onChange={value => patch({ timeFormat: value === "12h" ? "12h" : "24h" })}
                        options={[{ value: "24h", label: "24 horas · 17:40" }, { value: "12h", label: "12 horas · 05:40 p. m." }]} />
                    </SettingField>
                  </div>
                  <div className="settings-block" data-setting="scrollbars">
                    <SettingToggle label="Ocultar barras de desplazamiento automáticamente"
                      info="Aparecen al desplazarte o acercar el puntero al borde. Se ocultan tras 1,5 segundos de inactividad."
                      checked={draft.autoHideScrollbars} onChange={autoHideScrollbars => patch({ autoHideScrollbars })} />
                  </div>
                </div>
              </>}

              {(item.id === "window" || item.id === "palette") && <WorkspaceAppearance page={item.id} settings={draft} onChange={patch} />}

              {item.id === "terminal" && <>
                <div className="settings-terminal-preview" aria-label="Vista previa del terminal" style={{ fontSize: draft.fontSize, fontFamily: draft.fontFamily.trim() || DEFAULT_FONT_FAMILY }}>
                  <span><span className="settings-prompt">❯</span> Tu próximo proyecto empieza aquí.</span>
                  <span className="settings-preview-muted">Un espacio para crear, a tu ritmo.</span>
                </div>
                <div className="settings-surface">
                  <SettingField target="size" label="Tamaño del texto" labelId={`${id}-font-size`}>
                    <div className="settings-stepper" role="group" aria-labelledby={`${id}-font-size`}>
                      <button type="button" aria-label="Reducir tamaño del texto" disabled={draft.fontSize <= 10} onClick={() => patch({ fontSize: Math.max(10, draft.fontSize - 1) })}><MinusIcon size={14} /></button>
                      <output aria-live="polite">{draft.fontSize}<span>px</span></output>
                      <button type="button" aria-label="Aumentar tamaño del texto" disabled={draft.fontSize >= 24} onClick={() => patch({ fontSize: Math.min(24, draft.fontSize + 1) })}><PlusIcon size={14} /></button>
                    </div>
                  </SettingField>
                  <SettingField target="shell" label="Shell" controlId={`${id}-shell`}>
                    <Select id={`${id}-shell`} value={draft.shell} onChange={shell => patch({ shell })} options={[
                    ...(!shellOptions.some(option => option.id === draft.shell) ? [{ value: draft.shell, label: `${draft.shell} (actual)` }] : []),
                    ...shellOptions.map(option => ({ value: option.id, label: option.label, disabled: !option.available, description: option.available ? undefined : "No disponible" })),
                  ]} />
                  </SettingField>
                  <Advanced title="Avanzado" open={terminalAdvanced} onToggle={() => setTerminalAdvanced(previous => !previous)}>
                    <SettingField target="font" label="Fuente" hint="vacío: la de trex" controlId={`${id}-font-family`} stacked>
                      <input id={`${id}-font-family`} className="input settings-mono" value={draft.fontFamily} spellCheck={false} placeholder="Fuente predeterminada de trex" onChange={event => patch({ fontFamily: event.currentTarget.value })} />
                    </SettingField>
                    <SettingField target="history" label="Historial" hint="líneas, de 200 a 200.000" controlId={`${id}-history`} stacked>
                      <input ref={historyRef} id={`${id}-history`} className="input" type="number" min={200} max={200000} step={1} value={scrollbackText}
                        aria-invalid={!validHistory} aria-describedby={`${id}-history-hint`}
                        onChange={event => { const text = event.currentTarget.value; setScrollbackText(text); if (text.trim()) patch({ scrollback: Number(text) }); }} />
                    </SettingField>
                  </Advanced>
                </div>
                <h4 className="settings-section-heading">Portapapeles</h4>
                <div className="settings-toggles settings-surface" data-setting="clipboard">
                  <SettingToggle label="Copiar al seleccionar" checked={draft.copyOnSelect} onChange={copyOnSelect => patch({ copyOnSelect })} />
                  <SettingToggle label="Revisar capturas antes de pegarlas" checked={draft.imagePastePreview} onChange={imagePastePreview => patch({ imagePastePreview })} />
                </div>
              </>}

              {item.id === "cursor" && <CursorSettings settings={draft} onChange={patch} />}

              {item.id === "profiles" && <LauncherProfiles profiles={draft.profiles} defaultProfileId={draft.defaultProfileId}
                appInfo={appInfo} claudeInfo={claudeInfo} codexInfo={codexInfo} onRedetect={onRedetect}
                onBusyChange={changeProfileBusy}
                onChange={(profiles, defaultProfileId) => patch({ profiles, defaultProfileId })} />}
              {item.id === "messages" && <div className="settings-toggles settings-surface">
                <SettingToggle label="Entrega automática" checked={draft.autoDeliverMessages}
                  hint="El agente recibe tus indicaciones mientras trabaja. Elige «Después» para reservar un mensaje o desactiva esta opción para usar la cola de forma habitual."
                  onChange={autoDeliverMessages => patch({ autoDeliverMessages })} />
              </div>}
              {item.id === "summary" && <AutoCompactSettings value={draft.autoCompact} onChange={autoCompact => patch({ autoCompact })} />}
              {item.id === "memory" && section === "memory" && <MemorySettings />}
              {item.id === "skills" && section === "skills" && <SkillSettings key={cwd} project={cwd ?? ""} />}

              {item.id === "browser" && section === "browser" && <div className="browser-settings"><ChromeBridgeSettings /></div>}
              {item.id === "integrations" && section === "integrations" && <IntegrationSettings
                desktopEnabled={draft.desktopEnabled}
                onDesktopChange={desktopEnabled => patch({ desktopEnabled })}
                desktopFast={draft.desktopFast}
                onDesktopFastChange={desktopFast => patch({ desktopFast })}
                desktopAssist={draft.desktopAssist}
                onDesktopAssistChange={desktopAssist => patch({ desktopAssist })}
                desktopLive={draft.desktopLive}
                onDesktopLiveChange={desktopLive => patch({ desktopLive })}
                a11yEnabled={draft.a11yEnabled}
                a11yFast={draft.a11yFast}
                onA11yFastChange={a11yFast => patch({ a11yFast })}
                onA11yChange={a11yEnabled => patch({ a11yEnabled })}
                a11yKeyboard={draft.a11yKeyboard}
                onA11yKeyboardChange={a11yKeyboard => patch({ a11yKeyboard })}
                a11yWindowCapture={draft.a11yWindowCapture}
                onA11yWindowCaptureChange={a11yWindowCapture => patch({ a11yWindowCapture })}
              />}

              {item.id === "apps" && section === "apps" && <>
                <ImageSettings settings={draft} onChange={imageGeneration => patch({ imageGeneration })} />
                <ApplicationSettings cwd={cwd} integrations={draft.integrations} onIntegrationsChange={integrations => patch({ integrations })} />
              </>}
              {item.id === "remote" && section === "remote" && <RemoteSettings />}
              {section === item.id && (item.id === "voice" || item.id === "audio" || item.id === "orb") && <VoiceSettings page={item.id} />}
              {item.id === "shortcuts" && <ShortcutSettings settings={draft} onChange={patch} />}
              {item.id === "notifications" && <NotificationsSettings settings={draft} onChange={patch} />}

              {item.id === "projects" && <>
                <div className="settings-block settings-surface" data-setting="general">
                  <h4>Espacio General</h4>
                  <div className="settings-toggles">
                    <SettingToggle label="Mostrar General en la barra lateral" info={`Un sitio para los chats que no son de ningún proyecto, como limpiar el equipo. Tiene su propia carpeta e historial y usa los permisos de tu perfil. Si lo ocultas, sus chats se conservan y ${shortcutLabel(draft.shortcuts.newGeneralChat)} sigue abriendo uno nuevo.`}
                      checked={draft.showGeneral} onChange={showGeneral => patch({ showGeneral })} />
                  </div>
                </div>
                <div className="settings-block settings-surface" data-setting="folders">
                  <div className="settings-block-head">
                    <h4>Carpetas de proyectos<SettingInfo text="Cada subcarpeta de estas carpetas aparece en el lanzador como un proyecto. Al abrirla con un agente se añade sola a trex." /></h4>
                    <button type="button" className="btn btn-small" disabled={draft.projectLauncher.roots.length >= MAX_LAUNCHER_ROOTS} onClick={() => void addRoot()}>
                      <PlusIcon size={14} />Añadir carpeta</button>
                  </div>
                  {draft.projectLauncher.roots.length > 0
                    ? <ul className="launcher-roots" aria-label="Carpetas de proyectos">
                      {draft.projectLauncher.roots.map(root => <li key={root}><FolderIcon size={15} /><span title={root}>{root}</span>
                        <button type="button" className="icon-btn" aria-label={`Quitar ${root}`} title="Quitar"
                          onClick={() => { setRootNotice(""); patchLauncher({ roots: draft.projectLauncher.roots.filter(item => item !== root) }); }}><TrashIcon size={14} /></button></li>)}
                    </ul>
                    : <p className="settings-hint">Añade la carpeta que contiene tus repositorios.</p>}
                  {rootNotice && <p className="settings-hint" role="status">{rootNotice}</p>}
                </div>
                <div className="settings-block settings-surface" data-setting="launcher">
                  <h4>Lanzador</h4>
                  <SettingField label="Abrir con" hint="en el lanzador, Tab cambia de agente" controlId={`${id}-launcher-profile`}>
                    <Select id={`${id}-launcher-profile`} value={draft.projectLauncher.profileId && draft.profiles.some(profile => profile.id === draft.projectLauncher.profileId) ? draft.projectLauncher.profileId : ""}
                      onChange={profileId => patchLauncher({ profileId })} options={[
                        { value: "", label: "Predeterminado", description: `Ahora ${draft.profiles.find(profile => profile.id === draft.defaultProfileId)?.name ?? "ninguno"}; sigue al perfil predeterminado si lo cambias`,
                          icon: <AgentIcon kind={draft.profiles.find(profile => profile.id === draft.defaultProfileId)?.provider ?? "claude"} size={15} /> },
                        ...draft.profiles.map(profile => ({ value: profile.id, label: profile.name, icon: <AgentIcon kind={profile.provider} size={15} /> })),
                      ]} />
                  </SettingField>
                  <SettingField label="Atajo" hint={draft.shortcuts.openProject === "Ctrl+Space" ? "en PowerShell, Ctrl+Space también abre su autocompletado" : undefined}>
                    <button type="button" className="btn btn-small btn-ghost launcher-shortcut" onClick={() => setSection("shortcuts")}>
                      <kbd>{shortcutLabel(draft.shortcuts.openProject)}</kbd>Cambiar</button>
                  </SettingField>
                  <div className="settings-toggles">
                    <SettingToggle label="Volver al chat que ya está abierto" info="Si el proyecto ya tiene un chat de ese agente, el lanzador va a él en lugar de abrir otro." checked={draft.projectLauncher.reuseChat} onChange={reuseChat => patchLauncher({ reuseChat })} />
                  </div>
                </div>
                <div className="settings-block settings-surface" data-setting="worktrees">
                  <div className="settings-block-head">
                    <h4>Espacios de trabajo Git<SettingInfo text="Trex agrupa los worktrees por repositorio y libera los espacios integrados cuando se cierra su último chat. Los cambios locales y los archivos ignorados quedan protegidos." /></h4>
                    <button type="button" className="btn btn-small" onClick={() => void chooseWorktreeRoot()}><FolderIcon size={14} />Elegir carpeta</button>
                  </div>
                  <p className="settings-hint" title={draft.worktreeRoot}>{draft.worktreeRoot || "Ubicación predeterminada · .trex-worktrees junto al repositorio"}</p>
                  {draft.worktreeRoot && <button type="button" className="btn btn-small btn-ghost" onClick={() => patch({ worktreeRoot: "" })}>Usar ubicación predeterminada</button>}
                  {worktreeNotice && <p className="settings-hint" role="status">{worktreeNotice}</p>}
                </div>
              </>}

              {item.id === "sessions" && <>
                <h4 className="settings-section-heading">Al iniciar trex</h4>
                <div className="settings-toggles settings-surface" data-setting="start">
                  <SettingToggle label="Abrir con un asistente" info="Si no hay sesiones que restaurar, abre el perfil predeterminado. Apagado, abre una terminal normal." checked={draft.autoRunClaude} onChange={autoRunClaude => patch({ autoRunClaude })} />
                  <SettingToggle label="Reabrir lo que dejaste abierto" checked={draft.restoreOnStart} onChange={restoreOnStart => patch({ restoreOnStart })} />
                </div>
                <h4 className="settings-section-heading">Al cerrar</h4>
                <div className="settings-toggles settings-surface" data-setting="exit">
                  <SettingToggle label="Preguntar antes de cerrar una sesión activa" checked={draft.confirmCloseTab} onChange={confirmCloseTab => patch({ confirmCloseTab })} />
                {IS_WINDOWS && <SettingToggle label="Al cerrar la ventana, seguir en la bandeja"
                  info="trex sigue de fondo con la ventana cerrada: los chats y agentes abiertos, el control remoto y los avisos. Vuelves con su icono junto al reloj; «Salir» en ese menú, o en «Más opciones», lo cierra del todo."
                  checked={draft.closeToTray} onChange={closeToTray => patch({ closeToTray })} />}
                  <SettingToggle label="Los chats siguen al cerrar trex" hint={serverHint(draft.localServer, server)}
                    info="Los chats de Claude y Codex pasan a un servidor de este equipo. Si cierras trex, o falla, siguen trabajando y los puedes llevar desde el móvil; al volver, los encuentras donde estén. Los que ya tienes abiertos pasan a él la próxima vez que abras trex."
                    checked={draft.localServer} onChange={localServer => patch({ localServer })} />
                </div>
              </>}

              {item.id === "about" && <>
                <div className="settings-about-brand" data-setting="version"><BrandMark size={48} /><div><strong>trex</strong></div></div>
                <dl className="settings-details">
                  <div><dt>Versión</dt><dd>{appInfo?.version ?? "No disponible"}</dd></div>
                  <div><dt>Plataforma</dt><dd>{appInfo?.platform ?? "No disponible"}</dd></div>
                </dl>
                <div className="settings-block">
                  <h4 data-setting="config">Archivo de configuración</h4>
                  <div className="settings-path-row"><code>{appInfo?.configPath ?? "Ruta no disponible"}</code>
                    <button type="button" className="icon-btn" aria-label={copied ? "Ruta copiada" : "Copiar ruta de configuración"} title={copied ? "Copiado" : "Copiar ruta"} disabled={!appInfo?.configPath} onClick={copyPath}>{copied ? <CheckIcon size={15} /> : <CopyIcon size={15} />}</button>
                  </div>
                </div>
                <div className="settings-block">
                  <div className="settings-block-head">
                    <h4 data-setting="updates">Claude Code y Codex</h4>
                    <button type="button" className="btn btn-small btn-ghost" disabled={cliUpdates.checking} onClick={() => void cliUpdates.check()}>
                      {cliUpdates.checking ? "Buscando…" : "Buscar actualizaciones"}
                    </button>
                  </div>
                  <div className="cli-versions">
                    {[cliUpdates.status.claude, cliUpdates.status.codex].map(cli => {
                      const info = cli.id === "claude" ? claudeInfo : codexInfo;
                      return <div key={cli.id} className="cli-version">
                        <AgentIcon kind={cli.id} size={16} />
                        <div className="cli-version-text">
                          <strong>{cli.name}</strong>
                          <span>{!info ? "Comprobando…" : !info.found ? "No instalado"
                            : `Versión ${cli.installed ?? info.version ?? "desconocida"}${info.source ? ` · ${info.source}` : ""}`}</span>
                          {info?.path && <code className="settings-mono">{info.path}</code>}
                        </div>
                        {cli.available
                          ? <button type="button" className="btn btn-small btn-primary" disabled={cli.updating} onClick={() => onUpdateCli(cli.id)}>
                            {cli.updating ? "Actualizando…" : `Actualizar a ${cli.latest}`}</button>
                          : <span className="cli-version-state">{info?.found && cli.latest ? "Al día" : ""}</span>}
                      </div>;
                    })}
                  </div>
                  {cliUpdates.checkedAt && <p className="settings-hint">Comprobado a las {formatClock(cliUpdates.checkedAt, draft.timeFormat)}</p>}
                </div>
              </>}
            </section>)}
          </div>
          {(dirty || profileBusy || profileError || shortcutError || !validHistory) && <div className="settings-savebar">
            <div className="settings-savebar-inner" role="group" aria-label="Cambios pendientes">
              <div className="settings-save-status" aria-live="polite">
                {profileBusy ? "Guardando la conexión…" : profileError ? <button type="button" className="settings-error-link" onClick={() => setSection("profiles")}>{profileError}</button>
                  : shortcutError ? <button type="button" className="settings-error-link" onClick={() => setSection("shortcuts")}>{shortcutError}</button>
                  : !validHistory ? <button type="button" className="settings-error-link" onClick={reviewHistory}>Revisa el historial del terminal</button>
                  : <><span className="settings-dirty-dot" aria-hidden="true" />Cambios sin guardar</>}
              </div>
              <button type="button" className="btn settings-discard" disabled={profileBusy}
                onClick={() => { setDraft(settings); setScrollbackText(String(settings.scrollback)); }}>Descartar</button>
              <button type="button" className="btn btn-primary settings-save" disabled={profileBusy || !dirty || !validHistory || !!profileError || !!shortcutError} onClick={save}><CheckIcon size={15} />Guardar cambios</button>
            </div>
          </div>}
        </div>

      </div>
    </div>
  );
}

const APPEARANCE_ICONS: Record<Appearance, ReactNode> = { system: <SystemIcon size={15} />, light: <SunIcon size={15} />, dark: <MoonIcon size={15} /> };

function AppearanceControl({ value, labelledBy, onChange }: { value: Appearance; labelledBy: string; onChange: (value: Appearance) => void }) {
  const navigate = (event: KeyboardEvent<HTMLButtonElement>, index: number): void => {
    let next: number;
    if (["ArrowDown", "ArrowRight"].includes(event.key)) next = (index + 1) % APPEARANCE_OPTIONS.length;
    else if (["ArrowUp", "ArrowLeft"].includes(event.key)) next = (index - 1 + APPEARANCE_OPTIONS.length) % APPEARANCE_OPTIONS.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = APPEARANCE_OPTIONS.length - 1;
    else return;
    event.preventDefault();
    onChange(APPEARANCE_OPTIONS[next].id);
    event.currentTarget.parentElement?.querySelectorAll<HTMLButtonElement>('[role="radio"]')[next]?.focus();
  };
  return <div className="settings-theme-options" role="radiogroup" aria-labelledby={labelledBy}>
    {APPEARANCE_OPTIONS.map((option, index) => <button key={option.id} type="button" role="radio" aria-checked={value === option.id}
      tabIndex={value === option.id ? 0 : -1} className={`settings-theme-option${value === option.id ? " selected" : ""}`}
      onClick={() => onChange(option.id)} onKeyDown={event => navigate(event, index)}>
      <span className="settings-theme-label">{APPEARANCE_ICONS[option.id]}{option.label}</span>
    </button>)}
  </div>;
}

/** Una fila: nombre, pista de dos o tres palabras y, si hace falta explicar más, el icono de información. */
function SettingField({ target, label, hint, info, controlId, labelId, children, stacked = false }: { target?: string; label: string; hint?: string; info?: string; controlId?: string; labelId?: string; children: ReactNode; stacked?: boolean }) {
  const control = controlId && hint && isValidElement<{ "aria-describedby"?: string }>(children)
    ? cloneElement(children, { "aria-describedby": children.props["aria-describedby"] ?? `${controlId}-hint` }) : children;
  return <div data-setting={target} className={`setting-field${stacked ? " stacked" : ""}`}>
    <div className="setting-field-info"><label htmlFor={controlId} id={labelId}>{label}</label>
      {hint && <small id={controlId ? `${controlId}-hint` : undefined}>{hint}</small>}{info && <SettingInfo text={info} />}</div>
    <div className="setting-field-control">{control}</div>
  </div>;
}

/** Solo se dice lo que la persona tiene que saber: que falta poco o que no pudo ser. */
const serverHint = (wanted: boolean, server: ServerStatus): string | undefined =>
  wanted && server.state === "starting" ? "Arrancando el servidor de este equipo…" : wanted && server.state === "failed" ? server.error ?? "No está en marcha." : undefined;

function SettingToggle({ label, hint, info, checked, onChange }: { label: string; hint?: string; info?: string; checked: boolean; onChange: (checked: boolean) => void }) {
  const id = useId();
  return <label className="settings-toggle">
    <span className="setting-field-info"><span id={`${id}-label`}>{label}</span>{hint && <small id={`${id}-hint`}>{hint}</small>}{info && <SettingInfo text={info} />}</span>
    <input type="checkbox" role="switch" className="settings-switch" checked={checked} aria-labelledby={`${id}-label`} aria-describedby={hint ? `${id}-hint` : undefined} onChange={event => onChange(event.currentTarget.checked)} />
  </label>;
}

function Advanced({ title, open, onToggle, children }: { title: string; open: boolean; onToggle: () => void; children: ReactNode }) {
  const id = useId();
  return <div className="settings-advanced">
    <button type="button" className="settings-advanced-trigger" aria-expanded={open} aria-controls={id} onClick={onToggle}><ChevronIcon size={13} />{title}</button>
    <div className={`settings-advanced-content${open ? " open" : ""}`} id={id} inert={!open} aria-hidden={!open || undefined}
      onTransitionEnd={event => {
        if (open && event.target === event.currentTarget && event.propertyName === "grid-template-rows"
          && event.currentTarget.contains(document.activeElement)) {
          (document.activeElement as HTMLElement).scrollIntoView({ block: "nearest" });
        }
      }}>
      <div className="settings-advanced-clip"><div className="settings-advanced-fields">{children}</div></div>
    </div>
  </div>;
}
