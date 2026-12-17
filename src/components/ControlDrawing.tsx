import { useId } from "react";

/** Los anclajes del escritorio rodean la pantalla y los de accesibilidad siguen una ventana. */
export default function ControlDrawing({ windowOnly = false }: { windowOnly?: boolean }) {
  const id = useId();
  return (
    <svg
      viewBox="0 0 152 106"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinejoin="round"
      strokeLinecap="round"
      aria-hidden="true"
      className="control-drawing"
    >
      <defs>
        <pattern id={id} width="8" height="8" patternUnits="userSpaceOnUse">
          <circle cx="4" cy="4" r=".75" fill="currentColor" stroke="none" />
        </pattern>
      </defs>
      <rect x="2" y="4" width="148" height="98" opacity=".22" fill={`url(#${id})`} stroke="none" />
      {windowOnly ? (
        <>
          <rect x="19" y="17" width="83" height="59" rx="6" fill="var(--settings-raised)" strokeOpacity=".6" />
          <path d="M19 31h82M29 24h1m5 0h1m5 0h1M29 42h12m-12 8h9m-9 8h6" opacity=".5" />
          <rect x="42" y="34" width="91" height="58" rx="6" fill="var(--settings-raised)" strokeWidth="1.7" />
          <path d="M42 47h91M51 41h1m5 0h1m5 0h1M52 58h39m-39 7h26m-26 8h22" opacity=".68" />
          <rect x="93" y="67" width="28" height="13" rx="3" fill="currentColor" fillOpacity=".2" />
          <path d="M89 68v-5h5m26 0h5v5m0 11v5h-5m-26 0h-5v-5" />
          <path d="M104 73l2.5 2.5 5-5" strokeWidth="1.8" />
          <rect x="94" y="25" width="26" height="13" rx="4" fill="currentColor" stroke="var(--settings-raised)" strokeWidth="2" />
          <path d="M102 34l4-5m0 5 4-5m0 5 4-5" stroke="var(--settings-raised)" strokeWidth="1.3" />
        </>
      ) : (
        <>
          <rect x="22" y="18" width="107" height="64" rx="6" fill="var(--settings-raised)" strokeOpacity=".68" />
          <path d="M65 82l-2 8h25l-2-8M54 90h43M23 72h105" opacity=".6" />
          <path d="M19 31V20q0-5 5-5h13m77 0h13q5 0 5 5v11m0 37v12q0 5-5 5h-11M36 85H24q-5 0-5-5V68" strokeWidth="2.3" />
          <rect x="35" y="32" width="57" height="31" rx="3" fill="currentColor" fillOpacity=".06" opacity=".55" />
          <path d="M35 40h57M41 36h.4m4 0h.4m4 0h.4M42 47h22M42 53h14" opacity=".55" />
          <path d="M62 26l4-5m0 5 4-5m0 5 4-5" strokeWidth="1.3" />
          <path d="M86 48l6.5 29 6-8 9 12 6-4-9-12 11-2z" fill="currentColor" stroke="var(--settings-raised)" strokeWidth="3" />
          <path d="M77 48h-5m13-8v-5m-7 7-4-4" strokeWidth="1.7" />
        </>
      )}
    </svg>
  );
}
