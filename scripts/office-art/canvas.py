"""Lienzo de la oficina de Trex: celdas de sprite, escena con capas y utilidades de color."""
from contextlib import contextmanager

import numpy as np

W, H = 640, 360
BAYER = np.array([[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]]) / 16.0
TILE = np.tile(BAYER, (H // 4, W // 4))
OUT = "#1e1a18"
SKY, FAR, MID, NEAR, CITY, ROOM = range(6)


def rgb(value):
    value = value.lstrip("#")
    return tuple(int(value[i:i + 2], 16) for i in (0, 2, 4))


CW, CH, FRAMES = 60, 48, 6


class Cel:
    def __init__(self, w=CW, h=CH):
        self.w, self.h = w, h
        self.c = np.zeros((h, w, 3), np.float32)
        self.a = np.zeros((h, w), bool)
        self.e = np.zeros((h, w), bool)   # emisivo: no se oscurece de noche

    def px(self, x, y, color, glow=False):
        x, y = int(round(x)), int(round(y))
        if 0 <= x < self.w and 0 <= y < self.h:
            self.c[y, x] = rgb(color) if isinstance(color, str) else color
            self.a[y, x] = True
            self.e[y, x] = glow

    def art(self, rows, x, y, pal, glow=""):
        for j, row in enumerate(rows):
            for i, ch in enumerate(row):
                if ch != "." and ch != " ":
                    self.px(x + i, y + j, pal[ch], ch in glow)

    def line(self, x0, y0, x1, y1, color, thick=1):
        n = int(max(abs(x1 - x0), abs(y1 - y0))) or 1
        for k in range(n + 1):
            x, y = x0 + (x1 - x0) * k / n, y0 + (y1 - y0) * k / n
            for t in range(thick):
                self.px(x + (t if abs(y1 - y0) > abs(x1 - x0) else 0), y + (t if abs(y1 - y0) <= abs(x1 - x0) else 0), color)

    def poly(self, pts, color):
        ys = [p[1] for p in pts]
        for y in range(int(min(ys)), int(max(ys)) + 1):
            xs = []
            for (x0, y0), (x1, y1) in zip(pts, pts[1:] + pts[:1]):
                if (y0 <= y < y1) or (y1 <= y < y0):
                    xs.append(x0 + (y - y0) * (x1 - x0) / (y1 - y0))
            xs.sort()
            for a, b in zip(xs[::2], xs[1::2]):
                for x in range(int(round(a)), int(round(b)) + 1):
                    self.px(x, y, color)

    def outline(self, color):
        a = self.a
        grow = np.zeros_like(a)
        grow[1:] |= a[:-1]; grow[:-1] |= a[1:]
        grow[:, 1:] |= a[:, :-1]; grow[:, :-1] |= a[:, 1:]
        edge = grow & ~a
        self.c[edge] = rgb(color)
        self.a |= edge

    def over(self, other, dx=0, dy=0):
        ys, xs = np.nonzero(other.a)
        for y, x in zip(ys, xs):
            if 0 <= y + dy < self.h and 0 <= x + dx < self.w:
                self.c[y + dy, x + dx] = other.c[y, x]
                self.a[y + dy, x + dx] = True
                self.e[y + dy, x + dx] = other.e[y, x]



EARTH = ["#b5651d", "#c9a227", "#6b7f4e", "#7c8794", "#8c3b2a", "#d8cfb4", "#4c3d2e", "#a0764a", "#5d6f78"]


def strata(seed, height=20):
    """El mismo calculo que src/strata.ts: cada proyecto conserva aqui sus colores."""
    h = 2166136261
    for ch in seed:
        h = ((h ^ ord(ch)) * 16777619) & 0xFFFFFFFF
    x = h or 1

    def nxt():
        nonlocal x
        x ^= (x << 13) & 0xFFFFFFFF
        x ^= x >> 17
        x ^= (x << 5) & 0xFFFFFFFF
        return x / 4294967296

    count = 4 + int(nxt() * 2)
    out, left = [], height
    for i in range(count):
        room = left - 2 * (count - 1 - i)
        wanted = int(np.floor(height / count + (nxt() - .5) * (height / 4) + .5))
        layer = left if i == count - 1 else max(2, min(room, wanted))
        out.append((layer, EARTH[int(nxt() * len(EARTH))]))
        left -= layer
    return out


def wave(seed, scale, amp, n=W):
    """Ruido suave de una dimension."""
    r = np.random.default_rng(seed)
    pts = r.uniform(-1, 1, int(n / scale) + 3)
    xs = np.arange(n) / scale
    i = xs.astype(int)
    f = xs - i
    f = f * f * (3 - 2 * f)
    return (pts[i] * (1 - f) + pts[i + 1] * f) * amp


def mix(a, b, t):
    a, b = np.array(rgb(a) if isinstance(a, str) else a, float), np.array(rgb(b) if isinstance(b, str) else b, float)
    return a * (1 - t) + b * t


class Scene:
    def __init__(self):
        self.c = np.zeros((H, W, 3))
        self.layer = np.zeros((H, W), int)
        self.glow = np.zeros((H, W), bool)

    def put(self, x, y, color, layer=NEAR, glow=False):
        x, y = int(round(x)), int(round(y))
        if 0 <= x < W and 0 <= y < H:
            self.c[y, x] = rgb(color) if isinstance(color, str) else color
            self.layer[y, x] = layer
            self.glow[y, x] = glow

    def fill(self, mask, color, layer=NEAR):
        self.c[mask] = rgb(color) if isinstance(color, str) else color
        self.layer[mask] = layer
        self.glow[mask] = False

    def rect(self, x, y, w, h, color, layer=NEAR, glow=False):
        for j in range(int(h)):
            for i in range(int(w)):
                self.put(x + i, y + j, color, layer, glow)

    def line(self, x0, y0, x1, y1, color, thick=1, layer=NEAR):
        n = int(max(abs(x1 - x0), abs(y1 - y0))) or 1
        steep = abs(y1 - y0) > abs(x1 - x0)
        for k in range(n + 1):
            for t in range(thick):
                self.put(x0 + (x1 - x0) * k / n + (t if steep else 0), y0 + (y1 - y0) * k / n + (0 if steep else t), color, layer)

    def cel(self, cel, x, y, layer=NEAR):
        for j, i in zip(*np.nonzero(cel.a)):
            self.put(x + i, y + j, cel.c[j, i], layer, cel.e[j, i])



class Stage(Scene):
    """Escena de una pieza: `at` coloca lo que se dibuja desplazado y sin salirse de su recuadro."""
    dx = dy = 0
    clip = None

    def __init__(self):
        super().__init__()
        self.win = np.zeros((H, W), int)         # ventanas de la ciudad: 1 encendida, 2 apagada
        self.alpha = np.ones((H, W))             # cristal: menos de 1 deja ver lo de detras
        self.lights = []                         # (grupo, x, y, radio, color, fuerza)

    def put(self, x, y, color, layer=NEAR, glow=False):
        x, y = int(round(x)) + self.dx, int(round(y)) + self.dy
        if self.clip and not (self.clip[0] <= x < self.clip[2] and self.clip[1] <= y < self.clip[3]):
            return
        super().put(x, y, color, layer, glow)

    @contextmanager
    def at(self, box, dx=0, dy=0):
        self.dx, self.dy, self.clip = dx, dy, box
        yield
        self.dx, self.dy, self.clip = 0, 0, None

    def box(self, x, y, w, h, col, light=None, dark=None, layer=ROOM, line=OUT):
        """Mueble rectangular con canto claro arriba, sombra abajo y contorno."""
        c = Cel(int(w) + 2, int(h) + 2)
        for j in range(int(h)):
            for i in range(int(w)):
                c.px(1 + i, 1 + j, light if light and j == 0 else dark if dark and (j == h - 1 or i == w - 1) else col)
        if line:
            c.outline(line)
        self.cel(c, x - 1, y - 1, layer)

    def art(self, rows, x, y, pal, glow="", line=OUT, layer=ROOM):
        c = Cel(max(map(len, rows)) + 2, len(rows) + 2)
        c.art(rows, 1, 1, pal, glow)
        if line:
            c.outline(line)
        self.cel(c, x - 1, y - 1, layer)
