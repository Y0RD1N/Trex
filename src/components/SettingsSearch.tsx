import { useId, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { IS_WINDOWS, IS_MAC } from "../platform";
import { searchSettings, type SettingResult } from "../settingsNavigation";
import { SearchIcon } from "./Icons";

export default function SettingsSearch({
  inputRef,
  onPick,
}: {
  inputRef: RefObject<HTMLInputElement | null>;
  onPick: (result: SettingResult) => void;
}) {
  const id = useId();
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [focused, setFocused] = useState(false);
  const results = searchSettings(query, IS_WINDOWS);
  const open = focused && !!query.trim();
  const selected = results[index];
  const activeId = open && selected ? `${id}-${index}` : undefined;
  useLayoutEffect(() => {
    if (activeId) document.getElementById(activeId)?.scrollIntoView({ block: "nearest" });
  }, [activeId, query]);

  return (
    <div className="settings-search">
      <SearchIcon size={16} />
      <input
        ref={inputRef}
        type="text"
        autoComplete="off"
        placeholder="Buscar ajuste"
        aria-label="Buscar ajuste"
        role="combobox"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        aria-activedescendant={activeId}
        aria-autocomplete="list"
        aria-keyshortcuts="Control+k Meta+k"
        value={query}
        onFocus={() => setFocused(true)}
        onBlur={() => {
          setFocused(false);
          setQuery("");
          setIndex(0);
        }}
        onChange={(event) => {
          setQuery(event.target.value);
          setIndex(0);
        }}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing) return;
          if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            if (query) {
              setQuery("");
              setIndex(0);
            } else event.currentTarget.blur();
          } else if (open && selected) {
            if (event.key === "Enter") {
              event.preventDefault();
              onPick(selected);
            }
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              event.preventDefault();
              setIndex((index + (event.key === "ArrowDown" ? 1 : -1) + results.length) % results.length);
            }
          }
        }}
      />
      {!query && <kbd>{IS_MAC ? "⌘ K" : "Ctrl K"}</kbd>}
      {open && (
        <div className="settings-results" role="listbox" id={id} aria-label="Ajustes encontrados">
          {results.map((result, n) => (
            <div
              key={n}
              role="option"
              id={`${id}-${n}`}
              aria-selected={n === index}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => onPick(result)}
            >
              <strong>{result.label}</strong>
              {result.path && <small>{result.path}</small>}
            </div>
          ))}
          {!results.length && (
            <div role="option" aria-disabled="true" aria-selected="false">
              Sin resultados
            </div>
          )}
        </div>
      )}
    </div>
  );
}

// Las capacidades del equipo llegan después de montar la vista. Solo se espera
// mientras siga activa esta búsqueda, sin consultar proveedores al escribir.
export function useSettingTarget(content: RefObject<HTMLDivElement | null>, result: SettingResult | null) {
  const marker = useRef<HTMLElement | null>(null);
  useLayoutEffect(() => {
    if (!result || !content.current) return;
    const panel = content.current.querySelector<HTMLElement>(".settings-page:not([hidden])");
    if (!panel) return;
    const reveal = () => {
      const target = result.target ? panel.querySelector<HTMLElement>(`[data-setting="${result.target}"]`) : panel;
      if (!target) return false;
      const details = target.closest("details");
      if (details) details.open = true;
      panel.focus({ preventScroll: true });
      if (target === panel && content.current) content.current.scrollTop = 0;
      else {
        target.scrollIntoView({ block: "center" });
        target.classList.add("settings-found");
        marker.current = target;
      }
      return true;
    };
    const observer = new MutationObserver(() => {
      if (reveal()) observer.disconnect();
    });
    if (!reveal()) {
      panel.focus({ preventScroll: true });
      observer.observe(panel, { childList: true, subtree: true });
    }
    const clear = () => {
      observer.disconnect();
      marker.current?.classList.remove("settings-found");
      marker.current = null;
    };
    const timer = window.setTimeout(clear, 3000);
    return () => {
      window.clearTimeout(timer);
      clear();
    };
  }, [content, result]);
}
