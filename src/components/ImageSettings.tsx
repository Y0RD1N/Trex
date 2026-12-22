import { useId, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { LauncherProfile, Settings } from "../types";
import { formatError } from "../api";
import { IMAGE_PROVIDERS, imageAccount, imagePreferences, imageProfile, type ImagePreferences } from "../imageGeneration";
import Select from "./Select";
import AgentIcon from "./AgentIcon";
import { AlertIcon, CheckIcon, ImageIcon } from "./Icons";
import SettingInfo from "./SettingInfo";
import "./ImageStudio.css";

type Check = { plan: string; primary?: { usedPercent?: number }; secondary?: { usedPercent?: number } };
const LABELS = { codex: "Codex", claude: "Claude Code", trex: "Trex CLI", antigravity: "Antigravity" };
type Props = { settings: Settings; onChange: (value: ImagePreferences) => void };

export default function ImageSettings({ settings, onChange }: Props) {
  const id = useId();
  const prefs = imagePreferences(settings.imageGeneration);
  const profiles = settings.profiles.filter(p => p.provider === "codex");
  const profile = imageProfile(settings);
  return <div className="settings-surface image-prefs" data-setting="images">
    <div className="image-prefs-head">
      <label htmlFor={id}><ImageIcon size={18} />Imágenes con Codex</label>
      <SettingInfo text="Abre un chat nuevo para generar y editar imágenes con el perfil elegido. Trex guarda los originales y las instrucciones en la biblioteca del proyecto. La generación nativa de Codex mantiene la cuenta y los permisos de su chat." />
      <input id={id} className="settings-switch" type="checkbox" role="switch" checked={prefs.enabled}
        onChange={e => onChange({ ...prefs, enabled: e.currentTarget.checked, profileId: profile?.id ?? profiles[0]?.id ?? "" })} />
    </div>
    {prefs.enabled && <div className="image-prefs-body">
      {profiles.length
        ? <ImageControls profiles={profiles} profile={profile} prefs={prefs} onChange={onChange} />
        : <small>Añade un perfil de Codex en Asistentes.</small>}
    </div>}
  </div>;
}

function ImageControls({ profiles, profile, prefs, onChange }: {
  profiles: LauncherProfile[];
  profile?: LauncherProfile;
  prefs: ImagePreferences;
  onChange: Props["onChange"];
}) {
  const patch = (updates: Partial<ImagePreferences>) => onChange({ ...prefs, ...updates });
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<{ ok: boolean; text: string }>();
  const check = async () => {
    if (!profile) return;
    setChecking(true);
    setResult(undefined);
    try {
      const info = await invoke<Check>("images_check", { profile: imageAccount(profile) });
      const windows = [info.primary, info.secondary].flatMap(w => typeof w?.usedPercent === "number" ? [w.usedPercent + " %"] : []);
      setResult({ ok: true, text: ["Conectado", info.plan, windows.length && "Uso " + windows.join(" / ")].filter(Boolean).join(" · ") });
    } catch (e) { setResult({ ok: false, text: formatError(e) }); }
    finally { setChecking(false); }
  };
  return <>
    <div className="image-pref-fields">
      <div className="image-pref-field image-pref-profile">
        <span className="image-pref-caption">Perfil de Codex</span>
        <SettingInfo text="Trex usa el ejecutable y la cuenta del perfil, sin los argumentos de terminal. Comprobar consulta tu plan y uso sin generar imágenes." />
        <div className="image-pref-account">
          <Select aria-label="Perfil de Codex para imágenes" value={prefs.profileId} disabled={checking}
            options={profiles.map(p => ({ value: p.id, label: p.name }))}
            onChange={profileId => { setResult(undefined); patch({ profileId }); }} />
          <button type="button" className="btn btn-small" onClick={() => void check()} disabled={checking || !profile}>
            {checking ? "Comprobando…" : "Comprobar"}</button>
        </div>
        {!profile ? <small role="alert">Elige un perfil disponible.</small> : result &&
          <small role="status" className={result.ok ? undefined : "image-pref-error"}>
            {result.ok ? <CheckIcon size={14} /> : <AlertIcon size={14} />}{result.text}
          </small>}
      </div>
      <div className="image-pref-field">
        <span className="image-pref-caption">Confirmar solicitudes</span>
        <Select aria-label="Confirmar solicitudes sin acceso total" value={prefs.confirm}
          options={[{ value: "session", label: "Una vez por chat" }, { value: "always", label: "Siempre" }]}
          onChange={value => patch({ confirm: value === "always" ? "always" : "session" })} />
      </div>
      <div className="image-pref-field">
        <span className="image-pref-caption">Máximo por solicitud</span>
        <Select aria-label="Máximo de imágenes por solicitud" value={String(prefs.limit)}
          options={[1, 2, 3, 4].map(n => ({ value: String(n), label: n === 1 ? "1 imagen" : `${n} imágenes` }))}
          onChange={value => patch({ limit: Number(value) })} />
      </div>
    </div>
    <div className="image-agents" role="group" aria-label="Agentes permitidos">
      <span>Agentes</span>
      {IMAGE_PROVIDERS.map(agent => <label key={agent}>
        <input type="checkbox" checked={prefs.agents.includes(agent)}
          onChange={e => patch({ agents: e.currentTarget.checked ? [...prefs.agents, agent] : prefs.agents.filter(value => value !== agent) })} />
        <AgentIcon kind={agent} size={14} />{LABELS[agent]}
      </label>)}
    </div>
    <small>OpenAI recibe el texto y las referencias. Con acceso total se usa cuota o créditos de Codex sin preguntar.</small>
  </>;
}
