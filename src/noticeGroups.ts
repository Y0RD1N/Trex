import type { ChatItem } from "./chatState";
import type { ChatAttribution } from "./chatTasks";
import { peerNotice, peerNoteParts, peerTurnNotes, type PeerNoticeView, type PeerClaim } from "./coordination";

type Conflict = Extract<PeerNoticeView, { kind: "conflict" }>;
export type FileNotice = { path: string; notes: { raw: string; view: Conflict }[] };
export type PeerFiles = { label: string; files: Map<string, FileNotice>; reserved: number };
export type FileGroup = { directory: string; files: FileNotice[] };

/** Use exact paths: two files can have the same basename or differ only in case. */
export function peerSections(notes: readonly string[]) {
  const messages: Extract<PeerNoticeView, { kind: "message" }>[] = [];
  const peers = new Map<string, PeerFiles>();
  const other: string[] = [];
  for (const raw of notes) {
    const view = peerNotice(raw);
    if (!view) { other.push(raw); continue; }
    if (view.kind === "message") { messages.push(view); continue; }
    let peer = peers.get(view.label);
    if (!peer) {
      peer = { label: view.label, files: new Map(), reserved: 0 };
      peers.set(view.label, peer);
    }
    let file = peer.files.get(view.path);
    if (!file) {
      file = { path: view.path, notes: [] };
      peer.files.set(view.path, file);
    }
    if (view.claimed && !file.notes.some(n => n.view.claimed)) peer.reserved++;
    file.notes.push({ raw, view });
  }
  return { messages, peers: [...peers.values()], other };
}

export function fileGroups(peer: PeerFiles): FileGroup[] {
  const groups = new Map<string, FileNotice[]>();
  const singles: FileNotice[] = [];
  for (const file of peer.files.values()) {
    const dir = file.path.slice(0, Math.max(file.path.lastIndexOf("/"), file.path.lastIndexOf("\\")) + 1);
    if (!dir) { singles.push(file); continue; }
    const list = groups.get(dir) ?? [];
    list.push(file);
    groups.set(dir, list);
  }
  const rows: FileGroup[] = [];
  for (const [directory, files] of groups) {
    if (files.length > 1) rows.push({ directory, files });
    else singles.push(...files);
  }
  rows.sort((a, b) => b.files.length - a.files.length);
  return rows.concat(singles.map(file => ({ directory: "", files: [file] })));
}

export function reservationGroups(claims: readonly PeerClaim[]) {
  const groups = new Map<string, PeerClaim[]>();
  for (const claim of claims) {
    // Same reason and deadline are shared only for reservations made together.
    const key = JSON.stringify([claim.kind, claim.reason, claim.expires]);
    const group = groups.get(key) ?? [];
    group.push(claim);
    groups.set(key, group);
  }
  return [...groups].map(([key, claims]) => ({ key, claims, first: claims[0] }));
}

type Notice = Extract<ChatItem, { kind: "notice" }>;
export type NoticeRow =
  | { kind: "peer"; notes: string[]; at?: number }
  | { kind: "connections"; names: Set<string>; originals: string[] }
  | { kind: "standard"; item: Notice; count: number };

const providers: Record<string, string> = {
  trex_apps: "Aplicaciones", trex_a11y: "Accesibilidad", trex_images: "Imágenes con Codex",
  trex_chrome: "Navegador", trex_coordination: "Coordinación", trex_desktop: "Escritorio",
};
function connectionNames(text: string): string[] | null {
  const list = /^No se pudieron conectar algunos servidores MCP: (.+)\.$/.exec(text);
  if (list) return list[1].split(", ").map(name => Object.prototype.hasOwnProperty.call(providers, name) ? providers[name] : name);
  if (/^El control por accesibilidad \(experimental\) no (se activó|pudo conectarse)/.test(text)) return ["Accesibilidad"];
  if (/^Las aplicaciones \(.+?\) no se activaron en este chat/.test(text)) return ["Aplicaciones"];
  if (/^(La coordinación con las otras sesiones del proyecto no está disponible|No se pudo conectar la coordinación con las otras sesiones)/.test(text)) return ["Coordinación"];
  return null;
}

/**
 * A projection indexed like the visible window. Never rewrite history, tool indices or
 * the note payload delivered to agents. A null slot has already been represented.
 */
export function noticeLayout(items: readonly ChatItem[], labels?: Record<string, ChatAttribution>, target?: string | null) {
  const slots = new Map<number, NoticeRow | null>();
  const live = new Set<string>();
  let previous: NoticeRow | undefined;
  let author: ChatAttribution | undefined;
  for (let index = 0; index < items.length; index++) {
    const item = items[index];
    const current = labels?.[item.id];
    if (current?.memberId !== author?.memberId || current?.label !== author?.label || item.id === target) {
      previous = undefined;
      live.clear();
    }
    author = current;
    const wake = item.kind === "user" ? peerTurnNotes(item.text) : null;
    if (item.kind === "user" && !wake) live.clear();
    if (item.kind !== "notice" && item.kind !== "user") {
      // Background tool progress can separate consecutive reports from one edit.
      if (previous?.kind !== "peer" || (item.kind !== "tool" && item.kind !== "thinking")
        || (item.kind === "tool" && item.status === "error")) previous = undefined;
      continue;
    }
    if (item.kind === "user" && !wake) { previous = undefined; continue; }

    const single = item.kind === "notice" && item.tone !== "error" ? peerNotice(item.text) : null;
    if (wake || single) {
      const notes: string[] = [];
      for (const raw of wake ?? [item.text]) {
        const view = single ?? peerNotice(raw);
        if (view?.kind === "conflict") {
          // The clock prefix advances between live display and the automatic wake.
          const key = peerNoteParts(raw).text;
          if (wake && live.has(key)) continue;
          if (!wake) live.add(key);
        }
        notes.push(raw);
      }
      if (wake) live.clear();
      const at = item.kind === "user" ? item.at : undefined;
      if (previous?.kind === "peer" && !wake && single?.kind === "conflict") {
        previous.notes.push(...notes);
        slots.set(index, null);
      } else if (notes.length) {
        previous = { kind: "peer", notes, at };
        slots.set(index, previous);
      } else slots.set(index, null);
      // The next incoming message has its own sender and clock.
      if (wake || single?.kind === "message") previous = undefined;
    } else if (item.kind === "notice") {
      const names = item.tone === "warn" ? connectionNames(item.text) : null;
      if (names) {
        if (previous?.kind !== "connections") {
          previous = { kind: "connections", names: new Set(), originals: [] };
          slots.set(index, previous);
        } else slots.set(index, null);
        for (const name of names) previous.names.add(name);
        if (!previous.originals.includes(item.text)) previous.originals.push(item.text);
      } else if (previous?.kind === "standard" && previous.item.tone === item.tone && previous.item.text === item.text) {
        previous.count++;
        slots.set(index, null);
      } else {
        previous = { kind: "standard", item, count: 1 };
        slots.set(index, previous);
      }
    }
    if (item.id === target) previous = undefined;
  }
  return slots;
}
