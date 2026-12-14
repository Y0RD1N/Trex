/** La ventana solo se aclara cuando el sistema confirma un fondo nativo. */
import { invoke, isTauri } from "@tauri-apps/api/core";
import { IS_MAC, IS_WINDOWS } from "./platform";
import { getThemeMode, onThemeChange } from "./theme";
import {
  glassActive, MAC_WINDOW_MATERIALS, systemReducesTransparency, WINDOW_MATERIALS, type WindowMaterial,
} from "./visualDesign";

export const windowMaterials = IS_MAC ? MAC_WINDOW_MATERIALS : IS_WINDOWS ? WINDOW_MATERIALS : [];
export const localBackdrop = (value: WindowMaterial): WindowMaterial =>
  windowMaterials.find(item => item.id === value)?.id ?? "solid";

let wanted = false;
let wantedMaterial: WindowMaterial = "solid";
let request = 0;
let requestedKey = "";
let subscribed = false;

const apply = async (): Promise<void> => {
  const root = document.documentElement;
  const glass = glassActive(wanted, systemReducesTransparency());
  root.dataset.glass = glass ? "on" : "off";
  const on = glass && wantedMaterial !== "solid" && isTauri();
  const followSystem = IS_MAC && root.dataset.appearance === "system";
  const key = on ? `${wantedMaterial}:${getThemeMode()}:${followSystem}` : "none";
  // Comparar con la última petición permite cancelar una vista previa aún en curso.
  if (key === requestedKey) return;
  requestedKey = key;
  const ticket = ++request;
  // Primero opaco: el marco no espera a que el sistema retire el material.
  if (!on) root.dataset.material = "none";
  if (!windowMaterials.length || !isTauri()) return;
  try {
    const material = await invoke<string>("set_window_material", {
      material: on ? wantedMaterial : "none",
      dark: getThemeMode() === "dark",
      followSystem,
    });
    if (ticket !== request) return;
    const applied = on && windowMaterials.some(item => item.id !== "solid" && item.id === material);
    root.dataset.material = applied ? material : "none";
    if (!applied) requestedKey = "none";
  } catch {
    if (ticket !== request) return;
    root.dataset.material = "none";
    requestedKey = "";
  }
};

/** Mantiene sincronizados la vista previa, el modo del sistema y la accesibilidad. */
export const syncWindowMaterial = (enabled: boolean, material: WindowMaterial): void => {
  wanted = enabled;
  wantedMaterial = localBackdrop(material);
  if (!subscribed) {
    subscribed = true;
    onThemeChange(() => { void apply(); });
    window.matchMedia("(prefers-reduced-transparency: reduce)").addEventListener("change", () => { void apply(); });
  }
  void apply();
};
