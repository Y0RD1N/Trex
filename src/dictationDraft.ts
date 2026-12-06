import { insertDictated } from "./voice";
import type { TextSelection } from "./imageReferences";

export type LiveDraft = TextSelection & {
  segment: number | null;
  hypothesis: string;
  // Audio ya representado por las palabras que aceptó o corrigió la persona.
  accepted: string;
  preview: boolean;
  caret: number | null;
  // Una vista previa puede ocupar una selección que había escrito la persona.
  replaced: string;
};

export const startLiveDraft = (point: TextSelection): LiveDraft => ({
  start: point.start, end: point.end, segment: null, hypothesis: "", accepted: "", preview: false, caret: null, replaced: "",
});

function editRange(before: string, after: string) {
  let start = 0;
  while (start < before.length && start < after.length && before[start] === after[start]) start++;
  let end = before.length;
  let newEnd = after.length;
  while (end > start && newEnd > start && before[end - 1] === after[newEnd - 1]) { end--; newEnd--; }
  return { start, end, newEnd, delta: newEnd - end };
}

/** Mantiene el tramo anclado al editar alrededor. Una corrección dentro confía
 * en el texto visible y solo deja que las palabras siguientes sigan cambiando. */
export function editLiveDraft(live: LiveDraft | null, before: string, after: string): LiveDraft | null {
  if (!live || before === after) return live;
  const edit = editRange(before, after);
  if (edit.end <= live.start && !(edit.start === live.start && live.start === live.end)) {
    return { ...live, start: live.start + edit.delta, end: live.end + edit.delta,
      caret: live.caret === null ? null : live.caret + edit.delta };
  }
  if (edit.start > live.end || edit.start === live.end && edit.end > live.end && live.start !== live.end) return live;

  const end = edit.end <= live.end ? live.end + edit.delta : edit.newEnd;
  return { ...live, start: end, end, preview: false, caret: null, replaced: "", accepted: live.hypothesis || live.accepted };
}

const wordsOf = (text: string) => [...text.matchAll(/[\p{L}\p{M}\p{N}_]+/gu)]
  .map(match => ({ word: match[0].normalize("NFC").toLocaleLowerCase("es"), start: match.index! }));

function closeSpelling(first: string, second: string): boolean {
  if (first === second) return true;
  if (Math.min(first.length, second.length) < 5 || Math.abs(first.length - second.length) > 1) return false;
  let left = 0;
  while (left < first.length && left < second.length && first[left] === second[left]) left++;
  return first.slice(left + Number(first.length >= second.length)) === second.slice(left + Number(second.length >= first.length));
}

/** Whisper puede corregir o juntar palabras anteriores (por ejemplo Git Hub).
 * Alinea el texto ya aceptado con el prefijo nuevo y conserva las palabras que siguen. */
function continuation(accepted: string, text: string): string {
  const old = wordsOf(accepted);
  const next = wordsOf(text);
  if (!old.length) return text;
  if (!next.length) return "";
  const cost: number[][] = [Array.from({ length: next.length + 1 }, (_, column) => column * 3)];
  for (let row = 1; row <= old.length; row++) {
    const current = [row * 3];
    const word = old[row - 1].word;
    for (let column = 1; column <= next.length; column++) {
      const candidate = next[column - 1].word;
      let distance = Math.min(cost[row - 1][column] + 3, current[column - 1] + 3,
        cost[row - 1][column - 1] + (word === candidate ? 0 : 2));
      if (row > 1 && closeSpelling(old[row - 2].word + word, candidate)) distance = Math.min(distance, cost[row - 2][column - 1] + 1);
      if (column > 1 && closeSpelling(next[column - 2].word + candidate, word)) distance = Math.min(distance, cost[row - 1][column - 2] + 1);
      current.push(distance);
    }
    cost.push(current);
  }
  const last = cost[old.length];
  let consumed = Math.min(old.length, next.length);
  for (let index = 0; index < last.length; index++) {
    if (last[index] < last[consumed]) consumed = index;
  }
  const start = next[consumed]?.start;
  if (start === undefined) return "";
  const opening = /[¿¡(«“]+$/.exec(text.slice(0, start))?.[0] ?? "";
  return opening + text.slice(start);
}

function moveCaret(point: TextSelection, before: string, after: string): TextSelection {
  const { start, end, newEnd, delta } = editRange(before, after);
  const move = (position: number) => position <= start ? position
    : position >= end ? position + delta : Math.min(position, newEnd);
  return { start: move(point.start), end: move(point.end) };
}

export function applyLiveDraft(draft: string, live: LiveDraft | null, point: TextSelection,
  event: { kind: "partial" | "final"; segment: number; text: string }): { text: string; live: LiveDraft | null; selection: TextSelection } {
  if (live?.segment !== null && live?.segment !== undefined && event.segment < live.segment) {
    return { text: draft, live, selection: point };
  }
  const same = live && (live.segment === null || live.segment === event.segment);
  const range = same ? live : startLiveDraft(point);
  if (same && event.kind === "partial" && range.hypothesis === event.text) return { text: draft, live, selection: point };
  const spoken = continuation(range.accepted, event.text).trim();
  if (!spoken && !range.preview) {
    return { text: draft, live: event.kind === "final"
      ? { ...startLiveDraft(range), segment: event.segment + 1 }
      : { ...range, segment: event.segment, hypothesis: event.text }, selection: point };
  }
  const replaced = range.preview ? range.replaced : draft.slice(range.start, range.end);
  const next = spoken ? insertDictated(draft, range, spoken) : {
    text: draft.slice(0, range.start) + replaced + draft.slice(range.end),
    selection: { start: range.start, end: range.start + replaced.length },
  };
  const length = next.text.length - draft.length + range.end - range.start;
  const followsDictation = range.caret === null
    ? point.start === range.start && point.end === range.end
    : point.start === range.caret && point.end === range.caret;
  const selection = followsDictation ? next.selection : moveCaret(point, draft, next.text);
  return { text: next.text, selection, live: event.kind === "final"
    ? { ...startLiveDraft(next.selection), segment: event.segment + 1 } : {
    start: range.start, end: range.start + length, accepted: range.accepted,
    segment: event.segment, hypothesis: event.text, preview: !!spoken, caret: next.selection.start, replaced,
  } };
}
