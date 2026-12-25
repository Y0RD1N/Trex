import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import ts from "typescript";

const pureModule = async path => {
  const source = await readFile(new URL(path, import.meta.url), "utf8");
  const { outputText } = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext } });
  return import(`data:text/javascript;base64,${Buffer.from(outputText).toString("base64")}`);
};
const { normalizeDesign, CHAT_WELCOMES, matchingFrame, reducedMotion, glassActive, matchingTone, TONE_PRESETS, DEFAULT_SURFACE_HUE, DEFAULT_SURFACE_TINT } = await pureModule("../src/visualDesign.ts");
const { PALETTES, MONOCHROME_UI, BASE_TONE, paletteFor, paletteTokens, toneUi, contrastRatio, accentSurfaces } = await pureModule("../src/palettes.ts");
const { projectSections } = await pureModule("../src/sidebarGroups.ts");

test("the empty chat style defaults to Horizonte and preserves every user choice", () => {
  assert.equal(normalizeDesign({ chatWelcome: "invalid" }).chatWelcome, "horizon");
  assert.equal(normalizeDesign({ chatWelcome: null }).chatWelcome, "horizon");
  for (const { id } of CHAT_WELCOMES) {
    assert.equal(normalizeDesign({ chatWelcome: id }).chatWelcome, id);
  }
});

test("old and malformed preferences preserve a usable terminal frame", () => {
  assert.deepEqual(normalizeDesign({}), { chatWelcome:"horizon",colorScheme:"trex",terminalRadius:22,terminalMargin:12,terminalBorder:true,autoHideScrollbars:true,motion:"system",glass:false,windowBackdrop:"solid",materialTint:60,surfaceHue:40,surfaceTint:100 });
  assert.equal(normalizeDesign({autoHideScrollbars:false}).autoHideScrollbars, false);
  assert.equal(normalizeDesign({autoHideScrollbars:"false"}).autoHideScrollbars, true);
  for (const value of [null, "12", NaN, Infinity]) {
    const settings = normalizeDesign({ terminalRadius:value,terminalMargin:value,colorScheme:value,terminalBorder:value,motion:value,glass:value,windowBackdrop:value,materialTint:value });
    assert.equal(settings.glass,false);
    assert.equal(settings.windowBackdrop,"solid");
    assert.equal(settings.materialTint,60);
    assert.equal(settings.terminalRadius,22);
    assert.equal(settings.terminalMargin,12);
    assert.equal(settings.colorScheme,"trex");
    assert.equal(settings.terminalBorder,true);
  }
  assert.equal(normalizeDesign({terminalRadius:-1}).terminalRadius,0);
  assert.equal(normalizeDesign({terminalMargin:100}).terminalMargin,24);
  assert.equal(normalizeDesign({terminalRadius:100}).terminalRadius,36);
  assert.equal(matchingFrame(normalizeDesign({})),"comfortable");
  assert.equal(matchingFrame(normalizeDesign({terminalRadius:0})),null);
  assert.equal(normalizeDesign({glass:true}).glass,true);
  for (const backdrop of ["solid","mica","mica-alt","acrylic","vibrancy","vibrancy-strong","liquid-glass"]) assert.equal(normalizeDesign({windowBackdrop:backdrop}).windowBackdrop,backdrop);
  assert.equal(normalizeDesign({windowMaterial:"mica-alt"}).windowBackdrop,"solid","the old key never brings back the material");
  assert.equal(normalizeDesign({materialTint:5}).materialTint,45,"never see-through enough to lose the text");
  assert.equal(normalizeDesign({materialTint:100}).materialTint,90);
});

test("transparencies follow the setting and the system's reduce-transparency preference", () => {
  assert.equal(glassActive(true,false),true);
  assert.equal(glassActive(undefined,false),true,"on by default");
  assert.equal(glassActive(false,false),false);
  assert.equal(glassActive(true,true),false,"the system can always turn it off");
});

const luminance = hex => {
  const channels = hex.slice(1).match(/../g).map(value=>parseInt(value,16)/255).map(value=>value<=0.04045?value/12.92:((value+0.055)/1.055)**2.4);
  return channels[0]*0.2126+channels[1]*0.7152+channels[2]*0.0722;
};
const contrast = (a,b) => { const x=luminance(a),y=luminance(b);return (Math.max(x,y)+.05)/(Math.min(x,y)+.05); };

test("every palette has readable text and meaningful ANSI colors in light and dark", () => {
  const semantic = ["red","green","yellow","blue","magenta","cyan","brightRed","brightGreen","brightYellow","brightBlue","brightMagenta","brightCyan"];
  for (const palette of PALETTES) for (const mode of ["dark","light"]) {
    const v=palette[mode];
    assert.ok(contrast(v.ui.text,v.ui.app)>=4.5,`${palette.id}/${mode}: UI text`);
    assert.ok(contrast(v.ui.muted,v.ui.sidebar)>=4.5,`${palette.id}/${mode}: muted text`);
    assert.ok(contrast(v.ui.dim,v.ui.sidebar)>=4.5,`${palette.id}/${mode}: captions`);
    assert.ok(contrast(v.terminal.foreground,v.terminal.background)>=4.5,`${palette.id}/${mode}: terminal text`);
    for (const color of semantic) assert.ok(contrast(v.terminal[color],v.terminal.background)>=4.5,`${palette.id}/${mode}: ${color}`);
    assert.equal(paletteTokens(v)["--term-bg"],v.terminal.background);
    assert.ok(v.terminal.selectionBackground && v.terminal.selectionInactiveBackground);
  }
  assert.equal(paletteFor("unknown").id,"trex");
});

test("stored palette choices keep a warm earth interface and distinct terminal colors", () => {
  assert.deepEqual(PALETTES.map(palette => palette.id), ["trex", "ocean", "forest", "rose"]);
  for (const mode of ["light", "dark"]) {
    const expected = PALETTES[0][mode].ui;
    for (const palette of PALETTES) {
      assert.deepEqual(palette[mode].ui, expected, `${palette.id}: a terminal preset cannot tint the interface`);
      for (const [token, value] of Object.entries(palette[mode].ui)) {
        const [r, g, b] = value.slice(1).match(/../g).map(channel => parseInt(channel, 16));
        assert.ok(r >= g && g >= b, `${palette.id}/${mode}/${token} must remain a warm earth tone (red >= green >= blue)`);
      }
    }
    assert.equal(new Set(PALETTES.map(palette => palette[mode].terminal.red)).size, 4, "ANSI preset choices remain available");
  }
});

test("favorite project sections preserve identities and each section's order", () => {
  const projects=[{id:"a"},{id:"b",favorite:true},{id:"c",favorite:true},{id:"d"}];
  const sections=projectSections(projects);
  assert.deepEqual(sections.map(section=>section.projects.map(p=>p.id)),[["b","c"],["a","d"]]);
  assert.equal(sections[0].projects[0],projects[1]);
  assert.deepEqual(projects.map(p=>p.id),["a","b","c","d"]);
  assert.deepEqual(projectSections([]),[]);
});

// --- Design tokens and stylesheet invariants ---------------------------------
const tokensCss = await readFile(new URL("../src/tokens.css", import.meta.url), "utf8");
const themeBlock = theme => {
  const start = tokensCss.indexOf(theme === "dark" ? ':root[data-theme="dark"] {' : ':root[data-theme="light"] {');
  return tokensCss.slice(start, tokensCss.indexOf("\n  }", start));
};
const tokenValue = (block, name) => block.match(new RegExp(`${name}:\\s*(#[0-9a-f]{6})\\b`, "i"))?.[1];
const stylesheets = async () => {
  const { readdir } = await import("node:fs/promises");
  const dirs = ["../src/", "../src/components/", "../src/components/chat/"];
  const files = [];
  for (const dir of dirs) for (const name of await readdir(new URL(dir, import.meta.url))) if (name.endsWith(".css")) files.push(dir + name);
  return Promise.all(files.map(async file => ({ file, css: (await readFile(new URL(file, import.meta.url), "utf8")).replace(/\/\*[\s\S]*?\*\//g, "") })));
};

test("design tokens define readable semantic states in both themes, distinct from the surfaces", () => {
  for (const theme of ["dark", "light"]) {
    const block = themeBlock(theme);
    const surface = tokenValue(block, "--bg-surface"), app = tokenValue(block, "--bg-app");
    assert.ok(surface && app, `${theme}: surfaces`);
    for (const state of ["ok", "warn", "danger", "info"]) {
      for (const suffix of ["", "-text", "-bg", "-border"]) assert.match(block, new RegExp(`--${state}${suffix}:`), `${theme}: --${state}${suffix}`);
      const text = tokenValue(block, `--${state}-text`);
      assert.ok(contrast(text, surface) >= 4.5, `${theme}: --${state}-text on surfaces`);
      assert.ok(contrast(text, app) >= 4.5, `${theme}: --${state}-text on the app background`);
    }
    assert.ok(contrast("#ffffff", tokenValue(block, "--danger-solid")) >= 4.5, `${theme}: destructive buttons keep white text readable`);
  }
  const scale = ["--fs-xs: 11px", "--fs-sm: 12px", "--fs-md: 13px", "--fs-base: 14px", "--fs-lg: 16px", "--fs-xl: 20px"];
  for (const step of scale) assert.ok(tokensCss.includes(step), step);
  for (const name of ["--radius-sm", "--radius-md", "--radius-lg", "--radius-xl", "--sp-1", "--sp-8", "--shadow-1", "--shadow-4",
    "--z-dropdown", "--z-modal", "--z-toast", "--z-tooltip"]) assert.match(tokensCss, new RegExp(`${name}:`), name);
  // Former names stay available for components that still use them.
  for (const alias of ["--r-control", "--radius-control", "--surface-panel", "--shadow-pop", "--accent-ink"]) assert.match(tokensCss, new RegExp(`${alias}:`), alias);
});

test("stylesheets use one theme layer: no specificity chains, stray blur or text below 11px", async () => {
  for (const { file, css } of await stylesheets()) {
    if (!file.endsWith("tokens.css")) assert.doesNotMatch(css, /:root\[data-theme\]/, `${file}: theme values belong in tokens.css`);
    // The blur lives in glass.css only, behind its switch (see the next test).
    if (!file.endsWith("/glass.css")) assert.doesNotMatch(css, /backdrop-filter\s*:\s*(?!none)/, `${file}: backdrop blur creates extra compositing layers`);
    for (const match of css.matchAll(/font(?:-size)?\s*:[^;{}]*?(\d+(?:\.\d+)?)px/g)) {
      assert.ok(Number(match[1]) >= 11, `${file}: ${match[0].trim()} is below the 11px minimum`);
    }
  }
});

test("glass stays behind its switch, on small floating surfaces, and readable", async () => {
  const glass = (await readFile(new URL("../src/glass.css", import.meta.url), "utf8")).replace(/\/\*[\s\S]*?\*\//g, "");
  const rules = [...glass.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, selector, body]) => ({ selector: selector.trim(), body }));
  assert.ok(rules.length > 0);
  for (const { selector, body } of rules) {
    assert.match(selector, /^:root\[data-(glass="on"\]|material)/, `${selector}: every rule waits for its attribute`);
    if (/backdrop-filter/.test(body)) assert.match(selector, /^:root\[data-glass="on"\]/, `${selector}: blur only with the glass switch`);
    if (/data-material/.test(selector)) assert.doesNotMatch(body, /backdrop-filter/, "the material is drawn by the system, not by CSS");
    // Any material counts, but "none" (or no answer from Tauri yet) never clears the frame.
    if (/^:root\[data-material\]/.test(selector)) assert.match(selector, /^:root\[data-material\]:not\(\[data-material="none"\]\)/, selector);
  }
  const blurred = rules.filter(rule => /backdrop-filter/.test(rule.body));
  assert.ok(blurred.length <= 5, "a handful of blurred layers, not the whole interface");
  for (const { selector } of blurred) assert.doesNotMatch(selector, /\.(chat-thread|chat-scroll|terminal-host|terminals|sidebar)\b(?!-)/, `${selector}: large or scrolling areas stay opaque`);
  // WebView2 does not paint the blur on pseudo-elements: always on the element.
  for (const { selector } of blurred) assert.doesNotMatch(selector, /::?(before|after)/, `${selector}: blur on the element itself`);
  assert.ok(blurred.some(rule => /\.chat-dock\s*$/.test(rule.selector)), "the composer is glass");
  // Suggestions open inside the composer: a blur there would only see the composer.
  for (const { selector } of blurred) assert.doesNotMatch(selector, /\.chat-suggest\b/);
  // The veils over the thread are never blurred (no full-width blur on scroll). Over the
  // material an opaque veil shows as a dark band, so there the thread fades with a mask.
  const veils = rules.filter(rule => /\.chat::before/.test(rule.selector));
  for (const { selector, body } of veils) {
    assert.match(selector, /^:root\[data-material\]/, "the veil only goes away over the material");
    assert.match(body, /content:\s*none/);
  }
  assert.ok(rules.some(rule => /^:root\[data-material\].*\.chat-scroll$/.test(rule.selector) && /mask-image/.test(rule.body)), "the thread fades with a mask over the material");
  // Glass surfaces keep most of their opaque color so text stays readable.
  const glassTokens = [...glass.matchAll(/--glass-[a-z]+:\s*color-mix\(in srgb, var\(--bg-[a-z]+\) (\d+)%, transparent\)/g)];
  assert.equal(glassTokens.length, 2);
  for (const [, percent] of glassTokens) assert.ok(Number(percent) >= 72, `${percent}% is too see-through`);
  // The window always keeps a graphite tint over the material, set by the user.
  assert.match(glass, /\.app \{\s*background: color-mix\(in srgb, var\(--bg-app\) var\(--material-tint, \d+%\), transparent\);/);
  // Each theme defines the layers that sit on the Windows material.
  for (const theme of ["dark", "light"]) for (const token of ["--material-layer"]) {
    assert.match(themeBlock(theme), new RegExp(`${token}:`), `${theme}: ${token}`);
  }
  const main = await readFile(new URL("../src/main.tsx", import.meta.url), "utf8");
  assert.match(main, /import "\.\/glass\.css";/);
});

test("the welcome artwork inherits the live accent, including its thumbnails", async () => {
  const css = await readFile(new URL("../src/components/chat/ChatGreeting.css", import.meta.url), "utf8");
  for (const style of CHAT_WELCOMES) {
    const selector = style.id === "classic" ? ".greeting-classic" : ".welcome-art-" + style.id;
    const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(([, name]) => name.includes(selector));
    assert.ok(rules.some(([, , body]) => /var\(--accent(?:-strong)?\)/.test(body)), style.name);
  }
  for (const art of ["Horizon", "Fossil"]) {
    const component = await readFile(new URL("../src/components/chat/welcome/" + art + ".tsx", import.meta.url), "utf8");
    assert.doesNotMatch(component, /(?:stroke|fill)="#[a-f0-9]{6}"/i, art + " uses the theme palette");
  }
});

test("chat panels stay outside the conversation and the icon-only jump button floats above the composer", async () => {
  const view = await readFile(new URL("../src/components/ChatView.tsx", import.meta.url), "utf8");
  const css = (await readFile(new URL("../src/components/ChatView.css", import.meta.url), "utf8")).replace(/\/\*[\s\S]*?\*\//g, "");
  const blocks = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, selector, body]) => ({ selector: selector.trim(), body }));
  const rules = name => blocks.filter(block => block.selector === name).map(block => block.body).join("\n");
  assert.match(rules(".chat-workspace"), /flex-direction:\s*column-reverse/);
  assert.match(rules(".chat.has-side .chat-workspace"), /flex-direction:\s*row/);
  for (const selector of [".chat-side", ".chat-side.is-open"]) {
    const body = rules(selector);
    assert.ok(body, selector);
    assert.doesNotMatch(body, /position:\s*(absolute|fixed)/, selector + " must not cover messages");
  }
  assert.match(rules(".chat-to-bottom"), /position:\s*absolute/);
  assert.match(rules(".chat-to-bottom"), /bottom:\s*calc\(100% \+/);
  assert.match(view, /className="chat-to-bottom"[^>]*aria-label="Ir al final"[^>]*>\s*<ArrowDownIcon [^>]*\/>\s*<\/button>/);
  assert.match(rules(".chat-side[hidden]"), /display:\s*none/);
  assert.match(rules(".chat-scroll"), /overflow-y:\s*auto/);
  assert.match(rules(".chat-thread"), /var\(--composer-space/);
});

test("scrollbars are compact and arrowless everywhere", async () => {
  // Setting scrollbar-width or scrollbar-color makes Chromium (WebView2) ignore
  // ::-webkit-scrollbar and draw the wide system bar with arrows.
  for (const { file, css } of await stylesheets()) assert.doesNotMatch(css, /scrollbar-(width|color)\s*:/, `${file}: use ::-webkit-scrollbar`);
  const styles = (await readFile(new URL("../src/styles.css", import.meta.url), "utf8")).replace(/\/\*[\s\S]*?\*\//g, "");
  const size = styles.match(/(?:^|\n)::-webkit-scrollbar \{ width: (\d+)px; height: (\d+)px; \}/);
  assert.ok(size && Number(size[1]) <= 8 && Number(size[2]) <= 8, "a thin bar");
  assert.match(styles, /::-webkit-scrollbar-button \{ display: none;/, "no arrows");
  assert.match(styles, /::-webkit-scrollbar-track \{ margin: 8px; \}/, "the ends stay clear of rounded corners");
});

test("on Windows the system rounds the window: the app frame is square and borderless", async () => {
  // Windows 11 redondea la ventana sin bordes (con sombra) y le pone su borde: un
  // segundo marco redondeado en CSS dejaba huecos transparentes en las esquinas.
  assert.match(tokensCss, /:root\[data-platform="windows"\]\s*\{\s*--window-radius:\s*0px;/);
  const styles = (await stylesheets()).find(({ file }) => file.endsWith("/styles.css")).css;
  assert.match(styles, /:root\[data-platform="windows"\] :is\(\.app, \.splash\)\s*\{\s*border-width:\s*0;/);
  const main = await readFile(new URL("../src/main.tsx", import.meta.url), "utf8");
  assert.match(main, /if \(IS_WINDOWS\) document\.documentElement\.dataset\.platform = "windows";[\s\S]*createRoot/, "set before the first paint");
});

test("on macOS the window uses the native frame: the system rounds it, not the CSS", async () => {
  // AppKit conserva la curva y la sombra también con material translúcido.
  assert.match(tokensCss, /:root\[data-platform="macos"\],\s*:root\[data-platform="windows"\]\s*\{\s*--window-radius:\s*0px;/);
  const styles = (await stylesheets()).find(({ file }) => file.endsWith("/styles.css")).css;
  assert.match(styles, /:root\[data-platform="macos"\] :is\(\.app, \.splash\)\s*\{\s*border-width:\s*0;/);
  const main = await readFile(new URL("../src/main.tsx", import.meta.url), "utf8");
  assert.match(main, /if \(IS_MAC\) document\.documentElement\.dataset\.platform = "macos";[\s\S]*createRoot/, "set before the first paint");

  const config = async name => JSON.parse(await readFile(new URL(`../src-tauri/${name}`, import.meta.url), "utf8")).app.windows;
  const [base] = await config("tauri.conf.json"), windows = await config("tauri.macos.conf.json");
  assert.equal(windows.length, 1);
  const { decorations, titleBarStyle, hiddenTitle, transparent, closable, ...shared } = windows[0];
  assert.deepEqual({ decorations, titleBarStyle, hiddenTitle, transparent }, { decorations: true, titleBarStyle: "Overlay", hiddenTitle: true, transparent: true });
  assert.equal(closable, false, "⌘W in a text field must not close the window and end every session");
  // Tauri sustituye la lista de ventanas entera: lo demás tiene que seguir igual.
  const { decorations: _d, transparent: _t, ...rest } = base;
  assert.deepEqual(shared, rest, "keep the rest of the window in sync with tauri.conf.json");
});

test("usage levels and permission risks carry state colors, never the accent", async () => {
  const sheets = Object.fromEntries((await stylesheets()).map(({ file, css }) => [file.split("/").pop(), css]));
  assert.match(sheets["UsageMenu.css"], /\.chat-usage-trigger\.high\s*\{[^}]*var\(--warn-text\)/);
  assert.match(sheets["UsageMenu.css"], /\.chat-usage-trigger\.critical\s*\{[^}]*var\(--danger-text\)/);
  assert.match(sheets["ChatView.css"], /\.plan-window\.critical\s*\{[^}]*var\(--danger\)/);
  assert.match(sheets["ComposerSettings.css"], /\.permission-badge\[data-risk="full"\][^{]*\{[^}]*--danger/);
  assert.match(sheets["ComposerSettings.css"], /\.permission-badge\[data-risk="edit"\][^{]*\{[^}]*--warn/);
  assert.match(sheets["ComposerSettings.css"], /\.permission-badge\[data-risk="read"\][^{]*\{[^}]*--ok/);
  assert.match(sheets["TaskPanel.css"], /\[data-status="failed"\] \.chat-task-mark\s*\{[^}]*--danger/);
  for (const [name, css] of Object.entries(sheets)) {
    assert.doesNotMatch(css, /\.(warning|critical|high)\b[^{]*\{[^}]*var\(--accent(-strong)?\)/, `${name}: a warning level cannot reuse the accent`);
  }
});

test("reduced motion respects both the app preference and the operating system", () => {
  assert.equal(reducedMotion("system",false),false);
  assert.equal(reducedMotion("system",true),true);
  assert.equal(reducedMotion("reduced",false),true);
  assert.equal(reducedMotion("reduced",true),true);
});

test("the interface tone keeps its defaults, clamps bad values and recognises each combination", () => {
  assert.equal(BASE_TONE.hue, DEFAULT_SURFACE_HUE, "palettes.ts and visualDesign.ts agree on the base tone");
  assert.equal(BASE_TONE.tint, DEFAULT_SURFACE_TINT);
  for (const value of [null, "40", NaN, Infinity, undefined]) {
    const settings = normalizeDesign({ surfaceHue:value, surfaceTint:value });
    assert.equal(settings.surfaceHue, 40);
    assert.equal(settings.surfaceTint, 100);
  }
  assert.equal(normalizeDesign({ surfaceHue:-5 }).surfaceHue, 0);
  assert.equal(normalizeDesign({ surfaceHue:999 }).surfaceHue, 360);
  assert.equal(normalizeDesign({ surfaceTint:-1 }).surfaceTint, 0);
  assert.equal(normalizeDesign({ surfaceTint:250 }).surfaceTint, 100);
  assert.equal(matchingTone(normalizeDesign({})), "sedimento");
  for (const preset of TONE_PRESETS) assert.equal(matchingTone({ surfaceHue:preset.hue, surfaceTint:preset.tint }), preset.id);
  assert.equal(matchingTone({ surfaceHue:41, surfaceTint:100 }), null, "a hand-made tone is a custom one");
  assert.deepEqual(new Set(TONE_PRESETS.map(preset => preset.id)).size, TONE_PRESETS.length);
  for (const preset of TONE_PRESETS) assert.match(preset.accent, /^#[0-9a-f]{6}$/i, preset.id);
});

test("every tone, hue and intensity keeps the contrast of the base tone", () => {
  const surfaces = ["app", "sidebar", "surface", "elevated", "inset", "selected"];
  const texts = ["text", "muted", "dim"];
  for (const mode of ["dark", "light"]) {
    assert.deepEqual(toneUi(mode, BASE_TONE), MONOCHROME_UI[mode], "the base tone is the original palette, untouched");
    const base = MONOCHROME_UI[mode];
    for (let hue = 0; hue < 360; hue += 15) for (const tint of [0, 25, 50, 75, 100]) {
      const ui = toneUi(mode, { hue, tint });
      for (const key of Object.keys(base)) assert.match(ui[key], /^#[0-9a-f]{6}$/, `${mode}/${hue}/${tint}/${key}`);
      for (const text of texts) for (const surface of surfaces) {
        const wanted = contrastRatio(base[text], base[surface]);
        // Los canales son enteros de 8 bits: un color muy oscuro puede desviarse un par de puntos de luminancia.
        assert.ok(Math.abs(contrastRatio(ui[text], ui[surface]) - wanted) / wanted < 0.045, `${mode} hue ${hue} tint ${tint}: ${text} on ${surface} drifted from ${wanted.toFixed(2)}`);
      }
      assert.ok(contrastRatio(ui.dim, ui.inset) >= 4.4 || mode === "light" && contrastRatio(ui.dim, ui.selected) >= 4.4, `${mode} hue ${hue} tint ${tint}: captions stay readable`);
    }
  }
  const gray = toneUi("dark", { hue: 200, tint: 0 });
  for (const [token, value] of Object.entries(gray)) assert.equal(new Set(value.slice(1).match(/../g)).size, 1, `intensity 0 gives pure grays (${token})`);
});

test("terminal colors stay readable on every tone and the accent floor is the worst surface", () => {
  const semantic = ["red","green","yellow","blue","magenta","cyan","brightRed","brightGreen","brightYellow","brightBlue","brightMagenta","brightCyan"];
  for (const palette of PALETTES) for (const mode of ["dark", "light"]) for (const hue of [0, 60, 120, 180, 240, 300]) for (const tint of [0, 100]) {
    const background = toneUi(mode, { hue, tint }).app;
    for (const color of semantic) assert.ok(contrastRatio(palette[mode].terminal[color], background) >= 4.4, `${palette.id}/${mode} hue ${hue} tint ${tint}: ${color}`);
  }
  for (const mode of ["dark", "light"]) for (const hue of [0, 90, 200, 300]) {
    const ui = toneUi(mode, { hue, tint: 80 });
    const { app, floor } = accentSurfaces(mode, ui);
    assert.equal(app, ui.app);
    for (const surface of [ui.sidebar, ui.surface, ui.elevated, ui.inset, ui.selected]) {
      assert.ok(mode === "dark" ? contrastRatio("#ffffff", floor) <= contrastRatio("#ffffff", surface) + 1e-9 : contrastRatio("#000000", floor) <= contrastRatio("#000000", surface) + 1e-9, `${mode} hue ${hue}: the floor is the hardest surface to read on`);
    }
  }
  const tokens = paletteTokens(PALETTES[0].dark, toneUi("dark", { hue: 215, tint: 70 }));
  assert.equal(tokens["--term-bg"], tokens["--bg-app"], "the terminal follows the tone");
  assert.equal(tokens["--term-fg"], tokens["--text"]);
});
