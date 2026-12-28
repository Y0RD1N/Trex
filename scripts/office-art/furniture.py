"""Muebles y papeles de pared. Coordenadas locales: (0, 0) es la esquina del cuarto y el suelo, su fila `h - 2`."""
from contextlib import contextmanager

import numpy as np

from bodies import WOOD, WOOD_D, WOOD_L
from canvas import OUT, ROOM, SKY, Cel
from canvas import mix as blend
from rooms import books, leafy, monitor, pendant


def mix(a, b, t):
    """Mezcla como texto, que es lo que espera `box`."""
    return "#%02x%02x%02x" % tuple(int(v) for v in blend(a, b, t))


class Room:
    """Un cuarto dentro de la escena grande."""

    def __init__(self, s, x, y, w, h=54):
        self.s, self.x, self.y, self.w, self.h = s, x, y, w, h
        self.box = (x, y, x + w, y + h)
        self.floor = h - 2

    @contextmanager
    def draw(self):
        with self.s.at(self.box, self.x, self.y):
            yield self.s

    def light(self, x, y, rad, col="#ffe0ad", power=.9):
        self.s.lights.append((self.box, self.x + x, self.y + y, rad, col, power))

    def lamp(self, x, length, shade, w=11, rad=56, col="#ffd9a0", power=.95):
        x, y = pendant(self.s, x, 0, length, shade, w)
        self.light(x, y, rad, col, power)

    def paint(self, top, low, trim, floor, pattern=None, dado=12):
        s, w, h = self.s, self.w, self.h
        for y in range(h):
            for x in range(w):
                if y >= h - 2:
                    col = floor[0] if y == h - 2 and x % 17 else floor[1]
                elif y >= h - dado:
                    col = trim if y == h - dado else low
                else:
                    col = (pattern and pattern(x, y)) or top
                s.put(x, y, mix(col, "#000000", .36 if y == 0 else .17 if y == 1 else 0), ROOM)


# ------------------------------------------------------------------ papeles de pared

brick = lambda joint: lambda x, y: joint if y % 6 == 5 or (x + (y // 6 % 2) * 6) % 12 == 0 else None
stripes = lambda col, n=7: lambda x, y: col if (x // n) % 2 else None
boards = lambda col, n=9: lambda x, y: col if y % n == n - 1 else None
slats = lambda col, n=4: lambda x, y: col if x % n == 0 else None
diamonds = lambda col, n=16: lambda x, y: col if (x + y) % n == 0 or (x - y) % n == 0 else None
dots = lambda col, n=6: lambda x, y: col if x % n == (n // 2 if (y // n) % 2 else 0) and y % n == 0 else None
tiles = lambda col, n=6: lambda x, y: col if x % n == n - 1 or y % n == n - 1 else None
deco = lambda col: lambda x, y: col if (x % 14 == 7 and y % 10 > 2) or (y % 10 == 3 and 4 < x % 14 < 10) else None


def pane(s, x, y, w, h, frame, cols=0, rows=0, round_=False, arch=False):
    """Ventana: hueco transparente con marco."""
    for j in range(-2, h + 2):
        for i in range(-2, w + 2):
            inside = 0 <= i < w and 0 <= j < h
            if round_ or arch and j < w / 2:
                d = np.hypot((i - w / 2 + .5) / (w / 2), ((j - h / 2 + .5) / (h / 2)) if round_ else (j - w / 2 + .5) / (w / 2))
                if d > 1 + 4 / w:
                    continue
                inside = d <= 1
            if not inside:
                s.put(x + i, y + j, frame if j < h else mix(frame, "#000000", .25), ROOM)
            elif (cols and i % (w // cols) == w // cols - 1 and i < w - 2) or (rows and j % (h // (rows + 1)) == h // (rows + 1) - 1 and j < h - 2):
                s.put(x + i, y + j, frame, ROOM)
            else:
                s.put(x + i, y + j, "#000000", SKY)


# ------------------------------------------------------------------ mesas, sillas y pantallas


def chair(s, x, y, tone="#c98f3a", lit="#e9b95e", kind="alta"):
    """Silla de trabajo; `x` es el respaldo, `y` el suelo."""
    if kind == "alta":
        s.box(x, y - 22, 4, 15, tone, lit); s.box(x + 1, y - 9, 17, 3, tone, lit)
        s.box(x + 8, y - 6, 2, 4, "#3b3a40", line=None); s.box(x + 2, y - 2, 14, 2, "#3b3a40", line=None)
    elif kind == "madera":
        s.box(x + 1, y - 21, 2, 21, WOOD_D); s.box(x, y - 21, 4, 3, WOOD, WOOD_L); s.box(x + 1, y - 9, 16, 2, WOOD, WOOD_L); s.box(x + 14, y - 7, 2, 7, WOOD_D)
    elif kind == "pelota":
        c = Cel(20, 20)
        for j in range(-7, 8):
            for i in range(-8, 9):
                if (i / 8.2) ** 2 + (j / 7.2) ** 2 <= 1:
                    c.px(9 + i, 9 + j, lit if i + j < -5 else tone)
        c.outline(OUT); s.cel(c, x, y - 17, ROOM)
    else:                                              # orejero
        s.box(x, y - 24, 6, 20, tone, lit); s.box(x + 2, y - 12, 17, 9, tone, lit); s.rect(x + 2, y - 3, 2, 3, WOOD_D, ROOM); s.rect(x + 16, y - 3, 2, 3, WOOD_D, ROOM)


def desk(s, x, y, w, kind, floor):
    """Tablero en `y`, patas hasta `floor`."""
    h = floor - y
    if kind == "roble":
        s.box(x, y, w, 3, "#b98250", "#dba970"); s.box(x + 2, y + 3, 3, h - 3, WOOD_D); s.box(x + w - 16, y + 3, 14, h - 3, WOOD, WOOD_L)
        s.rect(x + w - 14, y + 7, 10, 1, WOOD_D, ROOM); s.put(x + w - 9, y + 5, "#e8d3a4", ROOM); s.put(x + w - 9, y + 10, "#e8d3a4", ROOM)
    elif kind == "caballetes":
        s.box(x, y, w, 2, "#f1efe6", "#ffffff")
        for a in (x + 6, x + w - 7):
            s.line(a, y + 3, a - 4, floor - 1, "#d9a83a", 1, ROOM); s.line(a, y + 3, a + 4, floor - 1, "#b98a34", 1, ROOM); s.rect(a - 2, y + 8, 5, 1, "#d9a83a", ROOM)
    elif kind == "metal":
        s.box(x, y, w, 3, "#dfe6ec", "#ffffff"); s.box(x + 4, y + 3, 2, h - 3, "#8b98a4"); s.box(x + w - 6, y + 3, 2, h - 3, "#8b98a4")
    elif kind == "oscura":
        s.box(x, y, w, 3, "#4a342b", "#7a5a45"); s.box(x + 1, y + 3, 12, h - 3, "#3b2922", "#5b4033"); s.box(x + w - 13, y + 3, 12, h - 3, "#3b2922", "#5b4033")
        for a in (x + 6, x + w - 8):
            s.put(a, y + 6, "#e9b93c", ROOM); s.put(a, y + 11, "#e9b93c", ROOM)
    elif kind == "puerta":                             # una puerta sobre dos cajoneras de color
        s.box(x, y, w, 3, "#e7a3b5", "#fbd3dd"); s.box(x + 2, y + 3, 11, h - 3, "#6f62a8", "#978bd0"); s.box(x + w - 13, y + 3, 11, h - 3, "#4fa3a8", "#83cfd2")
        for a in (x + 6, x + w - 9):
            s.rect(a, y + 6, 3, 1, "#ffffff", ROOM); s.rect(a, y + 11, 3, 1, "#ffffff", ROOM)
    else:                                              # tronco partido
        s.box(x, y, w, 4, "#a8794a", "#d8ac74"); s.rect(x + 3, y + 2, w - 9, 1, "#8b6038", ROOM)
        for a in (x + 4, x + w - 8):
            s.box(a, y + 4, 4, h - 4, "#7d5a3a", "#94704a")


def mill(s, x, floor, accent="#e0674f"):
    """La cinta de correr de quien no sabe estar sentado."""
    s.box(x, floor - 4, 33, 4, "#23282e", "#5a646e")
    for i in range(x + 2, x + 32, 4):
        s.put(i, floor - 3, "#7b8791", ROOM)
    s.line(x + 31, floor - 5, x + 33, floor - 12, "#aeb9c2", 2, ROOM); s.box(x + 30, floor - 14, 6, 2, accent)


# ------------------------------------------------------------------ cosas de pared


def frame(s, x, y, kind):
    """Cuadros y carteles."""
    if kind == "volcan":
        s.box(x, y, 16, 13, "#f4b27a", "#5b4733", "#5b4733"); s.art(["...rr...", "..kkkk..", ".kkkkkk.", "kkkkkkkk"], x + 4, y + 7, {"r": "#ff8a35", "k": "#6b4a3c"}, line=None); s.rect(x + 2, y + 3, 3, 3, "#fff0c0", ROOM)
    elif kind == "fosil":
        s.box(x, y, 17, 13, "#efe4c8", "#8a6848", "#8a6848")
        for t in np.arange(0, 3.2 * np.pi, .1):
            s.put(x + 8 + .42 * t * np.cos(t), y + 6 + .42 * t * np.sin(t), "#a0764a", ROOM)
    elif kind == "grafica":
        s.box(x, y, 20, 14, "#eef2f0", "#ffffff")
        for i, h in enumerate((3, 5, 4, 7, 9)):
            s.rect(x + 3 + i * 3, y + 12 - h, 2, h, "#4d93dc" if i < 4 else "#e9a23c", ROOM)
    elif kind == "comic":
        s.box(x, y, 19, 24, "#ffffff", "#ffffff")
        for a, b, w, h, col in ((1, 1, 10, 9, "#f7a8bd"), (12, 1, 6, 9, "#ffe08a"), (1, 11, 6, 12, "#8fd3e0"), (8, 11, 10, 6, "#c7b6f0"), (8, 18, 10, 5, "#f7a8bd")):
            s.rect(x + a, y + b, w, h, col, ROOM)
        s.art(["kk.", "kkk", ".k."], x + 4, y + 4, {"k": "#2b2430"}, line=None); s.art([".k.", "kkk"], x + 11, y + 13, {"k": "#2b2430"}, line=None); s.rect(x + 3, y + 15, 2, 5, "#2b2430", ROOM)
    elif kind == "hojas":                              # paginas colgadas de una cuerda
        s.rect(x, y, 30, 1, "#5b5060", ROOM)
        for i, col in enumerate(("#ffffff", "#fdeef2", "#ffffff", "#eef0ff")):
            s.box(x + 1 + i * 7, y + 1 + i % 2, 5, 7, col); s.rect(x + 2 + i * 7, y + 3 + i % 2, 3, 1, "#8d86ad", ROOM); s.rect(x + 2 + i * 7, y + 5 + i % 2, 2, 1, "#e98aa0", ROOM)
    elif kind == "calendario":
        s.box(x, y, 15, 14, "#ffffff"); s.rect(x, y, 15, 3, "#c8453a", ROOM)
        for j in range(3):
            for i in range(4):
                s.rect(x + 2 + i * 3, y + 5 + j * 3, 2, 1, "#c8453a" if (i, j) == (2, 1) else "#aab2b8", ROOM)
    elif kind == "corcho":
        s.box(x, y, 22, 15, "#c99a5f", "#e2b57c")
        for a, b, col in ((2, 2, "#fff3c4"), (9, 1, "#9fd8cf"), (15, 3, "#f7a8bd"), (3, 9, "#cfe0ea"), (12, 8, "#fff3c4")):
            s.rect(x + a, y + b, 5, 5, col, ROOM); s.put(x + a + 2, y + b, "#c8453a", ROOM)
    elif kind == "reloj":
        s.art([".WWWW.", "WWWkWW", "WWWkWW", "WWWkkW", "WWWWWW", ".WWWW."], x, y, {"W": "#fbf6e6", "k": "#2b2520"})
    elif kind == "neon":                               # rayo de neon
        s.art(["...ll", "..ll.", ".llll", "...l.", "..l..", ".l..."], x, y, {"l": "#8fe0ff"}, glow="l", line="#2b4a66")
    elif kind == "medallas":
        s.rect(x, y, 22, 1, WOOD_L, ROOM)
        for i, col in enumerate(("#e9b93c", "#c3cad0", "#e9b93c", "#c98b52")):
            s.rect(x + 2 + i * 5, y + 1, 1, 4, "#c8453a" if i % 2 else "#4d93dc", ROOM); s.art(["oo", "oo"], x + 2 + i * 5, y + 5, {"o": col})


def kanban(s, x, y, w=30):
    """El tablero de tareas del proyecto."""
    s.box(x, y, w, 24, "#f6f4ea", "#ffffff")
    for i, (col, n) in enumerate((("#e2574c", 2), ("#f2c14e", 1), ("#4fb8a3", 4))):
        a = x + 2 + i * (w - 2) // 3
        s.rect(a, y + 2, (w - 8) // 3, 1, col, ROOM)
        for j in range(n):
            s.rect(a, y + 5 + j * 4, (w - 8) // 3, 3, mix(col, "#ffffff", .45), ROOM); s.rect(a + 1, y + 6 + j * 4, 3, 1, mix(col, "#000000", .25), ROOM)


def shelf(s, x, y, w, seed, kind="libros"):
    """Balda de pared."""
    if kind == "libros":
        books(s, x + 1, y, w - 2, seed, ["#e0a94a", "#6f9a86", "#e9dcc0", "#8c3b2a", "#7f94ab", "#d06e4c"])
    elif kind == "manga":
        for i in range(x + 1, x + w - 2, 2):
            col = ["#f7a8bd", "#ffffff", "#8fd3e0", "#ffe08a", "#c7b6f0", "#ffffff"][(i * 7 + seed) % 6]
            s.rect(i, y - 7, 2, 7, col, ROOM); s.put(i, y - 5, "#e2574c", ROOM); s.put(i + 1, y - 2, mix(col, "#000000", .3), ROOM)
    elif kind == "carpetas":
        for i, a in enumerate(range(x + 1, x + w - 3, 4)):
            col = ["#2f5d7c", "#8c3b2a", "#2f5d7c", "#b98a34"][(i + seed) % 4]
            s.rect(a, y - 9, 3, 9, col, ROOM); s.rect(a, y - 7, 3, 2, "#f4efe2", ROOM); s.put(a + 1, y - 2, "#e8d3a4", ROOM)
    elif kind == "tarros":
        for i, a in enumerate(range(x + 1, x + w - 4, 6)):
            s.art([".cc.", "gttg", "gttg", "gttg"], a, y - 5, {"c": "#c98f3a", "g": "#d5e4e0", "t": ["#8f5a34", "#5f8a4a", "#c96a4a", "#e0a94a"][(i + seed) % 4]}, line=None)
    s.rect(x, y, w, 1, WOOD_L, ROOM); s.rect(x, y + 1, w, 1, WOOD_D, ROOM)


# ------------------------------------------------------------------ cosas de suelo


def pot(s, x, floor, size=9, tone="#c9784f", w=7, spread=1.2):
    leafy(s, x + w // 2, floor - 6, size, spread=spread)
    s.art(["P" * w, "P" * w, "." + "P" * (w - 2) + ".", "." + "P" * (w - 2) + "."], x, floor - 5, {"P": tone})


def cactus(s, x, floor):
    s.art(["..GG..", "..Gg..", "G.Gg.G", "GgGggG", ".GGgg.", "..Gg..", "..Gg.."], x, floor - 12, {"G": "#4f8f55", "g": "#7fbb70"})
    s.art(["PPPPPP", ".PPPP.", ".PPPP."], x, floor - 4, {"P": "#e0674f"})


def boxes(s, x, floor, spots):
    for a, b, w, h in spots:
        s.box(x + a, floor - b - h, w, h, "#c39a66", "#e0bd8c"); s.rect(x + a + w // 2 - 1, floor - b - h, 2, h, "#e9d9b4", ROOM)


def puff(s, x, floor, tone, lit):
    s.art(["...LLLL....", ".LLTTTTTT..", ".LTTTTTTTT.", "LTTTTTTTTTT", "TTTTTTTTTTT", "TTTTTTTTTTT", ".TTTTTTTTT."], x, floor - 7, {"T": tone, "L": lit})


def copier(s, x, floor):
    s.box(x, floor - 24, 22, 23, "#d5dbdf", "#f3f5f4", "#aab2b8"); s.box(x - 1, floor - 28, 24, 4, "#5b656c", "#8b98a4")
    s.rect(x + 3, floor - 21, 6, 3, "#1b2b26", ROOM); s.rect(x + 4, floor - 20, 3, 1, "#7fe0a0", ROOM, True); s.rect(x + 12, floor - 20, 7, 1, "#5b656c", ROOM)
    for y in (floor - 14, floor - 8):
        s.rect(x + 1, y, 20, 1, "#8b98a4", ROOM); s.rect(x + 9, y + 2, 4, 1, "#5b656c", ROOM)
    s.rect(x + 15, floor - 29, 6, 1, "#ffffff", ROOM)


def fridge(s, x, floor, tone="#e2574c", lit="#f29a86"):
    s.box(x, floor - 33, 15, 33, tone, lit); s.rect(x, floor - 22, 15, 1, mix(tone, "#000000", .35), ROOM)
    s.rect(x + 2, floor - 29, 1, 5, "#f6f0de", ROOM); s.rect(x + 2, floor - 19, 1, 8, "#f6f0de", ROOM); s.rect(x + 8, floor - 30, 4, 4, "#fff3c4", ROOM)


def lamp_floor(r, x, tone="#e9b93c"):
    s, floor = r.s, r.floor
    s.line(x, floor - 32, x, floor - 1, "#3b3a40", 1, ROOM); s.rect(x - 3, floor - 1, 7, 1, "#3b3a40", ROOM)
    s.art(["..TT..", ".TTTT.", "TTTTTT", "LLLLLL"], x - 3, floor - 36, {"T": tone, "L": "#fff0bf"}, glow="L")
    r.light(x, floor - 30, 34, "#ffd9a0", .7)


def strip(r, x, w, col="#e8f3ff", rad=50, power=.7):
    """Tira de luz en el techo."""
    r.s.rect(x, 1, w, 1, col, ROOM, True)
    for a in range(x + min(w // 2, 18), x + w, 36):
        r.light(a, 2, rad, col, power)


def bulbs(s, x, w, y=3, tones=("#ffe3a0", "#ffc861")):
    """Guirnalda: el cable cuelga de un gancho a otro, mas o menos cada 16 pixeles."""
    span = w / max(1, round(w / 16))
    for i in range(w):
        drop = round(2.6 * (1 - (i % span / span * 2 - 1) ** 2))
        s.put(x + i, y + drop, "#3a2429", ROOM)
        if i % 8 == 4:
            for j in (1, 2):
                s.put(x + i, y + drop + j, tones[i // 8 % len(tones)], ROOM, True)


# ------------------------------------------------------------------ puestos: silla, mesa y pantalla de cada asistente
# `c` es la esquina de la celda del dinosaurio (60 px) y devuelve donde va la pantalla animada.


def spot_claude(s, c, floor, table, seat, tones=("#c98f3a", "#e9b95e"), w=39):
    chair(s, c + 7, floor, *tones, seat)
    desk(s, c + 34, floor - 14, w, table, floor)
    monitor(s, c + 44, floor - 36)
    return c + 45, floor - 35


def spot_codex(s, c, floor, table, w=38, accent="#e0674f"):
    mill(s, c - 1, floor, accent)
    desk(s, c + 35, floor - 15, w, table, floor)
    monitor(s, c + 41, floor - 34, 1, "#20262d", "#4d5b69")
    return c + 42, floor - 33


def spot_trex(s, c, floor, table, w=36):
    desk(s, c + 40, floor - 17, w, table, floor)
    monitor(s, c + 46, floor - 38, 3)
    return c + 47, floor - 37
