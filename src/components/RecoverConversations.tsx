import { useEffect, useMemo, useRef, useState } from "react";
import { canResume, conversationTab, listProfileConversations } from "../conversations";
import { launchForProfile, PROVIDER_NAMES } from "../profiles";
import { formatError, normalizeText } from "../api";
import type {
  Conversation,
  LauncherProfile,
  Project,
  Settings,
  TabState,
} from "../types";
import FeatureDialog, { type FeatureDialogMotionProps } from "./FeatureDialog";
import AgentIcon from "./AgentIcon";
import Select from "./Select";
import { ArrowRightIcon } from "./Icons";
import { formatDateTime } from "../timeFormat";
export default function RecoverConversations({
  project,
  settings,
  profiles,
  defaultProfileId,
  tabs,
  onResume,
  onClose,
  ...motion
}: {
  project: Project;
  settings: Settings;
  /** Perfiles que se pueden abrir ahora (sin Trex CLI si no está instalado). */
  profiles: LauncherProfile[];
  defaultProfileId: string;
  /** Sesiones abiertas: sus conversaciones se marcan y llevan a su chat. */
  tabs: TabState[];
  onResume: (project: Project, profile: LauncherProfile, conversation: Conversation) => void;
  onClose: () => void;
} & FeatureDialogMotionProps) {
  const [profileId, setProfileId] = useState(defaultProfileId),
    [items, setItems] = useState<Conversation[]>([]),
    [query, setQuery] = useState(""),
    [loading, setLoading] = useState(false),
    [error, setError] = useState(""),
    [revision, setRevision] = useState(0);
  const generation = useRef(0);
  const profile =
    profiles.find((item) => item.id === profileId) ??
    profiles[0];
  const supported = canResume(
    launchForProfile(settings, profile),
    profile.provider,
  );
  useEffect(() => {
    const request = ++generation.current;
    setItems([]);
    setError("");
    if (!supported) {
      setLoading(false);
      setError(
        "Este perfil ya contiene opciones de recuperación o un modo especial. Elige un perfil sin esas opciones.",
      );
      return;
    }
    setLoading(true);
    void listProfileConversations(profile, settings, project.path)
      .then((result) => {
        if (generation.current === request) setItems(result);
      })
      .catch((error) => {
        if (generation.current === request) setError(formatError(error));
      })
      .finally(() => {
        if (generation.current === request) setLoading(false);
      });
    return () => {
      generation.current++;
    };
  }, [
    profile.id,
    profile.provider,
    profile.configDir,
    profile.command,
    profile.args,
    profile.shell,
    settings.shell,
    project.path,
    supported,
    revision,
  ]);
  const shown = useMemo(
    () =>
      items.filter((item) =>
        normalizeText(item.title).includes(normalizeText(query)),
      ),
    [items, query],
  );
  return (
    <FeatureDialog
      {...motion}
      title="Recuperar conversación"
      className="recovery-dialog"
      onClose={onClose}
      footer={
        <>
          <span className="feature-hint">
            {project.name} · historial local de este perfil
          </span>
          <button
            className="btn btn-ghost"
            disabled={loading}
            onClick={() => setRevision((value) => value + 1)}
          >
            Actualizar
          </button>
        </>
      }
    >
      <div className="recovery-controls">
        <label>
          Perfil
          <Select
            data-autofocus
            aria-label="Perfil para recuperar conversación"
            value={profile.id}
            onChange={setProfileId}
            options={profiles.map(item => ({ value: item.id, label: item.name, icon: <AgentIcon kind={item.provider} size={16} /> }))}
          />
        </label>
        <label>
          Buscar
          <input
            className="input"
            aria-label="Buscar conversaciones"
            placeholder="Nombre de la conversación…"
            value={query}
            onChange={(event) => setQuery(event.currentTarget.value)}
          />
        </label>
      </div>
      <p className="feature-hint">
        El chat se abre donde lo dejaste, con lo que guardó {PROVIDER_NAMES[profile.provider]}.
      </p>
      <div className="conversation-results" aria-busy={loading}>
        {loading ? (
          <p className="feature-empty" role="status">
            Buscando conversaciones…
          </p>
        ) : error ? (
          <p className="feature-empty" role="status">
            {error}
          </p>
        ) : shown.length ? (
          shown.map((conversation) => (
            <button
              className="conversation-item"
              key={conversation.id}
              onClick={() => onResume(project, profile, conversation)}
            >
              <AgentIcon kind={conversation.provider} size={16} />
              <span>
                <strong>{conversation.title}</strong>
                <small>
                  {formatDateTime(conversation.updatedAt, settings.timeFormat)} ·{" "}
                  {conversation.id.slice(0, 8)}
                </small>
              </span>
              <span className="conversation-open">{conversationTab(tabs, profile.id, conversation.id) ? "Ya abierto" : "Continuar"} <ArrowRightIcon size={16} /></span>
            </button>
          ))
        ) : (
          <p className="feature-empty">
            No hay conversaciones guardadas para este proyecto y perfil
            {query ? " con ese nombre" : ""}.
          </p>
        )}
      </div>
    </FeatureDialog>
  );
}
