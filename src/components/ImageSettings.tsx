import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { Settings } from "../types";
import { formatError } from "../api";
import { IMAGE_PROVIDERS, imageAccount, imagePreferences, imageProfile, type ImagePreferences } from "../imageGeneration";
import Select from "./Select";
import AgentIcon from "./AgentIcon";
import { ImageIcon } from "./Icons";
import "./ImageStudio.css";

type Check = { plan: string; primary?: { usedPercent?: number }; secondary?: { usedPercent?: number } };
const LABELS = { codex: "Codex", claude: "Claude Code", trex: "Trex CLI", antigravity: "Antigravity" };
export default function ImageSettings({ settings, onChange }: { settings: Settings; onChange: (value: ImagePreferences) => void }) {
  const prefs = imagePreferences(settings.imageGeneration);
  const patch = (updates: Partial<ImagePreferences>) => onChange({ ...prefs, ...updates });
  const profiles = settings.profiles.filter(p => p.provider === "codex");
  const profile = imageProfile(settings);
  const [checking, setChecking] = useState(false);
  const [message, setMessage] = useState("");
  const check = async () => {
    if (!profile) return;
    setChecking(true);
    try {
      const info = await invoke<Check>("images_check", { profile: imageAccount(profile) });
      const windows = [info.primary, info.secondary].flatMap(w => typeof w?.usedPercent === "number" ? [w.usedPercent + " %"] : []);
      setMessage(["ChatGPT " + (info.plan || ""), "El proveedor admite imágenes", windows.length ? "Uso " + windows.join(" / ") : ""].filter(Boolean).join(" · "));
    } catch (e) { setMessage(formatError(e)); }
    finally { setChecking(false); }
  };
  return <div className="settings-surface image-prefs" data-setting="images">
    <label className="image-prefs-head">
      <ImageIcon size={18} />
      <span><strong>Imágenes con Codex</strong><small>Genera y edita con tu cuenta de ChatGPT desde el chat.</small></span>
      <input className="settings-switch" type="checkbox" role="switch" aria-label="Imágenes con Codex" checked={prefs.enabled}
        onChange={e => patch({ enabled: e.currentTarget.checked, profileId: profile?.id ?? profiles[0]?.id ?? "" })} />
    </label>
    {prefs.enabled && <div className="image-prefs-body">
      {!profiles.length ? <p>Añade un perfil de Codex en Asistentes para poder generar imágenes.</p> : <>
        <div className="image-pref-line">
          <span>Perfil de Codex</span>
          <Select aria-label="Perfil de Codex para imágenes" value={prefs.profileId} disabled={checking}
            options={profiles.map(p => ({ value: p.id, label: p.name }))}
            onChange={profileId => { setMessage(""); patch({ profileId }); }} />
          <button type="button" className="btn btn-small" onClick={() => void check()} disabled={checking || !profile}>
            {checking ? "Comprobando…" : "Comprobar"}</button>
        </div>
        {!profile && <p role="alert">Elige un perfil disponible.</p>}
        {message && <small role="status">{message}</small>}
        <small>Usa el ejecutable local y la carpeta de cuenta del perfil, sin sus argumentos de terminal. Comprobar consulta el plan y los límites sin generar imágenes.</small>
        <div className="image-agents">{IMAGE_PROVIDERS.map(agent => <label key={agent}>
          <input type="checkbox" checked={prefs.agents.includes(agent)}
            onChange={e => patch({ agents: e.currentTarget.checked ? [...prefs.agents, agent] : prefs.agents.filter(value => value !== agent) })} />
          <AgentIcon kind={agent} size={14} />{LABELS[agent]}
        </label>)}</div>
        <div className="image-pref-line"><span>Confirmar solicitudes de agentes</span>
          <Select aria-label="Confirmar solicitudes de agentes" value={prefs.confirm}
            options={[{value:"session", label:"La primera de cada chat"},{value:"always", label:"Siempre"}]}
            onChange={value => patch({ confirm: value === "always" ? "always" : "session" })} /></div>
        <div className="image-pref-line"><span>Máximo por solicitud</span>
          <Select aria-label="Máximo de imágenes por solicitud" value={String(prefs.limit)}
            options={[1,2,3,4].map(n => ({value:String(n),label:String(n)}))} onChange={value => patch({ limit: Number(value) })} /></div>
        <small>Se envían el texto y la referencia a OpenAI. Se consume cuota de Codex y, según el plan, créditos disponibles. Los originales y las instrucciones se guardan en la biblioteca local por proyecto.</small>
        <small>Abre un chat nuevo para conectar las herramientas. Las generaciones nativas de Codex siguen usando la cuenta y los permisos de su propio chat.</small>
      </>}
    </div>}
  </div>;
}
