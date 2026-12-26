/** Rótulos con la letra de píxeles: qué se puede escribir y cuánto cabe. */
export type Glyphs = Record<string, readonly number[]>;

/** Cambia lo que la letra no tiene por lo más parecido («Ó» por «O»). Lo que no se puede escribir se omite. */
export function writable(text: string, glyphs: Glyphs): string {
  let out = "";
  for (const char of text.normalize("NFC").replace(/\s+/g, " ").trim()) {
    if (glyphs[char]) { out += char; continue; }
    const plain = char.normalize("NFD")[0];
    if (glyphs[plain]) out += plain;
    else if (glyphs[plain.toUpperCase()]) out += plain.toUpperCase();
  }
  return out.replace(/ {2,}/g, " ").trim();
}

export const textWidth = (text: string, glyphs: Glyphs): number =>
  [...text].reduce((sum, char) => sum + (glyphs[char]?.[1] ?? 0) + 1, 0) - (text ? 1 : 0);

/** Recorta con puntos suspensivos hasta que quepa en `max` píxeles. */
export function fitText(text: string, glyphs: Glyphs, max: number): string {
  let line = writable(text, glyphs);
  if (textWidth(line, glyphs) <= max) return line;
  while (line && textWidth(`${line}…`, glyphs) > max) line = line.slice(0, -1).trimEnd();
  return `${line}…`;
}
