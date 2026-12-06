export type SidebarMove = {
  kind: "project" | "session";
  sourceId: string;
  targetId: string;
  placement: "before" | "after";
};

/** Reordena una sección y conserva las posiciones de las demás. */
export function moveWithinGroup<T extends { id: string }, Group>(
  items: T[], move: SidebarMove, groupOf: (item: T) => Group,
): T[] {
  if (move.sourceId === move.targetId) return items;
  const source = items.find(item => item.id === move.sourceId);
  const target = items.find(item => item.id === move.targetId);
  if (!source || !target || groupOf(source) !== groupOf(target)) return items;

  const group = groupOf(source);
  const ordered = items.filter(item => groupOf(item) === group);
  const sourceIndex = ordered.indexOf(source);
  ordered.splice(sourceIndex, 1);
  const insertAt = ordered.indexOf(target) + (move.placement === "after" ? 1 : 0);
  if (insertAt === sourceIndex) return items;
  ordered.splice(insertAt, 0, source);
  let index = 0;
  return items.map(item => groupOf(item) === group ? ordered[index++] : item);
}
