import { useEffect, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  a11yRequestPermission,
  a11yStatus,
  blenderBridge,
  desktopStatus,
  formatError,
  githubConnectionStatus,
  hyperframesAdmin,
  integrationDependencies,
  type A11yStatus,
  type DesktopStatus,
  type GitHubConnectionStatus,
  type IntegrationDependencies,
} from "../api";
import { describeBridge, type BlenderBridgeStatus, type BridgeAction } from "../blenderBridge";
import { describeHyperframes, type HyperframesAction, type HyperframesStatus } from "../hyperframesStatus";
import "./BrowserSettings.css";
import "./IntegrationSettings.css";
import type { ApplicationIntegrations } from "../types";
import { BranchIcon, CheckIcon, ChevronIcon, CloseIcon, GridIcon, ImageIcon, ShieldIcon, SystemIcon } from "./Icons";
import ControlDrawing from "./ControlDrawing";
import SettingInfo from "./SettingInfo";

/** Marca de si una pieza del navegador está instalada, con el mismo set de iconos que el resto. */
function RuntimeMark({ ok }: { ok: boolean }) {
  return (
    <span className={`integration-runtime-mark ${ok ? "is-ok" : "is-missing"}`} role="img" aria-label={ok ? "instalado" : "falta"}>
      {ok ? <CheckIcon size={12} strokeWidth={2} /> : <CloseIcon size={12} strokeWidth={2} />}
    </span>
  );
}

const guides = {
  blender: "https://www.blender.org/download/",
  hyperframes: "https://hyperframes.app/docs/5-packages/cli",
  github: "https://cli.github.com/manual/",
};

function ControlOption({
  target,
  label,
  hint,
  checked,
  disabled = false,
  onChange,
}: {
  target: string;
  label: string;
  hint: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (enabled: boolean) => void;
}) {
  const scope = target.startsWith("desktop") ? "Escritorio" : "Accesibilidad";
  return (
    <label className="control-option" data-setting={target}>
      <span>
        {label}
        <SettingInfo text={hint} />
      </span>
      <input
        className="settings-switch"
        type="checkbox"
        role="switch"
        aria-label={`${scope} · ${label}`}
        disabled={disabled}
        checked={!disabled && checked}
        onChange={(event) => onChange(event.currentTarget.checked)}
      />
    </label>
  );
}

export default function IntegrationSettings({
  desktopEnabled,
  onDesktopChange,
  desktopFast,
  onDesktopFastChange,
  desktopAssist,
  onDesktopAssistChange,
  desktopLive,
  onDesktopLiveChange,
  a11yEnabled,
  onA11yChange,
  a11yFast,
  onA11yFastChange,
  a11yKeyboard,
  onA11yKeyboardChange,
  a11yWindowCapture,
  onA11yWindowCaptureChange,
}: {
  desktopEnabled: boolean;
  onDesktopChange: (enabled: boolean) => void;
  desktopFast: boolean;
  onDesktopFastChange: (enabled: boolean) => void;
  desktopAssist: boolean;
  onDesktopAssistChange: (enabled: boolean) => void;
  desktopLive: boolean;
  onDesktopLiveChange: (enabled: boolean) => void;
  a11yEnabled: boolean;
  a11yFast: boolean;
  onA11yFastChange: (enabled: boolean) => void;
  onA11yChange: (enabled: boolean) => void;
  a11yKeyboard: boolean;
  onA11yKeyboardChange: (enabled: boolean) => void;
  a11yWindowCapture: boolean;
  onA11yWindowCaptureChange: (enabled: boolean) => void;
}) {
  const [desktop, setDesktop] = useState<DesktopStatus | null>(null);
  const [desktopError, setDesktopError] = useState<string | null>(null);
  const [a11y, setA11y] = useState<A11yStatus | null>(null);
  const [a11yError, setA11yError] = useState<string | null>(null);
  const [askingPermission, setAskingPermission] = useState(false);
  useEffect(() => {
    let current = true;
    setA11y(null);
    setA11yError(null);
    void a11yStatus()
      .then((result) => {
        if (current) setA11y(result);
      })
      .catch((reason) => {
        if (current) setA11yError(formatError(reason));
      });
    return () => {
      current = false;
    };
  }, []);
  // El permiso se concede en Ajustes del Sistema: al volver a trex se comprueba solo.
  const permissionMissing = a11y?.reason === "a11yPermissionMissing";
  useEffect(() => {
    if (!permissionMissing) return;
    let current = true;
    const recheck = () =>
      void a11yStatus()
        .then((result) => {
          if (current) setA11y(result);
        })
        .catch(() => undefined);
    window.addEventListener("focus", recheck);
    return () => {
      current = false;
      window.removeEventListener("focus", recheck);
    };
  }, [permissionMissing]);
  const askPermission = async () => {
    setAskingPermission(true);
    setA11yError(null);
    try {
      await a11yRequestPermission();
    } catch (reason) {
      setA11yError(formatError(reason));
    } finally {
      setAskingPermission(false);
    }
  };
  useEffect(() => {
    let current = true;
    setDesktop(null);
    setDesktopError(null);
    void desktopStatus()
      .then((result) => {
        if (current) setDesktop(result);
      })
      .catch((reason) => {
        if (current) setDesktopError(formatError(reason));
      });
    return () => {
      current = false;
    };
  }, []);
  const engineReady = a11y?.available === true;
  const linux = a11y?.platform === "linux";
  const mac = a11y?.platform === "macos";
  const engineLabel =
    !a11y && !a11yError
      ? "Comprobando…"
      : engineReady
        ? "Motor de Trex listo"
        : permissionMissing
          ? "Falta el permiso de macOS"
          : a11yError
            ? "Revisar instalación"
            : a11y?.reason === "a11yBusUnavailable" || a11y?.reason === "sessionBusUnavailable"
              ? "Bus de accesibilidad no disponible"
              : "No disponible en este sistema";
  const canRead = desktopEnabled && desktopFast;
  const canShare = canRead && desktopAssist;
  const captures = desktopEnabled || (a11yEnabled && a11yWindowCapture && a11y?.windowCapture);

  return (
    <>
      <div className="control-panels">
        <section className="control-card desktop" aria-label="Escritorio" data-setting="desktop">
          <header>
            <div>
              <h4>Escritorio</h4>
              <p>Usa el ratón y el teclado</p>
            </div>
            <ControlDrawing />
          </header>
          <div className="control-options">
            <ControlOption
              label="Activar en chats nuevos"
              target="desktop-enable"
              checked={desktopEnabled}
              onChange={onDesktopChange}
              hint="Los agentes capturan la pantalla y manejan el ratón y el teclado. En Windows es experimental. No pueden controlar ventanas elevadas ni pantallas de seguridad. Cierra los chats abiertos para retirarles el acceso."
            />
            {desktop?.backend === "windows" && (
              <>
                <ControlOption
                  target="desktop-fast"
                  label="Modo rápido"
                  checked={desktopFast}
                  disabled={!desktopEnabled}
                  onChange={onDesktopFastChange}
                  hint="Observa los cambios mientras actúa. Las capturas intermedias se procesan en este equipo. Mantén Esc para detener la secuencia."
                />
                <ControlOption
                  target="desktop-local"
                  label="Percepción local"
                  checked={desktopAssist}
                  disabled={!canRead}
                  onChange={onDesktopAssistChange}
                  hint="Requiere el modo rápido. Windows lee texto y controles visibles. Puede usar la GPU y consultar Qwen en Ollama durante la actividad."
                />
                <ControlOption
                  target="desktop-live"
                  label="Compartir en Gemini Live"
                  checked={desktopLive}
                  disabled={!canShare}
                  onChange={onDesktopLiveChange}
                  hint="Requiere percepción local. Solo al confirmar en la llamada se envía la pantalla principal a Google, hasta una imagen por segundo. Puedes detener el envío o colgar."
                />
              </>
            )}
            {desktop && !desktop.available && (
              <p className="browser-settings-note">
                {desktop.reason === "waylandUnsupported"
                  ? "Esta sesión usa Wayland; el control necesita X11."
                  : "No hay un escritorio interactivo al que conectarse."}
              </p>
            )}
            {desktopError && (
              <p className="browser-settings-error" role="alert">
                {desktopError}
              </p>
            )}
          </div>
          <footer role="status">
            {desktop?.available && desktop.monitors.length
              ? desktop.monitors.map((monitor) => (
                  <div className="control-state" key={monitor.id}>
                    <span>
                      <SystemIcon size={16} />
                      {monitor.primary ? "Pantalla principal" : monitor.name}
                    </span>
                    <small>
                      {monitor.width} × {monitor.height} · {Math.round(monitor.scaleFactor * 100)} %
                    </small>
                  </div>
                ))
              : desktop?.available
                ? "Escritorio disponible"
                : desktopError
                  ? "Revisar instalación"
                  : desktop
                    ? "No disponible"
                    : "Comprobando…"}
          </footer>
        </section>
        <section className="control-card accessibility" aria-label="Accesibilidad" data-setting="a11y">
          <header>
            <div>
              <h4>Accesibilidad</h4>
              <p>Actúa sin mover tu ratón</p>
            </div>
            <ControlDrawing windowOnly />
          </header>
          <div className="control-options">
            <ControlOption
              target="a11y-enable"
              label="Activar en chats nuevos"
              checked={a11yEnabled}
              onChange={onA11yChange}
              hint={`Los agentes usan los controles de cada ventana. ${linux ? "En Linux usa AT-SPI." : mac ? "No se ven ventanas a pantalla completa ni de otros escritorios." : "Un marco ámbar indica dónde actúan."} Esperan si usas esa ventana. Pulsa Esc para detenerlos. Cierra los chats abiertos para retirarles el acceso.`}
            />
            {a11y?.fast && (
              <ControlOption
                target="a11y-fast"
                label="Modo rápido"
                disabled={!a11yEnabled}
                checked={a11yFast}
                onChange={onA11yFastChange}
                hint="Agrupa acciones y aprovecha los eventos de Windows. La estructura de cada aplicación se recuerda solo durante la sesión."
              />
            )}
            <ControlOption
              target="a11y-keyboard"
              label="Atajos de teclado"
              disabled={!a11yEnabled}
              checked={a11yKeyboard}
              onChange={onA11yKeyboardChange}
              hint={
                linux
                  ? "Para lo que no tiene botón ni menú (Ctrl+S, F5…). Solo si no estás tecleando y solo en la ventana activa; la primera vez el escritorio te pide permiso."
                  : mac
                    ? "Para lo que no tiene botón (⌘S, F5…). Si el atajo está en un menú de la app, usa el menú sin tocar el teclado. Si no, y solo si no estás tecleando, trae la ventana al frente un instante, pulsa y te devuelve el foco."
                    : "Para lo que no tiene botón ni menú (Ctrl+S, F5…). Solo si no estás tecleando: trae la ventana al frente un instante, pulsa y te devuelve el foco."
              }
            />
            {a11y?.windowCapture && (
              <ControlOption
                target="a11y-capture"
                label="Capturas de ventanas"
                disabled={!a11yEnabled}
                checked={a11yWindowCapture}
                onChange={onA11yWindowCaptureChange}
                hint="Los agentes pueden pedir una imagen de una ventana concreta sin cambiar el foco. Se aplica al abrir o reiniciar un chat."
              />
            )}
            {a11yError && (
              <p className="browser-settings-error" role="alert">
                {a11yError}
              </p>
            )}
            {permissionMissing && (
              <div className="browser-settings-foot">
                <span>
                  macOS pide tu permiso para que trex lea y maneje otras apps. Activa trex en Privacidad y seguridad → Accesibilidad y vuelve
                  aquí.
                </span>
                <button type="button" className="btn btn-small" disabled={askingPermission} onClick={() => void askPermission()}>
                  {askingPermission ? "Abriendo…" : "Conceder permiso"}
                </button>
              </div>
            )}
            {a11y && !engineReady && linux && <p className="browser-settings-note">Falta el bus de accesibilidad: instala at-spi2-core.</p>}
          </div>
          <footer className="control-state" role="status">
            <span>
              {engineReady && <CheckIcon size={16} />}
              {engineLabel}
            </span>
            <span>
              <svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true">
                <path d="M9 3h6m-5 0v7L5 18c-1 1.7 0 3 2 3h10c2 0 3-1.3 2-3l-5-8V3M8 14h8" />
              </svg>
              Experimental
            </span>
          </footer>
        </section>
      </div>
      <details className="control-privacy" data-setting="privacy">
        <summary>
          <ShieldIcon size={17} />
          <span>
            {desktopEnabled || a11yEnabled
              ? captures
                ? "El proveedor recibe el texto y las capturas que pide el agente. Pueden incluir datos privados."
                : "El proveedor recibe el texto que lee el agente. Puede incluir datos privados."
              : "Los chats abiertos conservan sus permisos hasta que los cierres."}
          </span>
          <ChevronIcon size={14} />
        </summary>
        {a11yEnabled && <p>Accesibilidad oculta los campos identificados como contraseña. Otros datos visibles pueden quedar expuestos.</p>}
        {canShare && desktopLive && (
          <p>Gemini Live recibe la pantalla principal solo si confirmas que quieres compartirla durante la llamada.</p>
        )}
        <p>Los cambios se aplican a los chats nuevos. Cierra los anteriores para retirarles el acceso.</p>
      </details>
    </>
  );
}

export function ApplicationSettings({
  cwd,
  integrations,
  onIntegrationsChange,
}: {
  cwd?: string;
  integrations: ApplicationIntegrations;
  onIntegrationsChange: (value: ApplicationIntegrations) => void;
}) {
  const [status, setStatus] = useState<IntegrationDependencies | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [revision, setRevision] = useState(0);
  const [github, setGithub] = useState<GitHubConnectionStatus | null>(null);
  const [checkingGithub, setCheckingGithub] = useState(false);
  const [bridge, setBridge] = useState<BlenderBridgeStatus | null>(null);
  const [bridgeBusy, setBridgeBusy] = useState<BridgeAction | null>(null);
  const [bridgeError, setBridgeError] = useState<string | null>(null);
  const [hyperframes, setHyperframes] = useState<HyperframesStatus | null>(null);
  const [hyperframesBusy, setHyperframesBusy] = useState<HyperframesAction | null>(null);
  const [hyperframesError, setHyperframesError] = useState<string | null>(null);
  useEffect(() => {
    if (!cwd) return;
    let current = true;
    setHyperframes(null);
    setHyperframesError(null);
    void hyperframesAdmin("status", cwd)
      .then((result) => {
        if (current) setHyperframes(result);
      })
      .catch((reason) => {
        if (current) setHyperframesError(formatError(reason));
      });
    return () => {
      current = false;
    };
  }, [cwd, revision]);
  useEffect(() => {
    let current = true;
    setBridge(null);
    setBridgeError(null);
    void blenderBridge("status")
      .then((result) => {
        if (current) setBridge(result);
      })
      .catch((reason) => {
        if (current) setBridgeError(formatError(reason));
      });
    return () => {
      current = false;
    };
  }, [revision]);
  useEffect(() => {
    let current = true;
    setStatus(null);
    setError(null);
    setGithub(null);
    void integrationDependencies(cwd)
      .then((result) => {
        if (current) setStatus(result);
      })
      .catch((reason) => {
        if (current) setError(formatError(reason));
      });
    return () => {
      current = false;
    };
  }, [cwd, revision]);
  const runBridge = async (action: BridgeAction) => {
    setBridgeBusy(action);
    setBridgeError(null);
    try {
      setBridge(await blenderBridge(action));
    } catch (reason) {
      setBridgeError(formatError(reason));
    } finally {
      setBridgeBusy(null);
    }
  };
  const runHyperframes = async (action: HyperframesAction) => {
    if (!cwd) return;
    setHyperframesBusy(action);
    setHyperframesError(null);
    try {
      setHyperframes(await hyperframesAdmin(action, cwd));
    } catch (reason) {
      setHyperframesError(formatError(reason));
    } finally {
      setHyperframesBusy(null);
    }
  };
  const summary = describeBridge(bridge);
  const hyperframesSummary = describeHyperframes(hyperframes, !!cwd);
  const guide = (url: string) => void openUrl(url).catch((reason) => setError(formatError(reason)));
  const checkGithub = async () => {
    setCheckingGithub(true);
    setError(null);
    try {
      setGithub(await githubConnectionStatus());
    } catch (reason) {
      setError(formatError(reason));
    } finally {
      setCheckingGithub(false);
    }
  };
  const apps = [
    { id: "github" as const, name: "GitHub CLI", found: status?.githubCli, description: "Repositorios y pull requests", url: guides.github },
    { id: "blender" as const, name: "Blender", found: status?.blender, description: "Diseño y renderizado 3D", url: guides.blender },
    {
      id: "hyperframes" as const,
      name: "HyperFrames",
      found: status?.hyperframes,
      description: status?.hyperframesLocal ? "Detectado en el proyecto actual" : "Creación y renderizado de vídeo",
      url: guides.hyperframes,
    },
  ];
  const [expanded, setExpanded] = useState<Partial<Record<keyof ApplicationIntegrations, boolean>>>({});
  return (
    <div className="integration-settings">
      <div className="browser-settings-heading">
        <div>
          <h4>
            Acceso de los agentes
            <SettingInfo text="Las que actives se anuncian a tus agentes al abrir o reiniciar un chat." />
          </h4>
        </div>
        <button type="button" className="btn btn-small" onClick={() => setRevision((value) => value + 1)}>
          Comprobar
        </button>
      </div>
      <div className="settings-surface">
        {apps.map((app) => (
          <div className="integration-app" key={app.id} data-setting={app.id}>
            <div className="integration-app-row">
              <button
                type="button"
                aria-expanded={!!expanded[app.id]}
                onClick={() => setExpanded((current) => ({ ...current, [app.id]: !current[app.id] }))}
              >
                <ChevronIcon size={14} />
                {app.id === "github" ? <BranchIcon /> : app.id === "blender" ? <GridIcon /> : <ImageIcon />}
                <span>
                  <strong>{app.name}</strong>
                  <small>{status ? (app.found ? "Detectado" : "No detectado") : "Comprobando…"}</small>
                </span>
              </button>
              <input
                className="settings-switch"
                type="checkbox"
                role="switch"
                aria-label={`Activar ${app.name} para los agentes`}
                checked={integrations[app.id]}
                onChange={(event) => onIntegrationsChange({ ...integrations, [app.id]: event.currentTarget.checked })}
              />
            </div>
            {expanded[app.id] && (
              <div className="integration-info">
                <div className="integration-guide">
                  <span>{app.description}</span>
                  <button type="button" className="btn btn-small" onClick={() => guide(app.url)}>
                    Guía
                  </button>
                </div>
                {app.id === "github" && (
                  <>
                    {integrations.github && status?.githubCli && (
                      <div className="browser-settings-foot">
                        <span>
                          GitHub:{" "}
                          {github === "connected"
                            ? "conectado"
                            : github === "timeout"
                              ? "sin respuesta"
                              : github
                                ? "sin sesión"
                                : "sin comprobar"}
                        </span>
                        <button type="button" className="btn btn-small" disabled={checkingGithub} onClick={() => void checkGithub()}>
                          {checkingGithub ? "Comprobando…" : "Comprobar"}
                        </button>
                      </div>
                    )}
                  </>
                )}
                {app.id === "blender" && (
                  <div className="browser-settings-card integration-bridge">
                    <div className="browser-settings-heading">
                      <div>
                        <h4>
                          Blender en vivo
                          <SettingInfo text="Tus agentes ven y manejan el Blender que tienes abierto, ejecutando Python según su modo de permisos. Instalar el puente lo activa en cada Blender que abras; se pausa desde el indicador «Trex» de su barra de estado. Las capturas de la escena llegan al proveedor del modelo." />
                        </h4>
                      </div>
                      <span className={`browser-settings-status${summary.tone === "ready" ? " is-ready" : ""}`} role="status">
                        {summary.label}
                      </span>
                    </div>
                    {summary.lines.length > 0 && (
                      <ul className="integration-bridge-lines" aria-label="Estado del puente con Blender">
                        {summary.lines.map((line) => (
                          <li key={line}>{line}</li>
                        ))}
                      </ul>
                    )}
                    <div className="integration-bridge-actions">
                      <button
                        type="button"
                        className="btn btn-small"
                        disabled={!summary.canOpen || bridgeBusy !== null}
                        onClick={() => void runBridge("open")}
                      >
                        {bridgeBusy === "open" ? "Abriendo Blender…" : "Abrir Blender con Trex"}
                      </button>
                      {summary.installLabel && (
                        <button
                          type="button"
                          className="btn btn-small"
                          disabled={bridgeBusy !== null}
                          onClick={() => void runBridge("install")}
                        >
                          {bridgeBusy === "install" ? "Instalando…" : summary.installLabel}
                        </button>
                      )}
                      {summary.canUninstall && (
                        <button
                          type="button"
                          className="btn btn-small"
                          disabled={bridgeBusy !== null}
                          onClick={() => void runBridge("uninstall")}
                        >
                          {bridgeBusy === "uninstall" ? "Quitando…" : "Quitar el puente"}
                        </button>
                      )}
                    </div>
                    {bridgeError && (
                      <p className="browser-settings-error" role="alert">
                        {bridgeError}
                      </p>
                    )}
                  </div>
                )}
                {app.id === "hyperframes" && (
                  <div className="browser-settings-card integration-bridge">
                    <div className="browser-settings-heading">
                      <div>
                        <h4>
                          HyperFrames
                          <SettingInfo text="Vídeo con HTML: tus agentes lo crean, lo ven y lo renderizan con la versión que tengas instalada. Las skills son sus instrucciones oficiales y solo se instalan al pulsar el botón. Los fotogramas llegan al proveedor del modelo." />
                        </h4>
                      </div>
                      <span className={`browser-settings-status${hyperframesSummary.tone === "ready" ? " is-ready" : ""}`} role="status">
                        {hyperframesSummary.label}
                      </span>
                    </div>
                    {hyperframesSummary.lines.length > 0 && (
                      <ul className="integration-bridge-lines" aria-label="Estado de HyperFrames">
                        {hyperframesSummary.lines.map((line) => (
                          <li key={line}>{line}</li>
                        ))}
                      </ul>
                    )}
                    {hyperframesSummary.skillsLabel && (
                      <div className="integration-bridge-actions">
                        <button
                          type="button"
                          className="btn btn-small"
                          disabled={hyperframesBusy !== null}
                          onClick={() => void runHyperframes("skillsUpdate")}
                        >
                          {hyperframesBusy === "skillsUpdate" ? "Instalando skills…" : hyperframesSummary.skillsLabel}
                        </button>
                      </div>
                    )}
                    {hyperframesError && (
                      <p className="browser-settings-error" role="alert">
                        {hyperframesError}
                      </p>
                    )}
                  </div>
                )}
              </div>
            )}
          </div>
        ))}
      </div>
      {error && (
        <p className="browser-settings-error" role="alert">
          {error}
        </p>
      )}
      {status && (
        <details className="settings-fold settings-surface" data-setting="runtime">
          <summary>Dependencias locales</summary>
          <p>
            Node <RuntimeMark ok={status.node} /> · FFmpeg <RuntimeMark ok={status.ffmpeg} />
          </p>
        </details>
      )}
    </div>
  );
}
