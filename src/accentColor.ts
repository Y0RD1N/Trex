/** El plano del selector usa saturación y brillo de 0 a 1, y matiz en grados. */
export type Hsv = { hue: number; saturation: number; value: number };
type Channels = [number, number, number];

/** Acepta #abc y #aabbcc, con o sin almohadilla. */
export function normalizeHex(text: string): string | null {
  const match = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(text.trim());
  if (!match) return null;
  const digits = match[1].length === 3 ? match[1].replace(/./g, digit => digit + digit) : match[1];
  return "#" + digits.toLowerCase();
}

/** Un gris no tiene matiz y el negro tampoco tiene saturación. Al cruzarlos
 * se conserva la posición anterior para poder volver por el mismo camino. */
export function rgbToHsv([r, g, b]: Channels, previous?: Hsv): Hsv {
  const max = Math.max(r, g, b);
  const delta = max - Math.min(r, g, b);
  const sector = max === r ? (g - b) : max === g ? (b - r) + 2 * delta : (r - g) + 4 * delta;
  return {
    hue: delta ? (sector * 60 / delta + 360) % 360 : previous?.hue ?? 0,
    saturation: max ? delta / max : previous?.saturation ?? 0,
    value: max / 255,
  };
}

export function hsvToRgb({ hue, saturation, value }: Hsv): Channels {
  const sector = (hue % 360) / 60;
  const chroma = value * saturation;
  const x = chroma * (1 - Math.abs(sector % 2 - 1));
  const channels = [[chroma, x, 0], [x, chroma, 0], [0, chroma, x],
    [0, x, chroma], [x, 0, chroma], [chroma, 0, x]][Math.floor(sector)];
  return channels.map(c => Math.round((c + value - chroma) * 255)) as Channels;
}

/** Canales del editor HSL en grados y porcentajes. Solo se redondean al mostrarlos. */
export function hsvToHsl({ hue, saturation, value }: Hsv): Channels {
  const light = value * (1 - saturation / 2);
  const range = Math.min(light, 1 - light);
  return [hue, range ? (value - light) / range * 100 : 0, light * 100];
}

export function hslToHsv([hue, saturation, light]: Channels): Hsv {
  const value = (light + saturation / 100 * Math.min(light, 100 - light)) / 100;
  return { hue, saturation: value ? 2 * (1 - light / 100 / value) : 0, value };
}
