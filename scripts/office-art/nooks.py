"""Cuartitos de los estilos nieve, espacio, circo y papel, y la sala de espera de la planta baja.

Como en `offices.py`, cada uno se dibuja 14 pixeles mas ancho de su minimo: la app recorta por la derecha lo que sobra.
"""
import numpy as np

from bodies import WOOD, WOOD_D
from canvas import ROOM
from font import write
from furniture import boards, bulbs, dots, frame, lamp_floor, pane, pot, shelf, slats, stripes, strip, tiles

LOG, DECK, SAWDUST, TATAMI = ["#8a5a3a", "#5c3a26"], ["#8fa0b5", "#46536a"], ["#d8a866", "#9c6f3c"], ["#c9b878", "#8f8048"]
plaid = lambda dark, mid: lambda x, y: dark if x % 12 < 4 and y % 12 < 4 else mid if x % 12 < 4 or y % 12 < 4 else None
stars = lambda *cols: lambda x, y: cols[(x + y) % len(cols)] if (x * 31 + y * 57 + x * y) % 67 == 0 else None
scales = lambda col: lambda x, y: col if abs(np.hypot((x + (y // 5 % 2) * 5) % 10 - 4.5, y % 5 - 5) - 4.4) < .55 else None
petals = lambda col: lambda x, y: col if (x * 7 + y * 11) % 43 < 2 else None


def disc(s, cx, cy, n, col, glow=False):
    for j in range(-n - 1, n + 2):
        for i in range(-n - 1, n + 2):
            if np.hypot(i, j) <= n + .35:
                s.put(cx + i, cy + j, col(i, j) if callable(col) else col, ROOM, glow)


# ------------------------------------------------------------------ nieve: un refugio de montana


def stove(r):
    """La estufa de lena, con las botas secandose."""
    f = r.floor
    with r.draw() as s:
        r.paint("#b5794a", "#7d4e30", "#e9c79a", LOG, boards("#9c6540", 8), 10)
        s.box(19, 0, 4, f - 22, "#34383c", "#5a6066"); s.rect(18, 13, 6, 2, "#23262a", ROOM)
        s.box(12, f - 23, 18, 18, "#34383c", "#5a6066", "#23262a"); s.box(10, f - 25, 22, 2, "#4a5056", "#6b737a")
        s.box(14, f - 5, 2, 4, "#23262a"); s.box(26, f - 5, 2, 4, "#23262a")
        s.rect(15, f - 19, 12, 9, "#7a2a12", ROOM, True)
        s.art([".....y......", "..y.yy..y...", ".yyoyyoyyo..", "oyyooyyooyo.", "oooyyooyyooo", "oooooooooooo"], 15, f - 16, {"y": "#ffe08a", "o": "#ff9a3c"}, glow="yo", line=None)
        s.rect(20, f - 7, 3, 1, "#c9a227", ROOM)
        for x, y in ((35, 3), (41, 3), (47, 3), (53, 3), (38, 8), (44, 8), (50, 8), (41, 13), (47, 13)):           # lenera
            s.box(x - 1, f - y - 2, 5, 4, "#c98f5a", "#e9b980", "#8a5a34"); s.put(x + 1, f - y, "#7d4e30", ROOM)
        s.art(["RR..", "RR..", "RR..", "RRR.", "RRRR", "kkkk"], 2, f - 6, {"R": "#a8463f", "k": "#2b2520"}); s.rect(2, f - 7, 2, 1, "#f4f8fa", ROOM)
        s.line(0, 9, 17, 11, "#5b4733", 1, ROOM); s.line(24, 11, 56, 8, "#5b4733", 1, ROOM)                         # y lo mojado, tendido
        for x, col in ((4, "#3f6f8f"), (10, "#3f6f8f"), (30, "#d9534a"), (37, "#e9b93c")):
            s.art(["ww.", "CCC", "CCC", "CC."] if x < 20 else ["www", "CCC", "CCC", "CCC", "CCC", "f.f"], x, 11, {"w": "#f4f8fa", "C": col, "f": "#f4f8fa"})
        r.light(21, f - 14, 46, "#ffae5e", 1.0); r.light(40, 8, 44, "#ffd9a0", .5)


def skis(r):
    """Los esquis, el trineo y el gorro de quien acaba de bajar."""
    f = r.floor
    with r.draw() as s:
        r.paint("#7fa6c2", "#5b3f2e", "#eaf3f7", LOG, dots("#a9c8da", 8), 12)
        for x, col, lit in ((5, "#d9534a", "#ff9a86"), (10, "#d9534a", "#ff9a86"), (17, "#f2c14e", "#ffe9a6"), (22, "#f2c14e", "#ffe9a6")):
            s.box(x, 9, 3, f - 9, col, lit); s.rect(x, 8, 2, 1, col, ROOM); s.rect(x, 26, 3, 3, "#34383c", ROOM); s.rect(x + 1, 13, 1, 9, lit, ROOM)
        s.rect(2, 19, 27, 2, WOOD, ROOM); s.rect(2, 21, 27, 1, WOOD_D, ROOM)
        for x in (28, 32):                                       # bastones
            s.line(x, 20, x, f - 1, "#e3eaee", 1, ROOM); s.box(x - 1, 17, 2, 4, "#34383c", line=None); s.rect(x - 1, f - 5, 3, 1, "#34383c", ROOM)
        s.put(43, 5, "#34383c", ROOM); s.line(43, 6, 39, 9, "#5b4733", 1, ROOM); s.line(43, 6, 47, 9, "#5b4733", 1, ROOM)             # trineo colgado de su cuerda
        s.art([".RR....RR.", "R..R..R..R", "R.LLLLLL.R", "R.WWWWWW.R", "R.R....R.R", "R.LLLLLL.R", "R.WWWWWW.R", "R.R....R.R", "R.LLLLLL.R", "R.WWWWWW.R", "R.R....R.R", "R.LLLLLL.R", "R.WWWWWW.R", "R.R....R.R", "R........R"], 38, 10, {"R": "#c8343c", "L": "#e9b980", "W": "#c98f5a"}, line=None)
        s.box(37, f - 9, 14, 9, "#94673c", "#bd8f58"); s.art(["..ww..", ".RRRR.", "RRRRRR", "wwwwww"], 40, f - 13, {"w": "#f4f8fa", "R": "#d9534a"})
        strip(r, 4, 40, "#e6f4ff", 54, .85)


def cablecar(r):
    """El mirador: la cabina roja va subiendo a la cumbre."""
    f = r.floor
    with r.draw() as s:
        r.paint("#c99a68", "#7d4e30", "#f0d9b8", LOG, boards("#b78856", 8), 12)
        s.box(4, 5, 54, 26, "#a9d8ee", "#c9e8f6", line="#f4f8fa")
        for x in range(4, 58):
            for top, col, snow in ((26 - 15 * max(0, 1 - abs(x - 40) / 19), "#6f8fae", 5), (29 - 14 * max(0, 1 - abs(x - 15) / 15), "#8fabc4", 4), (28 - 2 * np.sin(x / 6), "#eef6fa", 0)):
                for y in range(int(round(top)), 31):
                    s.put(x, y, "#f7fbfd" if snow and y < top + snow + (x % 3 == 0) and top < 24 else col, ROOM)
        s.line(4, 21, 57, 7, "#34383c", 1, ROOM)
        s.line(27, 14, 27, 16, "#34383c", 1, ROOM); s.box(22, 17, 11, 8, "#d9534a", "#ff9a86"); s.rect(23, 19, 4, 3, "#fff3c4", ROOM, True); s.rect(28, 19, 4, 3, "#fff3c4", ROOM, True)
        s.rect(3, 31, 56, 1, "#cfdde6", ROOM); s.rect(30, 5, 1, 0, "#f4f8fa", ROOM)
        s.box(8, f - 11, 32, 3, "#c98f5a", "#e9b980"); s.box(11, f - 8, 3, 8, "#7d4e30"); s.box(34, f - 8, 3, 8, "#7d4e30")
        s.box(13, f - 14, 9, 3, "#a8463f", "#d97b6f"); s.art([".kk", "kkk", "k.k"], 28, f - 14, {"k": "#34383c"}); s.rect(31, f - 14, 2, 1, "#8fe0ff", ROOM)
        pot(s, 47, f, 8, "#3f6f8f", 7)
        r.light(26, 14, 50, "#eaf6ff", .8); r.light(24, 36, 34, "#ffd9a0", .5)


def cocoa(r):
    """Chocolate caliente, con nubes."""
    f = r.floor
    with r.draw() as s:
        r.paint("#a8463f", "#5b3a2a", "#f0d9b8", LOG, plaid("#7f2f2b", "#963d37"), 12)
        s.box(3, 5, 30, 10, "#5b3a2a", "#7d5a45"); write(s, 6, 7, "CACAO", "#ffe9b0")
        shelf(s, 3, 25, 34, 1, "tarros")
        s.box(2, f - 16, 36, 3, "#c98f5a", "#e9b980"); s.box(4, f - 13, 32, 13, "#7d4e30", "#94603c")
        for x in range(8, 36, 7):
            s.rect(x, f - 11, 1, 10, "#5c3a26", ROOM)
        s.art([".kkkkkk.", "PPPPPPPP", "PPPPPPPPp", "PPPPPPPP.p", "PPPPPPPPp", ".PPPPPP."], 6, f - 22, {"k": "#34383c", "P": "#d9534a", "p": "#a8463f"})
        for x, col in ((20, "#f4f8fa"), (28, "#8fc6dc")):
            s.art(["wwpw.", "CCCCC", "CCCC.C", "CCCCC", "CCCC."], x, f - 21, {"w": "#ffffff", "p": "#f7c6cf", "C": col})
        s.box(42, f - 13, 7, 2, "#c98f5a", "#e9b980"); s.box(43, f - 11, 1, 11, "#5c3a26", line=None); s.box(47, f - 11, 1, 11, "#5c3a26", line=None)
        bulbs(s, 0, 54, 1)
        r.light(18, 20, 50, "#ffcf8f", .95); r.light(44, 10, 34, "#ffcf8f", .5)


# ------------------------------------------------------------------ espacio: una estacion en orbita


def porthole(r):
    """El ojo de buey, con la Tierra al otro lado."""
    f = r.floor
    with r.draw() as s:
        r.paint("#dfe5ec", "#7f92ac", "#5fd0e0", DECK, tiles("#cdd5df", 12), 12)
        cx, cy = 24, 20
        disc(s, cx, cy, 18, "#1e1a18"); disc(s, cx, cy, 17, lambda i, j: "#eef3f7" if i + j < -6 else "#aeb9c8"); disc(s, cx, cy, 14, "#1e1a18")
        sky = {(-9, -4), (-6, -9), (-2, -6), (1, -11), (4, -8), (8, -6), (10, -1), (-11, 1), (5, -3), (-4, -2)}
        dark = lambda i, j: "#e6eeff" if (i, j) in sky else "#131a33"
        disc(s, cx, cy, 13, dark, True)
        for j in range(-13, 14):                                  # solo asoma medio planeta
            for i in range(-13, 14):
                if np.hypot(i, j) <= 13.3 and np.hypot(i + 3, j - 12) <= 13:
                    edge = np.hypot(i + 3, j - 12)
                    land = (np.sin(i * .7 + 1) + np.cos(j * .9 + i * .3)) > .75
                    s.put(cx + i, cy + j, "#bfeaff" if edge > 12 else "#6fbf7a" if land else "#eef8ff" if 4 < edge < 7 and i > -4 and j % 3 == 0 else "#3f8fd8", ROOM, True)
        for a in range(8):
            s.put(cx + 15.6 * np.cos(a * np.pi / 4), cy + 15.6 * np.sin(a * np.pi / 4), "#5b6a80", ROOM)
        s.box(7, f - 9, 34, 4, "#e2733c", "#f7a87a"); s.box(11, f - 5, 26, 5, "#aeb9c8", "#dfe5ec")
        s.box(47, 8, 10, 18, "#46536a", "#6b7b94"); s.rect(49, 10, 6, 4, "#5fd0e0", ROOM, True); s.rect(49, 17, 2, 2, "#ff8a7a", ROOM, True); s.rect(53, 17, 2, 2, "#8fe0a0", ROOM, True); s.rect(49, 21, 6, 1, "#8fa0b5", ROOM)
        strip(r, 2, 54, "#dff6ff", 56, .7); r.light(cx, cy, 34, "#9fc8ff", .7)


def bunks(r):
    """Dos capsulas para la siesta en gravedad cero."""
    f = r.floor
    with r.draw() as s:
        r.paint("#c7ccd6", "#e2733c", "#ffffff", DECK, tiles("#b6bdc9", 12), 8)
        for y, col, lit in ((6, "#e2733c", "#ffb48a"), (27, "#4a6fc0", "#8fb0f0")):
            s.box(3, y, 33, 18, "#eef3f7", "#ffffff", "#aeb9c8"); s.box(6, y + 3, 27, 12, "#2c3466", "#46518f")
            s.rect(7, y + 4, 25, 1, "#fff0c4", ROOM, True)
            s.rect(7, y + 11, 25, 3, "#dfe5ec", ROOM); s.box(8, y + 8, 6, 3, "#ffffff", line=None); s.rect(16, y + 9, 16, 5, col, ROOM); s.rect(16, y + 9, 16, 1, lit, ROOM); s.rect(20, y + 9, 1, 5, lit, ROOM)
            r.light(18, y + 6, 24, "#ffe6b0", .75)
        for x in (39, 45):
            s.rect(x, 4, 1, f - 4, "#5b6a80", ROOM)
        for y in range(8, f - 2, 6):
            s.rect(39, y, 7, 1, "#8fa0b5", ROOM)
        s.box(48, 10, 3, 6, "#46536a"); s.rect(48, 11, 3, 2, "#5fd0e0", ROOM, True)
        strip(r, 6, 26, "#dff6ff", 44, .45)


def hydro(r):
    """El huerto sin tierra, bajo su luz rosa."""
    f = r.floor
    with r.draw() as s:
        r.paint("#4a3f78", "#2c2650", "#b9a5ff", DECK, stars("#8f7fd0", "#6b5ea8"), 8)
        s.rect(4, 4, 2, f - 4, "#c3cad8", ROOM); s.rect(49, 4, 2, f - 4, "#c3cad8", ROOM)
        for n, y in enumerate((17, 32, 47)):
            s.box(3, y, 49, 4, "#eef3f7", "#ffffff", "#aeb9c8"); s.rect(6, y - 13, 43, 1, "#ff9fe0", ROOM, True)
            for i, x in enumerate(range(7, 48, 8)):
                kind = (i + n) % 3
                if kind == 0:                                    # lechuga
                    s.art([".gGg.", "gGGGg", "GGgGG"], x, y - 3, {"g": "#a6e07f", "G": "#5fb35a"}, line=None)
                elif kind == 1:                                  # tomatera
                    s.art(["..g..", ".gGR.", "RgG..", "..Gg.", ".gGR.", "..G.."], x, y - 6, {"g": "#7fcf70", "G": "#3f8f4a", "R": "#ff6a5a"}, line=None)
                else:                                            # brotes
                    s.art(["g.g.g", ".G.G.", ".G.G."], x, y - 3, {"g": "#c9f0a0", "G": "#5fb35a"}, line=None)
            r.light(27, y - 11, 34, "#ff9fe0", .62)
        s.line(51, 48, 53, 6, "#5fd0e0", 1, ROOM)


def airlock(r):
    """El traje de paseo, junto a la escotilla."""
    f = r.floor
    with r.draw() as s:
        r.paint("#dfe5ec", "#7f92ac", "#5fd0e0", DECK, tiles("#cdd5df", 12), 12)
        s.box(3, 4, 18, 2, "#5b6a80", "#8fa0b5"); s.line(12, 6, 12, 8, "#5b6a80", 1, ROOM)
        s.art([".....WWWWWW....", "....WWWWWWWW...", "....WvvvvvvW...", "....WvLvvvvW...", "....WvvvvvvW...", "....WWWWWWWW...", "...OOWWWWWWOO..", "..WWWWWWWWWWWW.", ".WWWWWWWWWWWWWW", ".WW.WWCCCCWW.WW", ".WW.WWCrgCWW.WW", ".WW.WWCCCCWW.WW", ".WW.WWWWWWWW.WW", ".OO.WWWWWWWW.OO", ".kk.WWWWWWWW.kk", "....WWWWWWWW...", "....WWW..WWW...", "....WWW..WWW...", "....WWW..WWW...", "....OOO..OOO...",
               "....WWW..WWW...", "....WWW..WWW...", "...kkkk..kkkk.."], 4, 9, {"W": "#f7fafc", "v": "#f2b04a", "L": "#fff3c4", "O": "#e2733c", "C": "#8fa0b5", "r": "#ff6a5a", "g": "#7fe0a0", "k": "#46536a"})
        disc(s, 39, 27, 14, "#1e1a18"); disc(s, 39, 27, 13, lambda i, j: "#eef3f7" if i + j < -5 else "#aeb9c8")
        for a in np.arange(0, 2 * np.pi, .045):                   # franjas de aviso en el aro
            for n in (10.6, 11.4):
                s.put(39 + n * np.cos(a), 27 + n * np.sin(a), "#f2c14e" if int(a * 16 / np.pi) % 2 else "#2b2520", ROOM)
        disc(s, 39, 27, 9, "#7f92ac"); disc(s, 39, 27, 8, "#9fb0c6")
        s.line(33, 21, 45, 33, "#46536a", 2, ROOM); s.line(45, 21, 33, 33, "#46536a", 2, ROOM); disc(s, 39, 27, 2, "#e2733c")
        s.box(33, 5, 12, 4, "#46536a"); s.rect(35, 6, 8, 2, "#8fe0a0", ROOM, True)
        s.rect(26, f - 2, 27, 2, "#f2c14e", ROOM)
        for x in range(27, 53, 6):
            s.rect(x, f - 2, 3, 2, "#2b2520", ROOM)
        strip(r, 2, 46, "#dff6ff", 54, .8)


# ------------------------------------------------------------------ circo


def popcorn(r):
    """El carrito de palomitas."""
    f = r.floor
    with r.draw() as s:
        r.paint("#2f4fa0", "#1f3470", "#f2c14e", SAWDUST, stars("#f2d27a", "#8fa6e0"), 10)
        for i in range(32):                                       # toldo a rayas, con ondas
            col = "#d9484a" if i // 4 % 2 else "#fff3d4"
            s.rect(4 + i, 9, 1, 5 + (1 if i % 4 in (1, 2) else 0), col, ROOM)
        s.box(3, 7, 34, 2, "#f2c14e", "#ffe9a6")
        for x in (6, 33):
            s.rect(x, 14, 1, 18, "#f2c14e", ROOM)
        s.box(8, 17, 24, 15, "#ffe9b0", "#fff8e0", line="#8a6a1e")
        for y in range(23, 32):
            for x in range(8, 32):
                if y > 24 + 2 * np.sin(x / 2.6):
                    s.put(x, y, "#fffaf0" if (x * 3 + y * 5) % 7 < 4 else "#ffd97a", ROOM, True)
        s.box(16, 17, 8, 3, "#c98f3a", "#f2c14e"); s.put(20, 21, "#fffaf0", ROOM, True); s.put(17, 22, "#fffaf0", ROOM, True)
        s.box(5, 33, 30, 10, "#d9484a", "#f58a80"); write(s, 9, 35, "POP", "#fff3d4"); s.rect(25, 36, 7, 4, "#fff3d4", ROOM); s.rect(27, 36, 1, 4, "#d9484a", ROOM); s.rect(30, 36, 1, 4, "#d9484a", ROOM)
        s.line(35, 34, 39, 30, "#8a6a1e", 2, ROOM)
        for x in (11, 28):
            disc(s, x, f - 5, 5, "#1e1a18"); disc(s, x, f - 5, 4, "#f2c14e"); disc(s, x, f - 5, 3, "#5b3a2a"); s.rect(x - 3, f - 5, 7, 1, "#f2c14e", ROOM); s.rect(x, f - 8, 1, 7, "#f2c14e", ROOM)
        s.art(["wyw.", "RwRw", "RwRw", ".wRw"], 43, f - 4, {"w": "#fff3d4", "y": "#ffd97a", "R": "#d9484a"})
        r.light(20, 25, 38, "#ffe0a0", 1.0); r.light(42, 8, 40, "#ffe0a0", .5)


def cannon(r):
    """El canon del hombre bala; aqui, dinosaurio bala."""
    f = r.floor
    with r.draw() as s:
        r.paint("#f3e6c8", "#c8343c", "#f2c14e", SAWDUST, stripes("#d9484a", 6), 10)
        for y in range(8, f):                                    # tubo inclinado: `i` va hacia la boca y `n`, a lo ancho
            for x in range(4, 40):
                i, n = (x - 10) * .87 - (y - f + 12) * .5, -(x - 10) * .5 - (y - f + 12) * .87
                wide = 6.6 if i > 21 else 5.4
                if -3 <= i <= 26 and abs(n) <= wide + 1:
                    s.put(x, y, "#1e1a18" if abs(n) > wide or i > 25 or i < -2 else "#f2c14e" if 5 < i < 7.6 or i > 21 else "#6f8fe0" if n > 2.4 else "#2f4fa0", ROOM)
        s.art(["..y..", "yyyyy", ".yyy.", ".y.y."], 19, f - 23, {"y": "#ffe9a6"}, line=None)
        disc(s, 13, f - 7, 7, "#1e1a18"); disc(s, 13, f - 7, 6, "#d9484a"); disc(s, 13, f - 7, 4, "#5b3a2a"); s.rect(8, f - 7, 11, 1, "#f2c14e", ROOM); s.rect(13, f - 12, 1, 11, "#f2c14e", ROOM); disc(s, 13, f - 7, 1, "#f2c14e")
        s.line(3, f - 13, 0, f - 18, "#5b4733", 1, ROOM); s.put(0, f - 19, "#ff9a3c", ROOM, True); s.put(1, f - 19, "#ffe08a", ROOM, True)
        for n, col in ((9, "#d9484a"), (6, "#fff3d4"), (3, "#d9484a"), (1, "#f2c14e")):      # la diana, al otro lado
            disc(s, 46, 14, n, col)
        for i, (x, y) in enumerate(((36, 8), (32, 14), (38, 20), (30, 6), (41, 26), (35, 28))):
            s.rect(x, y, 1 + i % 2, 1, ("#4fb8a3", "#2f4fa0", "#f2c14e")[i % 3], ROOM)
        s.box(35, f - 7, 13, 6, "#2f4fa0", "#6f8fe0"); s.art([".RRRR.", "RRwRRR", "RRRRRR", "k....k"], 38, f - 11, {"R": "#d9484a", "w": "#fff3d4", "k": "#2b2520"})
        r.light(24, 12, 54, "#ffe6b0", .95)


def trapeze(r):
    """El trapecio, con su red."""
    f = r.floor
    with r.draw() as s:
        r.paint("#2f8f8a", "#1d5c5a", "#f2c14e", SAWDUST, dots("#5fb8b0", 8), 10)
        for i in range(54):                                      # techo de lona
            s.rect(i, 0, 1, 4 + round(2 * abs(np.sin(i * np.pi / 9))), "#d9484a" if i // 9 % 2 else "#fff3d4", ROOM)
        for x in (3, 9):
            s.rect(x, 6, 1, f - 6, "#e9dcc0", ROOM)
        for y in range(10, f - 1, 5):
            s.rect(3, y, 7, 1, "#c98f5a", ROOM)
        s.line(19, 4, 23, 22, "#fff3d4", 1, ROOM); s.line(31, 4, 35, 22, "#fff3d4", 1, ROOM); s.box(21, 22, 16, 2, "#f2c14e", "#ffe9a6")
        for x, col in ((23, "#d9484a"), (33, "#d9484a")):
            s.rect(x, 21, 2, 1, col, ROOM)
        for i in range(12, 54):                                  # red
            y = f - 12 + round(3 * np.sin((i - 12) / 40 * np.pi))
            s.put(i, y, "#fff3d4", ROOM)
            for j in range(1, 5):
                if (i + j) % 4 == 0 or (i - j) % 4 == 0:
                    s.put(i, y + j, "#d8c9a0", ROOM)
        s.box(11, f - 14, 2, 14, "#c8343c", "#f07a76"); s.box(51, f - 14, 2, 14, "#c8343c", "#f07a76")
        disc(s, 43, 12, 2, "#f2c14e", True); s.line(43, 4, 43, 9, "#1e1a18", 1, ROOM)
        r.light(28, 14, 50, "#fff0c4", 1.0); r.light(43, 12, 26, "#ffe08a", .5)


def mirrors(r):
    """El camerino: espejo de bombillas, narices y pelucas."""
    f = r.floor
    with r.draw() as s:
        r.paint("#f2c14e", "#c8343c", "#fff3d4", SAWDUST, stripes("#e9ae33", 6), 12)
        s.box(5, 5, 26, 24, "#8a2f3a", "#c8505c"); s.box(8, 8, 20, 18, "#7fa9b8", "#a9cdd8", line=None)
        s.line(11, 20, 19, 9, "#b9dbe4", 2, ROOM); s.line(17, 23, 25, 12, "#a4cad6", 1, ROOM)
        for i in range(6):
            for x, y in ((6, 7 + i * 4), (29, 7 + i * 4), (6 + i * 4.6, 6), (6 + i * 4.6, 27)):
                s.put(x, y, "#fffbe6", ROOM, True)
        s.box(2, f - 17, 34, 3, "#fff3d4", "#ffffff"); s.box(4, f - 14, 3, 14, "#c98f5a"); s.box(31, f - 14, 3, 14, "#c98f5a"); s.box(18, f - 14, 13, 6, "#e9dcc0", "#ffffff"); s.put(24, f - 11, "#c8343c", ROOM)
        for x in (6, 11):                                        # narices
            s.art(["RR", "RR"], x, f - 19, {"R": "#e2342f"}); s.put(x, f - 19, "#ff9a86", ROOM)
        s.art([".O.O.O.", "OOOOOOO", "OO...OO", "OO...OO"], 17, f - 21, {"O": "#ff8a35"}); s.art([".PP.", "PPPP", "wwww"], 27, f - 20, {"P": "#6f62a8", "w": "#fff3d4"})
        s.box(12, f - 8, 11, 3, "#c8343c", "#f07a76"); s.box(17, f - 5, 1, 5, "#3b3a40", line=None); s.rect(14, f - 1, 7, 1, "#3b3a40", ROOM)
        s.rect(38, 9, 16, 1, "#8b98a4", ROOM); s.rect(39, 9, 1, f - 9, "#8b98a4", ROOM)
        for x, col, spot in ((41, "#2f4fa0", "#f2d27a"), (47, "#2f8f8a", "#d9484a")):
            s.art([".CC.", "CCCC", "CCpC", "CCCC", "CpCC", "CCCC", "CCpC", "CCCC", "CCCC", "CpCC", "CCCC"], x, 11, {"C": col, "p": spot})
        r.light(18, 22, 42, "#fff0c4", .75); r.light(42, 6, 30, "#fff0c4", .4)


# ------------------------------------------------------------------ papel: una casa japonesa


def shoji(s, x, y, w, h):
    s.box(x, y, w, h, "#fbf4de", "#ffffff", line="#2e2a28")
    for i in range(x + w // 3, x + w - 2, w // 3):
        s.rect(i, y, 1, h, "#4a3b30", ROOM)
    for j in range(y + 7, y + h - 2, 8):
        s.rect(x, j, w, 1, "#4a3b30", ROOM)


def tatami(r):
    """La sala del te."""
    f = r.floor
    with r.draw() as s:
        r.paint("#e6d9b8", "#4a3b30", "#2e2a28", TATAMI, slats("#d8c9a2", 6), 6)
        shoji(s, 3, 7, 25, f - 13); shoji(s, 47, 7, 25, f - 13)
        s.rect(0, 4, 72, 2, "#2e2a28", ROOM)
        s.box(32, 9, 11, 24, "#fbf4de", "#ffffff"); s.rect(31, 8, 13, 2, "#a8463f", ROOM); s.rect(31, 32, 13, 2, "#a8463f", ROOM)       # rollo colgado
        disc(s, 38, 16, 2, "#d9483c"); s.line(34, 27, 37, 21, "#4a5a78", 1, ROOM); s.line(37, 21, 40, 27, "#4a5a78", 1, ROOM); s.rect(34, 28, 8, 1, "#8fa0b5", ROOM)
        s.box(12, f - 9, 24, 3, "#5b4033", "#8a6a50"); s.box(14, f - 6, 3, 4, "#3a2a20"); s.box(31, f - 6, 3, 4, "#3a2a20")
        s.art([".kk.", "k..k", "TTTT", "TTTTT", "TTTT"], 20, f - 14, {"k": "#2e2a28", "T": "#5c6844"}); s.rect(15, f - 11, 3, 2, "#fbf4de", ROOM); s.rect(29, f - 11, 3, 2, "#fbf4de", ROOM)
        for x, col, lit in ((3, "#d9483c", "#f58a7a"), (38, "#4a5a78", "#7f92b8")):
            s.box(x, f - 3, 9, 3, col, lit)
        r.light(16, 20, 40, "#fff0cc", .75); r.light(40, 14, 40, "#fff0cc", .6)


def bonsai(r):
    """Un pino muy viejo y muy pequeno, ante la luna."""
    f = r.floor
    with r.draw() as s:
        r.paint("#2f3f5c", "#1d2638", "#d9c7a0", TATAMI, scales("#43567a"), 8)
        disc(s, 19, 19, 14, "#2e2a28"); disc(s, 19, 19, 13, "#fff3cf", True)
        s.box(5, f - 15, 28, 3, "#5b4033", "#8a6a50"); s.box(8, f - 12, 3, 12, "#3a2a20"); s.box(27, f - 12, 3, 12, "#3a2a20"); s.rect(11, f - 5, 16, 1, "#3a2a20", ROOM)
        s.box(12, f - 19, 15, 4, "#3f7f86", "#7fc0c4")
        for a, b, c, d in ((20, 33, 17, 27), (17, 27, 22, 22), (22, 22, 18, 16), (22, 23, 28, 19), (17, 27, 11, 24)):
            s.line(a, b, c, d, "#6b4630", 2, ROOM)
        for x, y, w in ((12, 13, 13), (23, 16, 11), (5, 21, 11), (16, 9, 7)):
            for i in range(w):
                top = round(2.2 * (1 - ((i - (w - 1) / 2) / (w / 2)) ** 2))
                for j in range(-top, 2):
                    s.put(x + i, y + j, "#8fc070" if j == -top else "#4f8f55" if (i + j) % 3 else "#356b42", ROOM)
        s.box(39, 6, 7, 21, "#fbf4de", "#ffffff"); s.line(42, 9, 41, 14, "#2e2a28", 1, ROOM); s.line(40, 17, 45, 17, "#2e2a28", 1, ROOM); s.line(43, 15, 41, 22, "#2e2a28", 1, ROOM); s.rect(43, 24, 2, 2, "#d9483c", ROOM)
        r.light(19, 19, 38, "#fff0c4", .95); r.light(42, 10, 26, "#fff0c4", .4)


def sand(r):
    """El jardin seco: arena peinada, tres piedras y un farol."""
    f = r.floor
    with r.draw() as s:
        r.paint("#a9b48a", "#5c6844", "#efe6cc", TATAMI, slats("#98a478", 4), 6)
        for x in range(0, 60, 4):                                # valla de bambu
            s.rect(x, 12, 3, 20, "#c9b468", ROOM); s.rect(x, 12, 1, 20, "#e6d690", ROOM); s.rect(x, 12, 3, 1, "#8f8048", ROOM); s.rect(x, 21, 3, 1, "#a8944e", ROOM)
        for y in (15, 27):
            s.rect(0, y, 60, 1, "#5b4733", ROOM)
        for y in range(32, f + 2):
            for x in range(60):
                near = min(np.hypot((x - 13) / 1.5, y - 41), np.hypot((x - 38) / 1.5, y - 44))
                line = int(near) % 3 == 0 if near < 9 else y % 3 == 0
                s.put(x, y, "#cfc3a4" if line else "#efe6d0", ROOM)
        for x, y, w, h in ((8, 34, 11, 8), (16, 38, 7, 5), (34, 40, 9, 5)):
            for i in range(w):
                top = h * (1 - ((i - (w - 1) / 2) / (w / 1.9)) ** 2) ** .5
                for j in range(int(top) + 1):
                    s.put(x + i, y + h - j, "#7fa060" if j > top - 1.6 and i < w * .6 else "#9aa0a4" if j > top - 2.4 else "#6f767c", ROOM)
        s.art(["...kk...", ".kkkkkk.", "kkkkkkkk", "..LLLL..", "..LkkL..", "..LLLL..", ".gggggg.", "...gg...", "...gg...", "...gg...", ".gggggg."], 25, 25, {"k": "#6f767c", "L": "#ffd98a", "g": "#8b9298"}, glow="L")
        s.art(["g..g", ".gG.", "gGg.", ".G.g", ".Gg.", ".G.."], 48, 27, {"g": "#8fc070", "G": "#4f8f55"}, line=None)
        r.light(29, 29, 30, "#ffd98a", .7); r.light(24, 6, 54, "#fff6d8", .8)


def ramen(r):
    """La barra de fideos, con su cortina y su farolillo."""
    f = r.floor
    with r.draw() as s:
        r.paint("#5b4033", "#3a2a20", "#d9c7a0", TATAMI, slats("#6b4c3d", 5), 8)
        s.box(0, 3, 60, 3, "#2e2a28", "#4a3b30")
        for i, x in enumerate(range(2, 44, 11)):                  # cortina
            s.rect(x, 6, 10, 10 - i % 2, "#c8343c", ROOM); s.rect(x, 6, 10, 1, "#8c1f28", ROOM)
            for px, py in ((4, 9), (5, 9), (3, 10), (6, 10), (4, 11), (5, 11)):
                s.put(x + px, py + 1, "#fff3d4", ROOM)
        s.line(49, 4, 49, 6, "#2e2a28", 1, ROOM); s.art([".kkkk.", "RRRRRR", "RrRrRr", "RRRRRR", "RrRrRr", "RRRRRR", ".kkkk."], 47, 7, {"k": "#2e2a28", "R": "#ff7a5a", "r": "#ffb08a"}, glow="Rr"); r.light(49, 11, 28, "#ff9a6a", .7)
        shelf(s, 4, 26, 36, 2, "tarros")
        s.box(1, f - 18, 46, 3, "#c98f5a", "#e9b980"); s.box(3, f - 15, 42, 15, "#8a5a3a", "#a8744e")
        for x in range(8, 45, 7):
            s.rect(x, f - 13, 1, 12, "#6b4630", ROOM)
        for x in (6, 20, 34):
            s.art(["..k..k..", "yywyyoyy", "BBBBBBBB", "BwBwBwBB", ".BBBBBB."], x, f - 22, {"k": "#8a5a3a", "y": "#ffe9a6", "w": "#fbf4de", "o": "#ff9a3c", "B": "#2f3f5c"})
        for x in (10, 28):
            s.box(x, f - 10, 9, 2, "#d9483c", "#f58a7a"); s.box(x + 4, f - 8, 1, 7, "#2e2a28", line=None); s.rect(x + 1, f - 1, 7, 1, "#2e2a28", ROOM)
        r.light(22, 18, 46, "#ffd9a0", .95)


# ------------------------------------------------------------------ planta baja: donde se espera


def lounge(r):
    """La sala de espera: un sofa, revistas y el dispensador de agua."""
    f = r.floor
    with r.draw() as s:
        r.paint("#cbbf9f", "#94815c", "#efe5c9", ["#a39a86", "#6d6656"], boards("#c0b393", 9), 16)
        frame(s, 6, 13, "volcan"); frame(s, 28, 14, "reloj"); pane(s, 45, 11, 24, 18, "#f6ead0", cols=2)
        s.box(4, f - 17, 30, 10, "#3f8a7c", "#6fbcae"); s.box(3, f - 12, 5, 9, "#357a6d", "#5fae9f"); s.box(30, f - 12, 5, 9, "#357a6d", "#5fae9f"); s.box(8, f - 9, 22, 5, "#4fa090", "#7fcabb"); s.rect(18, f - 9, 1, 5, "#357a6d", ROOM)
        s.rect(5, f - 2, 3, 2, WOOD_D, ROOM); s.rect(30, f - 2, 3, 2, WOOD_D, ROOM); s.box(10, f - 15, 7, 6, "#e9b93c", "#f7dc94")
        s.box(41, f - 21, 9, 12, "#bfe6f2", "#eefaff"); s.rect(42, f - 14, 7, 5, "#8fd0ea", ROOM); s.box(40, f - 9, 11, 9, "#f4f6f4", "#ffffff", "#c3cad0"); s.rect(43, f - 7, 2, 2, "#4d93dc", ROOM); s.rect(47, f - 7, 2, 2, "#e2574c", ROOM)
        pot(s, 57, f, 11, "#c9784f", 8); lamp_floor(r, 72)
        r.lamp(22, 1, "#4fb8a3", 13, 60)


NOOKS = {"stove": (stove, 42), "skis": (skis, 36), "cablecar": (cablecar, 48), "cocoa": (cocoa, 40),
         "porthole": (porthole, 46), "bunks": (bunks, 38), "hydro": (hydro, 42), "airlock": (airlock, 40),
         "popcorn": (popcorn, 38), "cannon": (cannon, 44), "trapeze": (trapeze, 40), "mirrors": (mirrors, 38),
         "tatami": (tatami, 46), "bonsai": (bonsai, 36), "sand": (sand, 44), "ramen": (ramen, 46)}
