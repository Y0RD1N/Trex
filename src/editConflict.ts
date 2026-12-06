export type EditConflict = { path: string; preview: string; truncated: boolean };

export function parseEditConflict(output: string | null): EditConflict[] {
  if (!output) return [];
  try {
    const { editConflict } = JSON.parse(output) as { editConflict?: unknown };
    if (!Array.isArray(editConflict)) return [];
    return editConflict.slice(0, 32).flatMap(row => row && typeof row.path === "string" && !!row.path
      && typeof row.preview === "string" ? [{ path: row.path, preview: row.preview, truncated: row.truncated === true }] : []);
  } catch { return []; }
}

export function conflictPreview(value: string): string {
  return value.split("\n").map(line => {
    if (line.startsWith("<<<<<<<<<<< ")) return "── Versión en disco ──";
    if (line.startsWith("||||||||||| ")) return "── Versión base ──";
    if (line.trimEnd() === "===========") return "── Parche propuesto ──";
    if (line.startsWith(">>>>>>>>>>> ")) return "";
    return line;
  }).join("\n").trimEnd();
}
