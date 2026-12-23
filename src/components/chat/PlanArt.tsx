import type { ReactNode } from "react";
import { AntigravityIcon, AsteriskIcon, CodeIcon, TerminalIcon } from "../Icons";
import type { PlanIcon } from "../../planDiagram";

// Ilustraciones propias, compartidas por el mapa y las columnas del periódico.
const art: Record<PlanIcon, ReactNode> = {
  claude: <g transform="translate(10 0)"><AsteriskIcon size={80} strokeWidth={2.3} /></g>,
  antigravity: <g transform="translate(10 0)"><AntigravityIcon size={80} strokeWidth={2.3} /></g>,
  terminal: <g transform="translate(10 0)"><TerminalIcon size={80} /></g>,
  chip: <g transform="scale(.89)" strokeWidth="1.55">
    <path d="m7 57 49-24 49 24-49 25Z" fill="var(--pd-wash)" opacity=".7" strokeDasharray="2 4"/>
    <path d="m10 41 46-23 46 23v10L56 74 10 51Z" fill="var(--pd-deep)"/>
    <path d="m56 64 46-23v10L56 74Z" fill="var(--pd-mid)"/>
    <path d="M10 41 56 18l46 23-46 23Z" fill="var(--pd-wash)"/>
    <path d="m17 48 0 9m6-6v9m6-6v9m6-6v9m6-6v9m6-6v9m48-24v9m-6-6v9m-6-6v9m-6-6v9m-6-6v9m-6-6v9" strokeWidth="2.3"/>
    <path d="M20 28 56 10l36 18v11L56 57 20 39Z" fill="var(--pd-deep)"/>
    <path d="M56 46 92 28v11L56 57Z" fill="var(--pd-mid)"/>
    <path d="M20 28 56 10l36 18-36 18Z" fill="var(--pd-mid)"/>
    <path d="m30 28 26-13 26 13-26 13Z" fill="var(--pd-deep)" strokeWidth="1"/>
    <path d="M45 28 56 22.5 64 26.5Q69 29 64 31.5T54 31L51 29M56 36 56 32" strokeWidth="2.8" stroke="currentColor"/>
    <path d="m8 32-5-2m7-6-4-2m17-4-6-3M38 11l-6-3m72 24 5-2m-7-6 4-2M89 18l6-3M74 11l6-3" opacity=".75"/>
  </g>,
  browser: <g transform="scale(.89)" strokeWidth="1.7">
    <path d="M14 67h84" opacity=".36"/>
    <rect x="15" y="15" width="85" height="58" rx="7" fill="var(--pd-mid)"/>
    <rect x="10" y="10" width="85" height="58" rx="6" fill="var(--pd-deep)"/>
    <path d="M10 23v-7a6 6 0 0 1 6-6h73a6 6 0 0 1 6 6v7Z" fill="var(--pd-wash)"/>
    <path d="M17 16.6h.1m6 0h.1m6 0h.1" strokeWidth="3"/>
    <path d="M65 16.6h21" opacity=".8"/>
    <circle cx="53" cy="45.5" r="17" fill="var(--pd-wash)"/>
    <ellipse cx="53" cy="45.5" rx="8" ry="17"/>
    <path d="M37 40c10 2.1 22 2.1 32 0M37 51c10-2.1 22-2.1 32 0M19 31h7m-7 5h4"/>
    <path d="m75 51 22 10-10 3 8 10-5 4-8-10-5 9Z" fill="currentColor" stroke="var(--pd-deep)" strokeWidth="2.8" paintOrder="stroke"/>
  </g>,
  panel: <g transform="scale(.89)" strokeWidth="1.75">
    <rect x="17" y="20" width="82" height="56" rx="6" fill="var(--pd-mid)"/>
    <rect x="12" y="14" width="82" height="56" rx="6" fill="var(--pd-deep)"/>
    <path d="M12 27h82M20 20.5h.2m6 0h.2m6 0h.2" strokeWidth="2"/>
    <path d="M20 37h17m-17 7h13m-13 7h15m-15 7h9" opacity=".8"/>
    <rect x="45" y="32.5" width="42" height="32" rx="3" fill="var(--pd-mid)" />
    <path d="M52 56l8-9 7 6 6-5 8 8M72 40h.2" stroke="currentColor" strokeWidth="2.2"/>
  </g>,
  result: <g transform="scale(.89)" strokeWidth="1.8">
    <rect x="23" y="15" width="56" height="63" rx="5" transform="rotate(-13 51 45)" fill="var(--pd-wash)"/>
    <rect x="29" y="11" width="56" height="65" rx="5" transform="rotate(-5 57 43)" fill="var(--pd-mid)"/>
    <path d="M41 7h34l14 14v45c0 3-2 5-5 5H41c-3 0-5-2-5-5V12c0-3 2-5 5-5Z" fill="var(--pd-deep)"/>
    <path d="M75 7v14h14" fill="var(--pd-mid)"/>
    <path d="M46 21h15m-15 9h29m-29 9h18M46 56V47m7 9V43m7 13V51" strokeWidth="2.4"/>
    <circle cx="81" cy="63" r="17.5" fill="var(--pd-wash)" stroke="var(--pd-deep)" strokeWidth="6"/>
    <circle cx="81" cy="63" r="17.5" fill="currentColor" />
    <path d="m73 63 5 5 11-11" stroke="var(--pd-deep)" strokeWidth="3.3"/>
  </g>,
  sources: <>
    <path d="M9 53 46 35 90 52 53 72Z" fill="var(--pd-deep)"/>
    <path d="M10 45 49 24 89 43 52 63Z" fill="var(--pd-wash)"/>
    <path d="M10 36 49 15 89 34 52 54Z" fill="var(--pd-mid)"/>
    <path d="m10 27 38-20 41 18-37 20Z" fill="var(--pd-panel)"/>
    <path d="m21 27 17-9 12 5-17 9Z" fill="var(--pd-mid)" stroke="none"/>
    <path d="m44 15 5-2 25 11m-35 9 17-9m-10 12 13-7m-4 9 12-6M16 48l13 6m21-3 23-12"/>
    <path d="M10 30v20m79-21v20M53 50v20" strokeDasharray="1 4" opacity=".5"/>
  </>,
  write: <>
    <g transform="rotate(-8 45 40)">
    <rect x="21" y="11" width="47" height="59" rx="4" fill="var(--pd-deep)"/>
    <path d="M29 7h32l11 11v43q0 4-4 4H29q-4 0-4-4V11q0-4 4-4Z" fill="var(--pd-panel)"/>
    <path d="M61 7v11h11" fill="var(--pd-wash)"/>
    <path d="M34 18h16m-16 9h27M34 33h24m-24 6h18m-18 7h12m-12 9h9"/>
    <path d="M34 18h16" strokeWidth="3.5"/>
    </g>
    <g transform="rotate(36 66 44)">
    <path d="M61 11q0-3 3-3h4q3 0 3 3v44l-5 12-5-12Z" fill="var(--pd-mid)"/>
    <path d="M61 17h10M61 55h10M66 19v35"/>
    <path d="m64 62 2 5 2-5" fill="currentColor"/>
    </g>
  </>,
  review: <>
    <g transform="rotate(-9 41 38)">
    <rect x="18" y="9" width="45" height="56" rx="4" fill="var(--pd-wash)"/>
    <path d="M26 19h16m-16 8h27M26 33h22m-22 6h26m-26 7h19m-19 8h11"/>
    </g>
    <g transform="rotate(-6 59 39)">
    <path d="M67 51 83 72q3 3 6 0l1-2q1-2-2-5L72 46Z" fill="var(--pd-mid)"/>
    <circle cx="57" cy="35" r="22" fill="var(--pd-wash)"/>
    <circle cx="57" cy="35" r="18" fill="var(--pd-panel)"/>
    <path d="m47 35 7 7 13-14" strokeWidth="3"/>
    <path d="m74 59 6-5"/>
    </g>
  </>,
  web: <>
    <rect x="17" y="19" width="70" height="48" rx="5" fill="var(--pd-mid)"/>
    <rect x="11" y="12" width="70" height="48" rx="5" fill="var(--pd-panel)"/>
    <path d="M11 24h70m-63-6h.1m5.5 0h.1m5.5 0h.1M51 32h21m-21 6h16m-16 6h20m-20 6h11"/>
    <rect x="19" y="31" width="25" height="20" rx="1" fill="var(--pd-wash)"/>
    <path d="m19 49 9-10 5 5 4-4 7 8"/>
    <circle cx="37" cy="36" r="1.4" fill="currentColor"/>
    <path d="m69 48 4 23 5-8 8 6 4-5-8-6 8-3Z" fill="var(--pd-wash)"/>
  </>,
  mail: <>
    <g transform="rotate(5 50 40)">
    <path d="M15 29 47 7q3-2 6 0l32 22v36H15Z" fill="var(--pd-mid)"/>
    <rect x="26" y="12" width="48" height="49" rx="3" fill="var(--pd-panel)"/>
    <path d="M35 21h15m-15 6h30m-30 6h26m-24 6h21"/>
    <path d="M15 29q35 22 35 22l35-22v33q0 5-5 5H20q-5 0-5-5Z" fill="var(--pd-wash)"/>
    <path d="m16 65 26-19m42 19L58 46"/>
    <circle cx="51" cy="51" r="8" fill="var(--pd-panel)"/>
    <path d="m47 51 3 3 5-6"/>
    </g>
  </>,
  code: <>
    <rect x="19" y="18" width="70" height="52" rx="5" fill="var(--pd-mid)" />
    <rect x="11" y="10" width="70" height="52" rx="5" fill="var(--pd-panel)" />
    <path d="M11 22h70m-62-6h.2m6 0h.2m6 0h.2" />
    <path d="m36 35-10 8 10 8m20-16 10 8-10 8M50 30l-8 25" strokeWidth="2.7" />
  </>,
  build: <>
    <path d="m50 6 35 18v33L50 75 15 57V24Z" fill="var(--pd-wash)" />
    <path d="M15 24 50 42l35-18-35-18Z" fill="var(--pd-panel)" />
    <path d="M50 42v33l35-18V24Z" fill="var(--pd-mid)" />
    <path d="M30 16 64 35v14l9-5V30L39 12M24 45l11 6m-11 0 6 3" />
  </>,
  test: <>
    <rect x="24" y="12" width="50" height="59" rx="5" fill="var(--pd-mid)" transform="rotate(9 49 41)" />
    <rect x="21" y="10" width="50" height="59" rx="5" fill="var(--pd-panel)" />
    <rect x="34" y="6" width="24" height="10" rx="3" fill="var(--pd-wash)" />
    <path d="m30 29 4 4 7-8m-11 17 4 4 7-8m-11 17 4 4 7-8M48 29h15m-15 13h12m-12 13h15" />
  </>,
  launch: <g transform="rotate(39 50 40)">
    <path d="M38 36 24 51v13l17-11m21-17 14 15v13L59 53" fill="var(--pd-mid)" />
    <path d="M50 2q-20 18-10 52h20Q70 20 50 2Z" fill="var(--pd-wash)" />
    <circle cx="50" cy="28" r="6" fill="var(--pd-panel)" />
    <path d="M43 12h14M40 48h20M46 60v9m4-8v14m4-15v9M30 23v8m40-11v18" />
  </g>,
  data: <>
    {[48, 32, 16].map(y => <g key={y} transform={`translate(0 ${y})`}>
      <path d="M20 0v16a30 9 0 0 0 60 0V0" fill="var(--pd-wash)" />
      <ellipse cx="50" rx="30" ry="9" fill="var(--pd-panel)" />
      <path d="M29 12v3m5-1v3m5-2v3" />
    </g>)}
  </>,
  idea: <>
    <path d="M39 56c0-11-12-12-12-27a23 23 0 0 1 46 0c0 15-12 16-12 27Z" fill="var(--pd-wash)" />
    <path d="m46 55-3-23 7 6 7-6-3 23m-15 6h22m-20 5h18m-13 5h8M10 29h9m62 0h9M15 9l8 6m54 0 8-6m-69 39 7-5m54 0 7 5" />
    <path d="M35 29q0-11 12-15" strokeWidth="3" />
  </>,
  decision: <>
    <path d="M50 6 79 30 50 54 21 30Z" fill="var(--pd-wash)" />
    <path d="M21 30H9v35h21m49-35h12v35H70M24 60l6 5-6 5m52-10-6 5 6 5" />
    <path d="M43 25a7 7 0 1 1 10 6q-3 1-3 5m0 6v.5" strokeWidth="3" />
  </>,
};

export default function PlanArt({ icon, entry }: { icon: PlanIcon; entry?: boolean }) {
  return <svg className="pd-art" viewBox="0 0 100 80" fill="none" stroke="currentColor" strokeWidth="1.75"
    strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    {entry && icon === "code" ? <g transform="translate(10 0)"><CodeIcon size={80} /></g> : art[icon]}
  </svg>;
}
