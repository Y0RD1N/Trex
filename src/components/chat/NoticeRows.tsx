import { memo } from "react";
import type { NoticeRow } from "../../noticeGroups";
import { AlertIcon, ChevronIcon, ErrorIcon, InfoIcon } from "../Icons";
import "./NoticeRows.css";

type Props = {
  tone: "info" | "warn" | "error";
  text: string;
  row?: Exclude<NoticeRow, { kind: "peer" }>;
};

function headline(text: string) {
  const line = text.split("\n", 1)[0].trim();
  const sentence = line.split(/\.\s+/, 1)[0];
  const summary = sentence.length >= 14 ? sentence : line;
  if (summary.length <= 130) return summary;
  return summary.slice(0, 125).replace(/\s+\S*$/, "") + "…";
}

export const Notice = memo(function Notice({ tone, text, row }: Props) {
  const Glyph = tone === "error" ? ErrorIcon : tone === "warn" ? AlertIcon : InfoIcon;
  const connections = row?.kind === "connections" ? [...row.names] : null;
  const count = row?.kind === "standard" ? row.count : 1;
  const title = connections
    ? connections.length === 1 ? `${connections[0]} no disponible` : `${connections.length} conexiones no disponibles`
    : headline(text.trim());
  const more = !!connections || title !== text.trim();
  const label = <>
    <Glyph size={16} />
    <span className="notice-title">{title}</span>
    {count > 1 && <span className="notice-repeat" aria-label={`${count} veces`}>×{count}</span>}
  </>;
  return <div className={`chat-notice ${tone}`} role={tone === "error" ? "alert" : "status"}>
    {!more ? <div className="notice-line">{label}</div> : <details>
      <summary className="notice-line">{label}
        <span className="notice-toggle"><span>{connections ? "Ver conexiones" : "Detalles"}</span><span>Ocultar</span></span>
        <ChevronIcon size={13} direction="down" />
      </summary>
      <div className="notice-body">
        {row?.kind === "connections" ? <>
          <strong>{connections?.join(" · ")}</strong>
          {row.originals.map(original => <p key={original}>{original}</p>)}
        </> : <p>{text.startsWith(title + ". ") ? text.slice(title.length + 2) : text}</p>}
      </div>
    </details>}
  </div>;
});
