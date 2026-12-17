import { useId, type CSSProperties } from "react";
import type { Settings } from "../types";
import { FRAME_PRESETS, matchingFrame } from "../visualDesign";
import { localBackdrop, windowMaterials } from "../windowMaterial";
import { PALETTES, paletteFor, toneUi } from "../palettes";
import { resolveThemeMode } from "../theme";
import { CheckIcon } from "./Icons";
import { IS_MAC } from "../platform";
import SettingInfo from "./SettingInfo";

type Props = { page: "window" | "palette"; settings: Settings; onChange: (patch: Partial<Settings>) => void };

/** Vista previa local y controles del marco: no inicia otra terminal. */
export default function WorkspaceAppearance({ page, settings, onChange }: Props) {
  const id = useId();
  const mode = resolveThemeMode(settings.appearance);
  const selected = paletteFor(settings.colorScheme)[mode];
  // Las superficies salen del tono elegido; la paleta solo aporta los colores ANSI.
  const ui = toneUi(mode, { hue: settings.surfaceHue, tint: settings.surfaceTint });
  const preset = matchingFrame(settings);
  const backdrop = localBackdrop(settings.windowBackdrop);
  const previewStyle = {
    "--preview-bg": ui.sidebar,
    "--preview-term": ui.app,
    "--preview-fg": ui.text,
    "--preview-border": settings.terminalBorder ? ui.borderStrong : "transparent",
    "--preview-radius": `${settings.terminalRadius}px`,
    "--preview-gap": `${settings.terminalMargin}px`,
    "--preview-selection": selected.terminal.selectionBackground,
  } as CSSProperties;

  return <>
    {page === "palette" && <div className="settings-block settings-surface">
      <h4 id={`${id}-palettes`}>Colores del terminal</h4>
      <div className="design-palette-grid" role="group" aria-labelledby={`${id}-palettes`}>
        {PALETTES.map(palette => {
          const variant = palette[mode];
          return <button key={palette.id} type="button" className={`design-palette${settings.colorScheme === palette.id ? " selected" : ""}`}
            aria-pressed={settings.colorScheme === palette.id} aria-label={`Paleta ${palette.name}`}
            onClick={() => onChange({ colorScheme: palette.id })}>
            <span className="design-palette-sample" aria-hidden="true" style={{ background: ui.sidebar }}>
              <span style={{ background: ui.app, borderColor: ui.border }}>
                <i style={{ background: ui.text }} />
                <span>{(["red", "green", "yellow", "blue", "magenta", "cyan"] as const).map(color => <i key={color} style={{ background: variant.terminal[color] }} />)}</span>
              </span>
            </span>
            <span className="design-choice-title">{palette.name}{settings.colorScheme === palette.id && <CheckIcon size={13} />}</span>
            <span className="design-choice-description">{palette.description}</span>
          </button>;
        })}
      </div>
    </div>}

    <div className="settings-block">
      <h4>Vista previa</h4>
      <div className="design-preview" style={previewStyle} aria-label="Vista previa del marco y los colores">
        <div className="design-preview-terminal">
          <span className="design-preview-caption">trex · tu espacio de trabajo</span>
          <span><span style={{ color: settings.theme }}>❯</span> npm run dev</span>
          <span style={{ color: selected.terminal.green }}>✓ Proyecto listo para trabajar</span>
          <span style={{ color: selected.terminal.red }}>Error: ejemplo de mensaje</span>
          <span><span className="design-preview-selection">Texto seleccionado</span> <span style={{ color: selected.terminal.blue }}>src/App.tsx</span></span>
        </div>
      </div>
    </div>

    {page === "window" && <>
    <div className="settings-block settings-surface" data-setting="frame">
      <h4 id={`${id}-frame`}>Marco <span className="design-custom-label">{preset ? "" : "Personalizado"}</span></h4>
      <div className="design-frame-grid" role="group" aria-labelledby={`${id}-frame`}>
        {FRAME_PRESETS.map(frame => <button key={frame.id} type="button" className={`design-frame${preset === frame.id ? " selected" : ""}`}
          aria-pressed={preset === frame.id} onClick={() => onChange({ terminalRadius: frame.terminalRadius, terminalMargin: frame.terminalMargin, terminalBorder: frame.terminalBorder })}>
          <span className="design-frame-sample" aria-hidden="true" style={{ padding: `${frame.terminalMargin / 2 + 2}px` }}>
            <span style={{ borderRadius: `${frame.terminalRadius / 2}px`, borderColor: frame.terminalBorder ? "var(--border-strong)" : "transparent" }} />
          </span>
          <span className="design-choice-title">{frame.name}{preset === frame.id && <CheckIcon size={13} />}</span>
          <span className="design-choice-description">{frame.description}</span>
        </button>)}
      </div>
      <label className="design-slider" htmlFor={`${id}-radius`}>
        <span>Redondeado <output>{settings.terminalRadius} px</output></span>
        <input id={`${id}-radius`} type="range" min="0" max="36" value={settings.terminalRadius} onChange={event => onChange({ terminalRadius: Number(event.currentTarget.value) })} />
      </label>
      <label className="design-slider" htmlFor={`${id}-margin`}>
        <span>Margen <output>{settings.terminalMargin} px</output></span>
        <input id={`${id}-margin`} type="range" min="0" max="24" value={settings.terminalMargin} onChange={event => onChange({ terminalMargin: Number(event.currentTarget.value) })} />
      </label>
      <label className="settings-toggle">
        <span className="setting-field-info"><span id={`${id}-border-label`}>Borde</span></span>
        <input type="checkbox" role="switch" className="settings-switch" checked={settings.terminalBorder} aria-labelledby={`${id}-border-label`} onChange={event => onChange({ terminalBorder: event.currentTarget.checked })} />
      </label>
    </div>

    <div className="settings-block settings-surface" data-setting="glass">
      <h4>Transparencias</h4>
      <label className="settings-toggle">
        <span className="setting-field-info"><span id={`${id}-glass-label`}>Efecto cristal</span><SettingInfo text={`Aplica un desenfoque suave en la cabecera del chat, la caja de mensaje y los menús.${windowMaterials.length ? " También permite elegir un fondo translúcido." : ""} Respeta la opción del sistema de reducir la transparencia.`} /></span>
        <input type="checkbox" role="switch" className="settings-switch" checked={settings.glass} aria-labelledby={`${id}-glass-label`} onChange={event => onChange({ glass: event.currentTarget.checked })} />
      </label>
      {windowMaterials.length > 0 && <>
        <h4 id={`${id}-material`}>Fondo de la ventana<SettingInfo text={IS_MAC
          ? "macOS difumina lo que hay detrás de la ventana. Baja la opacidad para ver más del escritorio."
          : "Mica y Acrílico los pinta Windows 11 detrás de la ventana. Baja la opacidad para ver más del fondo de escritorio. En Windows 10 la ventana sigue opaca."} /></h4>
        <div className="design-palette-grid design-material-grid" role="group" aria-labelledby={`${id}-material`}>
          {windowMaterials.map(material => <button key={material.id} type="button" disabled={!settings.glass && material.id !== "solid"}
            className={`design-frame${backdrop === material.id ? " selected" : ""}`}
            aria-pressed={backdrop === material.id} onClick={() => onChange({ windowBackdrop: material.id })}>
            <span className="design-choice-title">{material.name}{backdrop === material.id && <CheckIcon size={13} />}</span>
            <span className="design-choice-description">{material.description}</span>
          </button>)}
        </div>
        <label className="design-slider" htmlFor={`${id}-tint`}>
          <span>Opacidad <output>{settings.materialTint} %</output></span>
          <input id={`${id}-tint`} type="range" min="45" max="90" step="5" value={settings.materialTint} disabled={!settings.glass || backdrop === "solid"}
            onChange={event => onChange({ materialTint: Number(event.currentTarget.value) })} />
        </label>
      </>}
    </div>

    <div className="settings-block settings-surface" data-setting="motion">
      <h4>Movimiento</h4>
      <label className="settings-toggle">
        <span className="setting-field-info"><span id={`${id}-motion-label`}>Reducir animaciones</span></span>
        <input type="checkbox" role="switch" className="settings-switch" checked={settings.motion === "reduced"} aria-labelledby={`${id}-motion-label`} onChange={event => onChange({ motion: event.currentTarget.checked ? "reduced" : "system" })} />
      </label>
    </div>
    </>}
  </>;
}
