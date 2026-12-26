"""Lo de fuera: montanas, volcan, ciudad, suelo, azotea y plantas de la calle."""
import numpy as np

from bodies import WOOD, WOOD_L
from canvas import CITY, FAR, H, MID, NEAR, OUT, W, Cel, mix, rgb, strata, wave
from rooms import LOGO

STREET = 272
ROOF_X, ROOF_W = 136, 396              # la fachada en la escena de la azotea
VOLCANO = (272, 158)                   # centro y altura del crater


def far(s, sky_line):
    xs = np.arange(W)
    ys = np.arange(H)[:, None]
    # dos cordilleras de tierras baldias, con sus bandas
    for seed, base, amp, cols, layer in [(5, 122, 13, ["#b9a486", "#a88f73", "#c7b491"], FAR), (9, 137, 9, ["#a57f58", "#91694a", "#b8936a"], MID)]:
        ridge = base - np.abs(wave(seed, 46, amp)) * 1.6 + wave(seed + 1, 9, 2.4)
        ridge = np.minimum(ridge, base + 4)
        ridge = np.floor(ridge / 2) * 2 if layer == FAR else np.floor(ridge)
        mask = (ys >= ridge[None, :]) & (ys < sky_line + 12)
        band = ((ys - ridge[None, :] * .25 + wave(seed + 2, 30, 2)[None, :]) / 6).astype(int) % 3
        for n, col in enumerate(cols):
            s.fill(mask & (band == n), col, layer)
        lip = mask & (ys < ridge[None, :] + 1.5)
        s.fill(lip, mix(cols[2], "#fff3d8", .35), layer)


def volcano(s, level):
    """El volcan mide el uso del plan: `level` va de 0 (dormido) a 4 (en erupcion)."""
    cx, top = VOLCANO
    h, base = 118, top + 118
    r = np.random.default_rng(12)
    rough, ridge = wave(31, 7, 3.4, H), wave(32, 9, 5, H)
    for y in range(top, base):
        t = (y - top) / h
        half = 8 + 47 * t ** 1.5
        for x in range(int(cx - half + rough[y] * t), int(cx + half - rough[y + 3] * t) + 1):
            face = x - (cx + 2 + ridge[y] * t - half * .1)
            shade = "#a98775" if face < 0 else "#826752" if face < half * .5 else "#715847"
            v = r.random()
            s.put(x, y, "#bf9d8a" if v > .96 else "#654f41" if v < .05 else shade, CITY)
    for i in range(-7, 8):
        s.put(cx + i, top, "#ff9a3d" if level else "#4e3d32", CITY, level > 0)
        s.put(cx + i, top + 1, "#d9512c" if level else "#3f3129", CITY, level > 0)
        if abs(i) > 5:
            s.put(cx + i, top - 1, "#7b6053", CITY)
    for x0, length, drift in [[], [(-3, 6, -.3)], [(-3, 21, -.35), (4, 12, .45)], [(-4, 32, -.4), (4, 24, .5), (0, 15, .1)], [(-5, 52, -.45), (5, 44, .5), (0, 34, .1), (2, 20, .8)]][level]:
        x = cx + x0
        for j in range(length):
            x += drift + (.6 if (j // 4) % 2 else -.5)
            s.put(x, top + 1 + j, "#ff8a35" if j < length * .6 else "#c9482a", CITY, True)
            s.put(x + 1, top + 1 + j, "#d9512c" if j < length * .6 else "#8f3322", CITY, True)
    if level == 4:                                        # surtidor
        for n, a in enumerate(np.linspace(-1.1, 1.1, 9)):
            for t in range(3 + n % 3, 11):
                s.put(cx + np.sin(a) * t * .9, top - t * 1.1 * np.cos(a) + t * t * .035, ["#ffd569", "#ff9a3d", "#e2574c"][(t + n) % 3], CITY, True)


# ------------------------------------------------------------------ plantas y objetos


def fern(s, x, y, size=9, col=("#5f7a45", "#7f9a58", "#46603a")):
    for n, a in enumerate(np.linspace(-1.25, 1.25, 7)):
        px, py = x, y
        for k in range(size):
            t = k / size
            px += np.sin(a) * 1.15
            py += -np.cos(a) * (1.25 - t * 1.9)
            s.put(px, py, col[n % 2])
            if k % 2 and k > 1:
                s.put(px, py + 1, col[2])


def palm(s, x, y, h, lean=0):
    px = x
    for j in range(h):
        px = x + lean * (j / h) ** 2
        s.put(px, y - j, "#7d5a3a" if j % 3 else "#5d4028")
        s.put(px + 1, y - j, "#94704a" if j % 3 else "#6d4d31")
        if j < 5:
            s.put(px + 2, y - j, "#5d4028")
    tx, ty = px, y - h
    for n, a in enumerate(np.linspace(-1.9, 1.9, 9)):
        qx, qy = tx, ty
        for k in range(13):
            t = k / 13
            qx += np.sin(a) * 1.05
            qy += -np.cos(a) * .85 + t * 1.5
            s.put(qx, qy, ["#6f8d4c", "#58753f"][n % 2])
            s.put(qx, qy + 1, "#3f5a34")
            if k % 3 == 1:
                s.put(qx, qy + 2, "#3f5a34")


def lamp_post(s, x, y, way=1):
    s.line(x, y, x, y - 38, "#4a4f55", 2)
    s.rect(x - 1, y - 2, 4, 2, "#33373c")
    s.line(x, y - 39, x + 8 * way, y - 39, "#4a4f55", 2)
    s.rect(x + (4 if way > 0 else -9), y - 37, 7, 2, "#ffe9ad", NEAR, True)
    s.lights.append((x + 7 * way, y - 30, 44, "#ffdc94", .95))


def city(s):
    """Dos filas de edificios. Se repite en espejo a los lados; el claro deja ver el volcan desde la sala de reuniones."""
    r = np.random.default_rng(14)
    for layer, tone, lo, hi in ((MID, "#8fa3a3", 104, 172), (CITY, "#6b7f86", 52, 128)):
        x = -4
        while x < W:
            w, h = int(r.integers(13, 27)), int(r.integers(lo, hi))
            if 236 < x + w and x < 312:
                h = min(h, 84 if layer == MID else 64)              # que se vea el volcan desde la sala
            col, top = mix(tone, ["#a98f78", "#5c6f86", "#7f9088"][int(r.integers(0, 3))], .35), STREET - h
            for y in range(top, STREET + 2):
                for i in range(w):
                    if 0 <= x + i < W:
                        s.put(x + i, y, mix(col, "#ffffff", .14) if i == 0 or y == top else col, layer)
                        s.win[y, x + i] = 0
            for wy in range(top + 3, STREET - 3, 5):
                for wx in range(x + 2, x + w - 3, 4):
                    lit = 1 if r.random() < .4 else 2
                    for j in range(2):
                        for i in range(2):
                            if 0 <= wx + i < W:
                                s.win[wy + j, wx + i] = lit
            if r.random() < .4 and 0 < x + w // 2 < W:
                for j in range(int(r.integers(4, 9))):
                    s.put(x + w // 2, top - j, col, layer)
            x += w + int(r.integers(0, 4))


def roof(s):
    """La azotea, sobre el ultimo forjado: deposito, placas, huerto, sala de maquinas del ascensor y rotulo."""
    x0 = ROOF_X
    s.rect(x0 - 2, 75, ROOF_W + 4, 1, "#eeeadd")
    s.box(146, 55, 20, 15, "#8a6848", "#b58e66", "#5f452e", NEAR)
    for x in range(149, 166, 4):
        s.rect(x, 56, 1, 14, "#6d5038")
    s.art(["....RR....", "..RRRRRR..", "RRRRRRRRRR"], 151, 52, {"R": "#5d6a72"}, layer=NEAR)
    for x in (148, 163):
        s.rect(x, 70, 2, 5, "#4a4f55")
    for x in range(182, 240, 19):
        for j in range(7):
            s.line(x + j, 74 - j, x + j + 11, 74 - j, "#2f4a66" if j % 3 else "#7fa0bf", 1)
        s.line(x + 12, 74, x + 9, 69, "#8f8a7c")
    for x in range(250, 296):
        s.put(x, 71, "#b98250"); s.put(x, 72, "#8a5a38"); s.put(x, 73, "#6f4629"); s.put(x, 74, "#6f4629")
        if x % 5 != 4:
            for j in range(2 + (x * 7) % 4):
                s.put(x, 70 - j, ["#4f8f55", "#7fbb70", "#33663f"][(x + j) % 3])
    for x in (256, 271, 287):
        s.put(x, 67, "#e2574c"); s.put(x + 1, 67, "#e2574c")
    s.box(302, 68, 11, 7, "#aab0ae", "#d3d8d4", "#7a807e", NEAR)
    s.line(332, 74, 332, 56, "#7a807e", 1); s.line(328, 62, 336, 62, "#7a807e", 1); s.line(329, 59, 335, 59, "#7a807e", 1)
    s.box(364, 62, 32, 13, "#b9b4a6", "#e3dfd2", "#8f8a7c", NEAR)
    s.box(372, 65, 9, 9, "#5d6a72", "#8b98a4", layer=NEAR)
    for j in range(3):
        s.rect(386, 66 + j * 3, 7, 1, "#77736a")
    s.box(412, 55, 62, 1, "#4a4f55", line=None, layer=NEAR)
    for x in (416, 440, 468):
        s.rect(x, 56, 2, 19, "#4a4f55")
    s.art(LOGO, 428, 56, {"1": "#fdf6e2", "2": "#d9cdb0", "3": "#4fb8a3"}, glow="123", line=None, layer=NEAR)
    s.lights.append((442, 66, 34, "#fff0cf", .5))
    s.line(502, 74, 506, 66, "#4a4f55", 1); s.line(510, 74, 506, 66, "#4a4f55", 1); s.line(506, 74, 506, 66, "#4a4f55", 1)
    c = Cel(26, 18)
    c.line(4, 12, 18, 4, "#8a96a0", 4); c.line(4, 12, 18, 4, "#c3cad0", 1); c.line(18, 3, 19, 8, "#e9b93c", 2)
    c.outline(OUT)
    s.cel(c, 495, 56)


def facade(s):
    """Muros laterales y canto del edificio: una franja que se estira hasta la calle."""
    s.rect(0, 100, ROOF_W, 2, "#b9b4a6")
    for x, k in ((0, 1.12), (4, .7), (ROOF_W - 1, .72), (ROOF_W - 5, 1.05)):
        s.rect(x, 100, 1, 2, np.array(rgb("#b9b4a6")) * k)


def door(s):
    """La puerta de la calle, vista de canto, con su marquesina. El muro empieza en x = 20."""
    for y in range(106, 136):
        s.put(20, y, "#7fd8c5" if y % 9 else "#4fb8a3"); s.put(21, y, "#4fb8a3")
    s.box(8, 100, 13, 3, "#4fb8a3", "#8fdccb", "#358573", NEAR)


def ground(s):
    """La acera y los estratos, que se repiten en espejo a los lados."""
    ys, xs = np.mgrid[0:H, 0:W]
    rng = np.random.default_rng(66)
    layers = strata("trex")
    total, y = sum(h for h, _ in layers), STREET + 8
    m = ys >= STREET
    s.fill(m, "#6d5237"); s.win[m] = 0
    for i, (h, col) in enumerate(layers):
        edge = y + wave(100 + i, 34, 2.6) + wave(200 + i, 8, .8)
        k = ys >= edge[None, :]
        s.c[k] = mix(col, "#5a4632", .42)
        s.c[k & (ys < edge[None, :] + 1.2)] = mix(col, "#2e2418", .55)
        s.c[k & (ys >= edge[None, :] + 1.2) & (ys < edge[None, :] + 2.4)] = mix(mix(col, "#5a4632", .42), "#fff0d0", .16)
        y += h / total * 74
    r = rng.random((H, W)); dash = np.repeat(rng.random((H, W // 4)), 4, axis=1)
    s.c[m & (r < .04)] *= .86; s.c[m & (r > .97)] *= 1.13; s.c[m & (dash < .03)] *= .9
    deep = np.clip((ys - 300) / 130, 0, .5)[..., None]
    s.c[m] = (s.c * (1 - deep) + np.array(rgb("#2a2118")) * deep)[m]
    for _ in range(30):
        x, y, a = rng.integers(4, W - 5), rng.integers(STREET + 12, H - 6), rng.integers(1, 4)
        tone = s.c[y, x].copy()
        for j in range(-a, a + 1):
            for i in range(-a - 1, a + 2):
                if (i / (a + 1)) ** 2 + (j / a) ** 2 <= 1 and 0 <= x + i < W and 0 <= y + j < H:
                    s.c[y + j, x + i] = tone * (1.28 if j < 0 else .74 if j == a else 1.1)
    for cx, cy, turns in ((214, 304, 4.4), (472, 312, 3.6)):                # fosiles bajo la calle
        for t in np.arange(0, turns * np.pi, .04):
            x, y = cx + .6 * t * np.cos(t), cy + .6 * t * np.sin(t)
            s.put(x, y, "#e9dcbb" if int(t * 2.4) % 3 else "#b9a882")
    for x in range(W):                                                       # acera
        for j, col in enumerate(["#cfcabb", "#aaa596", "#8d897c", "#5c594f"]):
            s.put(x, STREET + j, "#77736a" if x % 22 == 0 and j < 3 else col)


def bench(s, x):
    s.box(x, STREET - 7, 20, 2, WOOD, WOOD_L, layer=NEAR); s.rect(x + 3, STREET - 5, 2, 5, "#4a4f55"); s.rect(x + 15, STREET - 5, 2, 5, "#4a4f55")
