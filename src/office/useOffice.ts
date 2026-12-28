import { useEffect, useRef, useState } from "react";
import { accountPeaks, usageProfiles } from "../accountUsageStore";
import { gitProjectStatus } from "../api";
import { coordinationHub, type PeerBoard } from "../coordination";
import { nativeSubagents } from "../nativeSubagents";
import { projectRequestsStore } from "../projectRequests";
import { remoteBridge } from "../remoteBridge";
import type { RemoteDetail } from "../remoteProtocol";
import { sessionLabel } from "../sessionTitle";
import type { AgentNotice, Project, TabState } from "../types";
import type { OfficeChat } from "./building";
import { chatOfSession, toOfficeChat } from "./snapshot";

export type ProjectChanges = { project: string; name: string; files: number; ahead: number };
export type OfficeData = {
  chats: OfficeChat[];
  terminals: { id: string; project: string; title: string }[];
  /** La cuenta que más plan ha gastado. */
  usage: { name: string; percent: number } | null;
  /** Null hasta que se consultan los repositorios. */
  changes: ProjectChanges[] | null;
};
export type OfficeMail = { id: string; from: string; to: string };

const READ_MS = 700;
/** El detalle de un chat (tareas) se recalcula como mucho cada tanto mientras escribe. */
const DETAIL_MS = 2500;
const GIT_MS = 60_000;
/** Un mensaje más viejo que esto ya había llegado cuando se abrió la oficina. */
const FRESH_MS = 12_000;

type Input = { tabs: readonly TabState[]; /** Todos, se vean o no: enseñar uno no obliga a leerlo de nuevo. */ projects: readonly Project[]; notices: readonly AgentNotice[]; general: (id: string) => boolean; /** Última vez que el chat estuvo a la vista. */ seenAt: (tab: string) => number };
type Cached = { at: number; updatedAt: number; item: string | null; detail: RemoteDetail | null };

function read({ tabs, notices, seenAt }: Input, details: Map<string, Cached>): Omit<OfficeData, "changes"> {
  const sessions = new Map(remoteBridge.sessions().map(session => [session.id, session]));
  const now = Date.now();
  const unseen = new Set(notices.filter(notice => notice.kind === "ready" && !notice.read && notice.createdAt > seenAt(notice.tabId)).map(notice => notice.tabId));
  const chats = tabs.filter(tab => tab.kind !== "shell").map(tab => {
    const session = sessions.get(tab.id) ?? null;
    let cached = details.get(tab.id);
    const item = session?.need?.item ?? null;
    if (session && (!cached || cached.item !== item || cached.updatedAt !== session.updatedAt && now - cached.at > DETAIL_MS)) {
      cached = { at: now, updatedAt: session.updatedAt, item, detail: remoteBridge.detailOf(tab.id) };
      details.set(tab.id, cached);
    }
    const children = nativeSubagents(tab.id).getSnapshot().filter(child => child.status === "starting" || child.status === "running" || child.status === "waiting").map(child => child.id);
    return toOfficeChat({ tab, session, detail: cached?.detail ?? null, children, unseen: unseen.has(tab.id) });
  });
  const peak = accountPeaks(usageProfiles(), now).sort((a, b) => b.percent - a.percent)[0];
  const usage = peak ? { name: peak.profile.name, percent: Math.round(peak.percent) } : null;
  return { chats, usage, terminals: tabs.filter(tab => tab.kind === "shell" && !tab.exited).map(tab => ({ id: tab.id, project: tab.projectId, title: sessionLabel(tab) })) };
}

/**
 * Lo que ocurre en la app, leído a intervalos mientras la oficina está a la vista. No arranca
 * asistentes ni lee cuentas: usa lo último que ya se sabía.
 */
export function useOffice(input: Input, onMail: (mail: OfficeMail) => void): OfficeData {
  const latest = useRef(input); latest.current = input;
  const mail = useRef(onMail); mail.current = onMail;
  const details = useRef(new Map<string, Cached>());
  const [data, setData] = useState(() => read(input, details.current));
  const [changes, setChanges] = useState<ProjectChanges[] | null>(null);

  useEffect(() => {
    let shown = "";
    const refresh = (): void => {
      if (document.hidden) return;
      const next = read(latest.current, details.current);
      const key = JSON.stringify(next);
      if (key === shown) return;
      shown = key;
      setData(next);
    };
    refresh();
    const timer = setInterval(refresh, READ_MS);
    document.addEventListener("visibilitychange", refresh);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", refresh); };
  }, [input.tabs, input.notices]);

  // Mensajes entre chats: los del registro de cada proyecto y los encargos entre proyectos.
  useEffect(() => {
    const seen = new Set<string>(), started = Date.now();
    const deliver = (id: string, from: string, to: string | undefined, at: number): void => {
      if (seen.has(id)) return;
      seen.add(id);
      if (!to || at < started - FRESH_MS || document.hidden) return;
      const { tabs } = latest.current;
      const source = chatOfSession(tabs, from), target = chatOfSession(tabs, to);
      if (source && target && source !== target) mail.current({ id, from: source, to: target });
    };
    const stop = coordinationHub.observe((board: PeerBoard) => {
      for (const note of board.notes) if (note.kind === "message") deliver(note.id, note.from, note.to ?? undefined, note.at);
    });
    // Los que ya estaban abiertos no se repiten; de ahí en adelante, cada entrega y cada respuesta.
    for (const request of projectRequestsStore.get()) { seen.add(request.id); if (request.status === "answered") seen.add(`${request.id}:back`); }
    const requests = projectRequestsStore.subscribe(() => {
      for (const request of projectRequestsStore.get()) {
        if (request.toSession) deliver(request.id, request.fromSession, request.toSession, Date.now());
        if (request.toSession && request.status === "answered") deliver(`${request.id}:back`, request.toSession, request.fromSession, Date.now());
      }
    });
    return () => { stop(); requests(); };
  }, []);

  const open = [...new Set(input.tabs.map(tab => tab.projectId))].sort().join("\n");
  useEffect(() => {
    let cancelled = false, timer: ReturnType<typeof setTimeout> | undefined;
    const scan = async (): Promise<void> => {
      if (!document.hidden) {
        const found: ProjectChanges[] = [];
        for (const project of latest.current.projects) {
          if (latest.current.general(project.id) || !open.split("\n").includes(project.id)) continue;
          // Una carpeta sin repositorio no tiene nada que llevar a main.
          const status = await gitProjectStatus(project.path).catch(() => null);
          if (cancelled) return;
          if (status && (status.totalFiles || status.ahead)) found.push({ project: project.id, name: project.name, files: status.totalFiles, ahead: status.ahead });
        }
        setChanges(previous => JSON.stringify(previous) === JSON.stringify(found) ? previous : found);
      }
      timer = setTimeout(() => void scan(), GIT_MS);
    };
    void scan();
    return () => { cancelled = true; clearTimeout(timer); };
  }, [open]);

  return { ...data, changes };
}
