/** Lo que decide si este móvil puede recibir avisos (ver `notices.ts`). */

/** Por qué no puede haber avisos en este navegador; vacío si puede. */
export function whyNot(page: { secure: boolean; push: boolean; iphone: boolean; standalone: boolean }): string {
  if (!page.secure) return "Los avisos necesitan HTTPS. Con Tailscale, activa «Publicar con HTTPS» en el equipo y abre la dirección https.";
  if (page.push) return "";
  if (page.iphone && !page.standalone) return "En el iPhone, toca Compartir › Añadir a pantalla de inicio y abre trex desde ahí para activar los avisos.";
  return "Este navegador no admite avisos con la app cerrada.";
}

export function sameKey(used: ArrayBuffer | null | undefined, key: string): boolean {
  if (!used) return false;
  const text = btoa(String.fromCharCode(...new Uint8Array(used))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  return text === key;
}
