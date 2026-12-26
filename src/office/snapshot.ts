/** Traduce lo que la app ya sabe de cada chat a lo que pinta la oficina. Solo lee: no cambia ni guarda nada. */
import type { RemoteDetail, RemoteSession } from "../remoteProtocol";
import { sessionLabel } from "../sessionTitle";
import type { TabState } from "../types";
import { agentOf, type Agent, type Mood, type OfficeChat, type OfficeNeed } from "./building";

/** Textos que el puente ya recortó: no se puede decidir sobre algo que no se ve entero. */
const cut = (text: string, limit: number): boolean => text.length >= limit && text.endsWith("…");

export function needOf(session: RemoteSession, detail: RemoteDetail | null): OfficeNeed | null {
  const need = session.need;
  if (!need) return null;
  const pending = detail?.pending;
  if (need.kind !== "permission" || pending?.kind !== "permission" || pending.item !== need.item) return { kind: need.kind, item: null, label: need.label, full: null, command: false, note: null };
  const asked = pending.command ?? pending.detail ?? pending.target;
  const whole = asked && !cut(asked, pending.command ? 4000 : 1500);
  const changes = pending.added || pending.removed ? ` (+${pending.added} −${pending.removed})` : "";
  return { kind: "permission", item: need.item, label: need.label, command: !!pending.command, note: pending.description.trim() || null,
    full: whole ? `${pending.command ? "" : `${pending.verb} `}${asked}${changes}` : null };
}

/** El otro asistente de un chat de dos (plan y ejecución, o un equipo). */
export function partnerIn(tab: Pick<TabState, "kind" | "agentRoom" | "agentTeam">): Agent | null {
  const room = tab.agentRoom;
  if (room) return agentOf((room.active === "planner" ? room.executor : room.planner).agent.provider);
  const worker = tab.agentTeam?.workers[0];
  return worker ? agentOf(worker.agent.provider) : null;
}
/** Quién habla en un chat de dos es quien tiene el turno. */
const speaker = (tab: TabState): Agent => agentOf(tab.agentRoom ? tab.agentRoom[tab.agentRoom.active].agent.provider : tab.kind);

export type ChatSource = { tab: TabState; session: RemoteSession | null; detail: RemoteDetail | null; /** Ids de sus subagentes en marcha. */ children: readonly string[]; /** Terminó y aún no lo has abierto. */ unseen: boolean };

export function toOfficeChat({ tab, session, detail, children, unseen }: ChatSource): OfficeChat {
  // Los chats en modo terminal no publican resumen: su pestaña sabe si trabajan o preguntan.
  const status = session?.status ?? (tab.exited ? "exited" : tab.activity === "waiting" ? "needs" : tab.activity);
  const mood: Mood = status === "needs" ? "ask" : status === "working" ? "work" : status === "exited" || tab.exited ? "off" : unseen ? "done" : "idle";
  return {
    id: tab.id, project: tab.projectId, agent: speaker(tab), title: sessionLabel(tab), profile: tab.profileName ?? tab.subtitle, mood,
    activity: mood === "work" ? session?.activity ?? null : null,
    need: mood === "ask" && session ? needOf(session, detail) : null,
    tasks: { done: detail?.tasks.done ?? 0, total: detail?.tasks.total ?? 0 },
    updatedAt: session?.updatedAt || tab.createdAt,
    babies: mood === "work" ? children.map(id => `${tab.id}:${id}`) : [],
    partner: partnerIn(tab),
  };
}

/** Chat al que pertenece una sesión de coordinación: la suya, su cola o la de un miembro de su equipo. */
export const chatOfSession = (tabs: readonly TabState[], session: string): string | null =>
  tabs.find(tab => session === tab.id || session === `t-${tab.id}` || [tab.agentTeam?.id, tab.agentRoom?.id].some(id => id && session.replace(/^t-/, "").startsWith(`${id}-`)))?.id ?? null;
