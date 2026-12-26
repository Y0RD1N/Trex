import { useId } from "react";
import type { AgentActivity, AgentProvider } from "../../types";
import { CHAT_WELCOMES, type ChatWelcomeStyle } from "../../visualDesign";
import AgentIcon from "../AgentIcon";
import BrandMark from "../BrandMark";
import { CampIcon, CheckIcon, FolderIcon } from "../Icons";
import { GENERAL_HINT } from "../../general";
import Horizon from "./welcome/Horizon";
import Fossil from "./welcome/Fossil";
import "./ChatGreeting.css";

const titles: Record<ChatWelcomeStyle, string> = {
  horizon: "¿Qué creamos en",
  fossil: "¿Qué exploramos en",
  emblem: "¿En qué trabajamos en",
  classic: "¿En qué trabajamos en",
};

function WelcomeArt({ variant }: { variant: Exclude<ChatWelcomeStyle, "classic"> }) {
  return <span className={`welcome-art welcome-art-${variant}`} aria-hidden="true">
    {variant === "emblem" ? (
      <svg viewBox="0 0 440 148" fill="none" className="welcome-orbit">
        <g stroke="currentColor" opacity=".4">
          <path d="M181 35a55 55 0 0 1 69 -6M265 105a55 55 0 0 1 -76 15" strokeDasharray="2 5" />
          <path d="M145 78h-22l-11 -11H95M294 67h21l14 14h26M130 95h12M293 47h18M75 49h19M356 51h13M86 86h8M318 103h13" />
        </g>
        <path fill="currentColor" d="M94 65h4v4h-4zM356 79h4v4h-4zM290 112h4v4h-4z" />
        <path fill="currentColor" opacity=".45" d="M115 86h4v4h-4zM123 47h4v4h-4zM67 99h4v4h-4zM145 22h4v4h-4zM321 27h4v4h-4zM330 42h4v4h-4zM340 106h4v4h-4zM257 126h4v4h-4zM107 116h4v4h-4z" />
      </svg>
    ) : variant === "horizon" ? <Horizon /> : <Fossil />}
    {variant !== "horizon" && <BrandMark />}
  </span>;
}

type Props = {
  variant: ChatWelcomeStyle;
  projectName: string;
  cwd: string;
  provider: AgentProvider;
  activity: AgentActivity;
  /** Chat del espacio General: no hay proyecto que nombrar. */
  general?: boolean;
};

export function ChatGreeting({ variant, projectName, cwd, provider, activity, general = false }: Props) {
  const classic = variant === "classic";
  return <div className={`chat-empty greeting-${variant}`}>
    {classic ? <AgentIcon kind={provider} size={30} activity={activity} /> : <WelcomeArt variant={variant} />}
    <h2>{general ? "¿Qué resolvemos" : titles[variant]} <strong>{general ? "hoy" : projectName}</strong>?</h2>
    <p title={cwd}>{general ? <CampIcon size={15} /> : !classic && <FolderIcon size={15} />}<span>{general ? GENERAL_HINT : cwd}</span></p>
  </div>;
}

export function ChatGreetingPicker({ value, onChange }: {
  value: ChatWelcomeStyle;
  onChange: (value: ChatWelcomeStyle) => void;
}) {
  const group = useId();
  return <details className="settings-fold" data-setting="greeting">
    <summary><span id={group}>Bienvenida del chat</span><span>{CHAT_WELCOMES.find(item => item.id === value)?.name}</span></summary>
    <div className="settings-block">
      <div className="greeting-options" role="radiogroup" aria-labelledby={group}>
        {CHAT_WELCOMES.map(({ id, name }) =>
          <label key={id} className="greeting-choice">
            <input type="radio" name={group} value={id} checked={value === id} onChange={() => onChange(id)} />
            <span className="greeting-preview">
              {id === "classic" ? <AgentIcon kind="codex" size={22} /> : <WelcomeArt variant={id} />}
            </span>
            <span className="design-choice-title">{name}{value === id && <CheckIcon size={13} />}</span>
          </label>
        )}
      </div>
    </div>
  </details>;
}
