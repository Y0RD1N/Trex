import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import ts from "typescript";

const source = await readFile(new URL("../src/accentColor.ts", import.meta.url), "utf8");
const { outputText } = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext } });
const { normalizeHex, rgbToHsv, hsvToRgb, hsvToHsl, hslToHsv } = await import("data:text/javascript;base64," + Buffer.from(outputText).toString("base64"));

test("accent field accepts short or full hex and rejects partial and alpha values", () => {
  for (const text of ["ABC", "#abc", "aabbcc", "  #AabBcC  "]) assert.equal(normalizeHex(text), "#aabbcc");
  assert.equal(normalizeHex("#C31D8F"), "#c31d8f");
  for (const text of ["", "#", "#ab", "#f0b9", "#fffff", "#aabbccdd", "g12345", "#fff;"]) assert.equal(normalizeHex(text), null);
});

test("the hue bar matches the plane and both ends are red", () => {
  const stops = [[255, 0, 0], [255, 255, 0], [0, 255, 0], [0, 255, 255], [0, 0, 255], [255, 0, 255], [255, 0, 0]];
  stops.forEach((rgb, i) => {
    assert.deepEqual(hsvToRgb({ hue: 60 * i, saturation: 1, value: 1 }), rgb);
    assert.deepEqual(hsvToRgb(hslToHsv([60 * i, 100, 50])), rgb);
  });
  assert.deepEqual(hsvToRgb({ hue: 180, saturation: 0, value: 1 }), [255, 255, 255]);
  assert.deepEqual(hsvToRgb({ hue: 180, saturation: 1, value: 0 }), [0, 0, 0]);
});

test("switching between the plane, RGB and HSL does not change the chosen accent", () => {
  const levels = [0, 1, 15, 29, 63, 127, 128, 143, 195, 254, 255];
  for (const red of levels) for (const green of levels) for (const blue of levels) {
    const rgb = [red, green, blue];
    const hsv = rgbToHsv(rgb);
    assert.deepEqual(hsvToRgb(hsv), rgb);
    assert.deepEqual(hsvToRgb(hslToHsv(hsvToHsl(hsv))), rgb);
  }
});

test("grays retain the previous hue and black also keeps the position on the saturation axis", () => {
  const previous = { hue: 237, saturation: 0.75, value: 1 };
  assert.deepEqual(rgbToHsv([100, 100, 100], previous), { hue: 237, saturation: 0, value: 100 / 255 });
  assert.deepEqual(rgbToHsv([0, 0, 0], previous), { ...previous, value: 0 });
});
