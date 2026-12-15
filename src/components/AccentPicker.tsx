import { useEffect, useId, useRef, useState, type PointerEvent } from "react";
import { ACCENT_PRESETS } from "../api";
import { hslToHsv, hsvToHsl, hsvToRgb, normalizeHex, rgbToHsv, type Hsv } from "../accentColor";
import { toHex, toRgb } from "../palettes";
import type { FloatingAnchor } from "../hooks/useFloatingPosition";
import DropdownMenu from "./DropdownMenu";
import { CheckIcon, ChevronIcon, CloseIcon, CopyIcon, PlusIcon, RotateIcon } from "./Icons";
import "./AccentPicker.css";

type Props = { value: string; onChange: (value: string) => void; labelledBy: string };
type EditorProps = { original: string; onChange: Props["onChange"]; close: () => void };
type Dropper = new () => { open(options: { signal: AbortSignal }): Promise<{ sRGBHex: string }> };

// Cuando no cabe debajo con la barra de guardado, aprovechar el margen
// lateral para mantener visibles las ilustraciones que cambian de color.
function anchorFor(element: HTMLButtonElement): FloatingAnchor {
  const { top, bottom, right } = element.getBoundingClientRect();
  const width = 316, height = 304, gap = 10, footer = 84;
  if (right + width + gap + 8 <= window.innerWidth && bottom + gap + height + footer > window.innerHeight) {
    return { x: right + gap, y: Math.max(8, Math.min(top, window.innerHeight - height - footer)) };
  }
  return { element, bottomInset: footer };
}

const rgbLabels = ["Rojo", "Verde", "Azul"];
const hslLabels = ["Matiz", "Saturación", "Luminosidad"];
const unit = (n: number) => Math.max(0, Math.min(n, 1));

function ColorEditor({ original, onChange, close }: EditorProps) {
  // Redondear el color a HEX en cada paso perdería el matiz al pasar por un gris.
  const [color, setColor] = useState(() => rgbToHsv(toRgb(original)));
  const rgb = hsvToRgb(color);
  const hex = toHex(rgb);
  const [hexDraft, setHexDraft] = useState<string | null>(null);
  // Al editar HSL, conservar los canales escritos incluso si L es 0 o 100.
  const [hsl, setHsl] = useState<ReturnType<typeof hsvToHsl> | null>(null);
  const channels = hsl ?? rgb;
  const [editing, setEditing] = useState<{ index: number; text: string } | null>(null);
  const [notice, setNotice] = useState("");
  const dropper = useRef<AbortController | null>(null);
  const EyeDropper = (window as Window & { EyeDropper?: Dropper }).EyeDropper;
  const changed = hex !== original;

  useEffect(() => () => dropper.current?.abort(), []);
  useEffect(() => {
    if (!notice) return;
    const timer = window.setTimeout(() => setNotice(""), 1600);
    return () => window.clearTimeout(timer);
  }, [notice]);

  const update = (next: Hsv, enteredHsl?: ReturnType<typeof hsvToHsl>) => {
    setColor(next);
    if (hsl) setHsl(enteredHsl ?? hsvToHsl(next));
    const value = toHex(hsvToRgb(next));
    if (value !== hex) onChange(value);
  };
  const sample = async () => {
    if (!EyeDropper) return;
    const controller = new AbortController();
    dropper.current = controller;
    try {
      const result = await new EyeDropper().open({ signal: controller.signal });
      const picked = normalizeHex(result.sRGBHex);
      if (picked && !controller.signal.aborted) update(rgbToHsv(toRgb(picked), color));
    } catch (error) {
      if (!controller.signal.aborted && (error as Error).name !== "AbortError") setNotice("No se pudo tomar el color");
    }
  };
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(hex);
      setNotice("Copiado");
    } catch {
      setNotice("No se pudo copiar");
    }
  };

  const pick = (event: PointerEvent<HTMLDivElement>) => {
    const rect = event.currentTarget.getBoundingClientRect();
    update({ hue: color.hue, saturation: unit((event.clientX - rect.left) / rect.width),
      value: unit(1 - (event.clientY - rect.top) / rect.height) });
  };

  return <div className="accent-editor" data-menu-autofocus tabIndex={-1} onKeyDown={event => {
    if (event.key === "Enter" && event.target instanceof HTMLInputElement) {
      event.preventDefault();
      event.target.blur();
      close();
    }
  }}>
    <div className="accent-toolbar">
      <button type="button" className="accent-compare" disabled={!changed} title={changed ? "Volver a " + original : "Color actual"}
        aria-label={"Recuperar el color inicial " + original} onClick={() => update(rgbToHsv(toRgb(original)))}
        style={{ background: changed ? "linear-gradient(90deg, " + original + " 50%, " + hex + " 50%)" : hex }}>
        {changed && <RotateIcon size={15} />}
      </button>
      <input className="accent-hex" type="text" value={hexDraft ?? hex}
        spellCheck={false} autoComplete="off" aria-label="Color de acento en hexadecimal" placeholder="#rrggbb"
        aria-invalid={hexDraft !== null && !normalizeHex(hexDraft) || undefined}
        onFocus={event => event.currentTarget.select()}
        onChange={event => {
          const text = event.currentTarget.value;
          const parsed = normalizeHex(text);
          setHexDraft(text);
          if (parsed && text.trim().replace("#", "").length === 6) update(rgbToHsv(toRgb(parsed), color));
        }}
        onBlur={event => {
          const parsed = normalizeHex(event.currentTarget.value);
          if (parsed && parsed !== hex) update(rgbToHsv(toRgb(parsed), color));
          setHexDraft(null);
        }} />
      <button type="button" className="icon-btn accent-copy" title="Copiar color" aria-label="Copiar color" onClick={copy}>
        {notice === "Copiado" ? <CheckIcon size={16} /> : <CopyIcon size={16} />}
      </button>
      {EyeDropper && <button type="button" className="icon-btn accent-eyedropper" title="Tomar color de la pantalla" aria-label="Cuentagotas" onClick={sample}>
        <svg width="17" height="17" viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round">
          <path d="m10 7 7 7m-5-5 5-5a2.8 2.8 0 0 1 4 4l-5 5M11 8l-7 7v3l-1.5 3 3-1.5h3l7-7" />
        </svg>
      </button>}
      <button type="button" className="icon-btn" title="Cerrar selector (Esc)" aria-label="Cerrar selector" onClick={close}><CloseIcon size={16} /></button>
    </div>
    <div className="accent-plane" style={{ backgroundColor: "hsl(" + color.hue + " 100% 50%)" }}
      onPointerDown={event => {
        if (!event.isPrimary || event.button !== 0) return;
        event.preventDefault();
        event.currentTarget.querySelector("input")?.focus({ preventScroll: true });
        event.currentTarget.setPointerCapture(event.pointerId);
        pick(event);
      }}
      onPointerMove={event => { if (event.currentTarget.hasPointerCapture(event.pointerId)) pick(event); }}>
      {(["saturation", "value"] as const).map((axis, i) => <input key={axis} type="range" className="sr-only" min={0} max={100}
        aria-label={i === 0 ? "Saturación del color" : "Brillo del color"} value={Math.round(color[axis] * 100)}
        aria-valuetext={Math.round(color[axis] * 100) + " %"} onChange={event => update({ ...color, [axis]: event.currentTarget.valueAsNumber / 100 })} />)}
      <span className="accent-point" style={{ left: color.saturation * 100 + "%", top: (1 - color.value) * 100 + "%", background: hex }} />
      <span className="accent-axis" aria-hidden="true"><span>Saturación {Math.round(color.saturation * 100)} %</span><span>Brillo {Math.round(color.value * 100)} %</span></span>
    </div>
    <input className="accent-hue" type="range" min={0} max={360} value={Math.round(color.hue)}
      style={{ color: "hsl(" + color.hue + " 100% 50%)" }} aria-label="Matiz del color" aria-valuetext={Math.round(color.hue) + "°"}
      onChange={event => update({ ...color, hue: event.currentTarget.valueAsNumber })} />
    <div className="accent-channels">
      <button type="button" className="accent-mode" aria-label={hsl ? "Cambiar a RGB" : "Cambiar a HSL"}
        title={hsl ? "Cambiar a RGB" : "Cambiar a HSL"} onClick={() => setHsl(hsl ? null : hsvToHsl(color))}>
        {hsl ? "HSL" : "RGB"}
        <svg width="12" height="14" viewBox="0 0 12 14" fill="none" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
          <path d="m3.5 5 2.5-2.5L8.5 5m-5 4 2.5 2.5L8.5 9" />
        </svg>
      </button>
      {channels.map((n, index) => {
        const max = hsl ? (index === 0 ? 360 : 100) : 255;
        const draft = editing?.index === index ? editing.text : null;
        return <label key={index}>
          <span aria-hidden="true">{(hsl ? "HSL" : "RGB")[index]}</span>
          <input type="number" inputMode="numeric" min={0} max={max} step={1} aria-label={(hsl ? hslLabels : rgbLabels)[index]}
            value={draft ?? Math.round(n)} onFocus={event => event.currentTarget.select()} onBlur={() => setEditing(null)}
            onChange={event => {
              const input = event.currentTarget;
              setEditing({ index, text: input.value });
              if (!input.value || !input.validity.valid) return;
              const next = [...channels] as typeof channels;
              next[index] = input.valueAsNumber;
              if (hsl) update(hslToHsv(next), next);
              else update(rgbToHsv(next, color));
            }} />
        </label>;
      })}
    </div>
    <span role="status" className={notice && notice !== "Copiado" ? "accent-notice" : "sr-only"}>{notice}</span>
  </div>;
}

export default function AccentPicker({ value, onChange, labelledBy }: Props) {
  const current = normalizeHex(value) ?? "#f06a8d";
  const custom = !ACCENT_PRESETS.some(preset => preset.value.toLowerCase() === current);
  const trigger = useRef<HTMLButtonElement>(null);
  const [menu, setMenu] = useState<{ anchor: FloatingAnchor; original: string } | null>(null);
  const id = useId();

  return <div className="settings-accents" role="group" aria-labelledby={labelledBy}>
    <div className="accent-presets">
      {ACCENT_PRESETS.map(preset => {
        const selected = current === preset.value.toLowerCase();
        return <button key={preset.value} type="button" className={"settings-accent" + (selected ? " selected" : "")}
          aria-label={preset.name} aria-pressed={selected} title={preset.name} onClick={() => onChange(preset.value)}>
          <span style={{ backgroundColor: preset.value }}>{selected && <CheckIcon size={14} />}</span>
        </button>;
      })}
    </div>
    <button type="button" ref={trigger} className={"settings-accent-custom" + (custom ? " selected" : "")}
      title="Elegir un color propio" aria-label={"Elegir un color de acento propio, " + current}
      aria-expanded={!!menu} aria-controls={menu ? id : undefined} aria-haspopup="dialog"
      onClick={event => setMenu(menu ? null : { anchor: anchorFor(event.currentTarget), original: current })}>
      <span style={custom ? { background: current } : undefined}>{!custom && <PlusIcon size={13} />}</span>
      {current}
      <ChevronIcon size={14} direction="down" />
    </button>
    <DropdownMenu id={id} role="dialog" label="Color propio" className="accent-popover" anchor={menu?.anchor ?? null} triggerRef={trigger}
      align="start" minHeight={246} onClose={() => setMenu(null)}>
      {menu && <ColorEditor original={menu.original} onChange={onChange} close={() => {
        trigger.current?.focus({ preventScroll: true });
        setMenu(null);
      }} />}
    </DropdownMenu>
  </div>;
}
