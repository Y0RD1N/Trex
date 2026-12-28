"""Los edificios: la casa de los agentes con su cueva, el puente, el sotano, la azotea y la terraza de Trex.

Las medidas son las de `src/office/building.ts`. Cada dibujo ocupa su propia escena, desplazada `OX` y `OY`
para que quepa: la columna 0 de la casa es la 0 del campus y la fila 0, la acera.
"""
import numpy as np

import rooms
from bodies import WOOD, WOOD_D, WOOD_L
from canvas import NEAR, OUT, ROOM, SKY, Cel, Stage, mix, wave
from font import rows as glyph
from furniture import (Room, boxes, bulbs, chair, diamonds, frame, fridge, leafy, mix as tint, pane, pot, shelf, strip, stripes, tiles)

OX, OY = 40, 330
HOUSE, LADDER, GAP, HQ = (0, 188), 166, (188, 236), (236, 684)
SHORT = 517                                          # hasta aqui llega un atico; el resto es terraza
FLOOR = {3: -250, 2: -188, 1: -126, 0: -64, -1: 8}    # techo de cada planta de la casa


def tall(level):
    return 64 if level == 0 else 54


def write(s, x, y, word, color="#f6f0de"):
    for ch in word:
        for j, row in enumerate(glyph(ch)):
            for i, v in enumerate(row):
                if v == "#":
                    s.put(x + i, y + j, color, NEAR, True)
        x += len(glyph(ch)[0]) + 1


def sign(s, x, y, word, tone):
    w = sum(len(glyph(ch)[0]) + 1 for ch in word) + 8
    s.rect(x - 1, y - 1, w + 2, 11, "#15171a"); s.rect(x, y, w, 9, tone)
    write(s, x + 4, y + 1, word)


def paste(s, draw, box, x, y, *args):
    """Trae una sala ya dibujada, con sus lamparas."""
    small = Stage()
    draw(small, *args)
    x0, y0, x1, y1 = rooms.ROOMS[box] if isinstance(box, str) else box
    w, h = x1 - x0, y1 - y0
    for name in ("c", "layer", "glow", "alpha"):
        getattr(s, name)[y:y + h, x:x + w] = getattr(small, name)[y0:y1, x0:x1]
    s.lights += [((x, y, x + w, y + h), lx - x0 + x, ly - y0 + y, *rest) for _, lx, ly, *rest in small.lights]


def wall(s, x, y, h, tone, w=3):
    """Tabique visto de canto, con su puerta."""
    for j in range(h):
        for i in range(w):
            door = h - 34 <= j < h - 2
            s.put(x + i, y + j, mix(tone, "#000000", .55) if door else mix(tone, "#ffffff", .35) if i == 0 else mix(tone, "#000000", .28) if i == w - 1 else tone, ROOM)
    for i in range(w):
        s.put(x + i, y + h - 35, mix(tone, "#ffffff", .5), ROOM)


# ------------------------------------------------------------------ la casa de los agentes


def beam(s, x0, x1, y):
    """Forjado de madera, para que la casa no se confunda con la oficina."""
    for x in range(x0, x1):
        for j, col in enumerate(["#d8ac74", "#a8794a", "#94673c", "#94673c", "#855a34", "#754e2c", "#654425", "#4a3019"]):
            s.put(x, y + j, mix(col, "#2a1a0e", .35) if (x - x0) % 31 in (0, 1) and 0 < j < 7 else col)
        if (x - x0) % 31 == 15:
            s.put(x, y + 3, "#e9b93c"); s.put(x, y + 5, "#6f4a1c")


def well(s, x, y, w, h, rails, start):
    """Hueco por el que la escalera (y la barra) atraviesa un suelo. `start` cuadra los peldanos con los de arriba."""
    s.rect(x, y, w, h, "#20160e", ROOM); s.rect(x, y, 1, h, "#6f4a2c", ROOM); s.rect(x + w - 1, y, 1, h, "#3b2616", ROOM)
    for j in range(h):
        s.put(x + rails[0], y + j, WOOD_L, ROOM); s.put(x + rails[1], y + j, WOOD, ROOM)
        if (j + start) % 5 == 2:
            s.rect(x + rails[0], y + j, rails[1] - rails[0] + 1, 1, WOOD_L, ROOM)


def dome(s, x0, y1):
    """El nido de Antigravity: una cupula de cristal con un arbol dentro."""
    w, ry = HOUSE[1], 92
    x1, cx, rx = x0 + w, x0 + w / 2 - .5, w / 2
    r = Room(s, x0, y1 - ry, w, ry)
    for y in range(y1 - ry, y1):
        for x in range(x0, x1):
            u, v = (x - cx) / rx, (y1 - y) / ry
            d = np.hypot(u, v)
            if d > 1:
                continue
            i, j = x - x0, y - (y1 - 28)
            if d > .965:
                s.put(x, y, "#f3f6ea" if u < .2 else "#c3d2c0", ROOM)
            elif y >= y1 - 2:
                s.put(x, y, "#c9b78c" if y == y1 - 2 and i % 17 else "#8a7650", ROOM)
            elif j >= 0:                                         # zocalo con hojas pintadas
                s.put(x, y, "#e6f2e4" if j == 0 else "#8fb59b" if (i * 5 + j * 3) % 19 < 2 else "#7fa88d", ROOM)
            else:
                a = np.degrees(np.arctan2(v, u))
                rib = min(abs(a - k) for k in (22, 40, 58, 74, 90, 106, 122, 140, 158)) < .42 / max(d, .2)
                frame_ = rib or abs(d - .72) < .008
                s.put(x, y, "#dfeadb" if frame_ else "#000000", ROOM if frame_ else SKY)
    with r.draw():
        f = ry - 2
        for j in range(62):                                      # tronco y ramas
            t = j / 62
            for i in range(int(9 - 4 * t)):
                s.put(104 + np.sin(t * 5) * 3 + i, f - j, ["#7d5a3a", "#94704a", "#6d4d31"][(i + j // 3) % 3], ROOM)
        for x, y, tx, ty in ((106, f - 40, 142, f - 50), (106, f - 34, 74, f - 46), (102, f - 55, 122, f - 72)):
            s.line(x, y, tx, ty, "#7d5a3a", 3, ROOM); s.line(x, y, tx, ty, "#94704a", 1, ROOM)
        for x, y, n in ((144, f - 50, 11), (72, f - 46, 11), (122, f - 72, 13), (104, f - 64, 12)):
            leafy(s, x, y + 2, n, spread=1.5, n=9)
        for x, col, lit in ((137, "#e7b94e", "#f7dc94"), (144, "#4d93dc", "#a9cdf2")):       # dos huevos en el nido
            s.art([".LE.", "LEEE", "EEEE", "EEEE"], x, f - 58, {"E": col, "L": lit}, line="#4a3517")
        s.art([".wWwWwWwWwWwWwW.", "wWwWwWwWwWwWwWwW", ".WwWwWwWwWwWwWw.", "..wWwWwWwWwWwW.."], 134, f - 55, {"w": "#8a6a3c", "W": "#c9a25c"}, line="#4a3517")
        s.line(24, f - 1, 30, f - 16, "#5d6a72", 1, ROOM); s.line(38, f - 1, 32, f - 16, "#5d6a72", 1, ROOM); s.line(31, f - 1, 31, f - 16, "#7a868d", 1, ROOM)
        t = Cel(30, 24); t.line(5, 17, 21, 6, "#e7b94e", 5); t.line(5, 17, 21, 6, "#f7dc94", 1); t.line(21, 4, 23, 10, "#5d6a72", 2); t.line(3, 17, 6, 20, "#5d6a72", 2); t.outline(OUT); s.cel(t, 16, f - 34, ROOM)
        s.box(46, f - 12, 20, 2, "#f6f7ee", "#ffffff"); s.box(55, f - 10, 2, 10, "#8fa3a3")
        s.box(50, f - 19, 11, 6, "#24406a", "#3d63a0"); s.put(53, f - 17, "#ffffff", ROOM, True); s.put(57, f - 16, "#ffe08a", ROOM, True)
        for x, col in ((116, "#2ba67b"), (128, "#e0674f")):      # cojines
            s.box(x, f - 6, 12, 6, col, tint(col, "#ffffff", .4))
        ring = lambda x: int(ry - .95 * ry * np.sqrt(1 - ((x + .5 - w / 2) / (w / 2)) ** 2))       # altura del cristal en esa columna
        for x in (60, 88):                                       # percha, colgada de la cupula
            s.line(x, ring(x), x, f - 60, "#5f6d66", 1, ROOM)
        s.box(57, f - 60, 35, 1, "#b98250", "#dba970")
        for x, y, n, col in ((46, 34, 3, "#e0674f"), (30, 45, 2, "#e7b94e"), (142, 24, 3, "#4d93dc")):      # planetas, cada uno de su hilo
            s.line(x, ring(x), x, y - n, "#5f6d66", 1, ROOM)
            c = Cel(11, 11)
            for j in range(-n, n + 1):
                for i in range(-n, n + 1):
                    if i * i + j * j <= n * n + .6:
                        c.px(5 + i, 5 + j, mix(col, "#ffffff", .3) if i + j < -1 else col)
            c.outline("#3b4a42"); s.cel(c, x - 5, y - 5, ROOM)
        s.rect(LADDER, f, 16, 2, "#20160e", ROOM)                # por aqui se sube, y se baja por la barra
        for j in range(9):
            s.put(LADDER + 2, f - j, WOOD_L, ROOM); s.put(LADDER + 8, f - j, WOOD, ROOM)
            if j % 5 == 3:
                s.rect(LADDER + 2, f - j, 7, 1, WOOD_L, ROOM)
        s.rect(LADDER + 12, f - 13, 1, 15, "#f7dc94", ROOM); s.rect(LADDER + 13, f - 13, 1, 15, "#c98f1f", ROOM); s.rect(LADDER + 11, f - 14, 4, 1, "#4a4f55", ROOM)
    r.light(94, 44, 84, "#fff0c4", .55); r.light(150, 56, 44, "#ffd9a0", .5); r.light(34, 66, 40, "#c9e4ff", .4)
    s.rect(int(cx), y1 - ry - 14, 2, 16, "#4a4f55"); s.rect(int(cx) - 2, y1 - ry, 6, 2, "#8b979b")      # veleta
    s.art(["....gg...", "gg.gggg..", ".gggggGGG", "..gggg...", "...gg...."], int(cx) - 3, y1 - ry - 19, {"g": "#e7b94e", "G": "#f7dc94"}, layer=NEAR)


def track(r):
    """Codex: pista de atletismo y pesas."""
    f = r.floor
    with r.draw() as s:
        r.paint("#24405e", "#1a2d42", "#e0674f", ["#c8543f", "#8c3527"], lambda x, y: "#2b4b6e" if (x + y) % 22 < 4 else None, 8)
        pane(s, 8, 7, 44, 13, "#8fb6d8", cols=4)
        for i in range(0, 84, 10):
            s.rect(i, f, 5, 1, "#ffffff", ROOM)
        s.box(4, f - 21, 26, 2, "#5a646e", "#aeb9c2"); s.box(6, f - 19, 2, 19, "#3a4b5c"); s.box(26, f - 19, 2, 19, "#3a4b5c"); s.box(4, f - 10, 26, 2, "#5a646e", "#aeb9c2")
        for y in (f - 22, f - 11):
            for i, col in enumerate(("#e0674f", "#e9b93c", "#4fb8a3")):
                s.art(["cc.cc", "ccccc", "cc.cc"], 6 + i * 8, y - 3, {"c": col})
        s.line(74, 0, 74, 9, "#aeb9c2", 1, ROOM); s.box(70, 10, 9, 20, "#c8453a", "#ee7f70"); s.rect(70, 16, 9, 1, "#8e2c24", ROOM); s.rect(70, 24, 9, 1, "#8e2c24", ROOM)
        frame(s, 57, 8, "neon"); strip(r, 10, 60, "#bfe0ff", 52, .8)


def lockers(r):
    f = r.floor
    with r.draw() as s:
        r.paint("#5f8fa8", "#3f6a80", "#bfe0ea", ["#a9c4cc", "#5b7a86"], tiles("#6d9cb4", 5), 6)
        for i, col in enumerate(("#e9b93c", "#e0674f", "#4fb8a3")):
            x = 2 + i * 10
            s.box(x, f - 38, 9, 34, col, tint(col, "#ffffff", .4)); s.rect(x + 2, f - 34, 5, 1, mix(col, "#000000", .4), ROOM); s.rect(x + 2, f - 32, 5, 1, mix(col, "#000000", .4), ROOM); s.put(x + 7, f - 20, "#fbf6e6", ROOM)
        s.box(2, f - 4, 30, 2, WOOD, WOOD_L); s.rect(12, f - 41, 7, 2, "#ffffff", ROOM); s.rect(24, f - 6, 6, 2, "#ffffff", ROOM)
        r.light(17, 3, 42, "#e0f4ff", .95); s.rect(8, 1, 18, 1, "#e8f3ff", ROOM, True)


def shakes(r):
    """Barra de bebidas energeticas."""
    with r.draw() as s:
        r.paint("#1f2a44", "#141c30", "#8fe0ff", ["#3b4754", "#22303f"], None, 10)
        s.box(3, 7, 18, 45, "#101826", "#4d93dc", "#25507f")
        for j in range(5):
            s.rect(5, 15 + j * 8, 14, 1, "#4d93dc", ROOM)
            for i in range(5):
                s.rect(5 + i * 3, 10 + j * 8, 2, 5, ["#5fc08a", "#e0674f", "#e9c46a", "#8fe0ff"][(i + j * 2) % 4], ROOM, True)
        s.box(24, 33, 10, 3, "#4d93dc", "#8fc0ff"); s.box(26, 36, 6, 16, "#25507f", "#3166a6"); s.rect(26, 29, 2, 4, "#5fc08a", ROOM); s.rect(30, 29, 2, 4, "#e0674f", ROOM)
        s.art(["l.l", "lll", ".l."], 27, 12, {"l": "#ff9fd0"}, glow="l", line="#5b2a48")
        r.light(12, 24, 32, "#8fd0ff", 1.1); r.light(28, 14, 26, "#ff9fd0", .7)


def library(r):
    """Claude: chimenea, butaca y libros hasta el techo. El fuego se anima encima."""
    f = r.floor
    with r.draw() as s:
        r.paint("#6f3f35", "#4a2b1c", "#a87c4e", ["#a06c42", "#6f4629"], stripes("#784539", 5), 14)
        s.box(3, 5, 30, 47, WOOD_D, WOOD_L)
        for i, y in enumerate((16, 27, 38, 50)):
            s.box(5, y - 10, 26, 10, "#2e1f15", line=None); shelf(s, 5, y, 26, 50 + i)
        s.box(60, 5, 26, 14, "#8a7f76", "#b3a89c"); s.box(57, 19, 32, 33, "#8a7f76", "#b3a89c", "#6b625a")
        for y in range(21, 51, 5):
            s.rect(58, y, 30, 1, "#756b63", ROOM)
        s.box(63, 30, 20, 22, "#1d1512", line="#4a433d"); s.box(55, 27, 36, 3, WOOD, WOOD_L)
        s.rect(66, 50, 14, 2, "#5b3a26", ROOM); s.art([".g.", "gGg"], 60, 25, {"g": "#4f8f55", "G": "#7fbb70"}, line=None); s.art(["NNN", "NEN", "NNN"], 80, 24, {"N": "#ece3cf", "E": "#1d1a15"}, line=None)
        frame(s, 66, 7, "fosil")
        chair(s, 36, f, "#2f8576", "#57b3a2", "orejero")
        for x in range(34, 56):
            s.put(x, f, "#c9a227" if (x // 3) % 4 == 0 else "#8c3b2a", ROOM)
        r.light(73, 44, 48, "#ff9a4a", 1.25); r.lamp(46, 3, "#e0a94a", 11, 44, "#ffca7d", .8)


def tearoom(r):
    """Claude: invernadero para el te."""
    f = r.floor
    with r.draw() as s:
        r.paint("#a9c8b4", "#6f8f6a", "#e6f2e4", ["#8a7a58", "#5a4a34"], lambda x, y: "#9fbfab" if (x + y) % 13 == 0 else None)
        pane(s, 4, 5, 26, 25, "#eef4e6", cols=2, rows=1); pane(s, 35, 5, 25, 25, "#eef4e6", cols=2, rows=1)
        pot(s, 6, f, 10, "#c9784f", 9); pot(s, 50, f, 9, "#6f62a8", 8)
        s.box(24, 39, 18, 2, "#f6f7ee", "#ffffff"); s.box(32, 41, 2, 10, "#8fa3a3"); s.box(28, 51, 10, 1, "#8fa3a3", line=None)
        s.art([".TTT..", "TTTTTT", "TTTT.T", ".TTT.."], 27, 34, {"T": "#4d7fa8"}); s.art(["WW", "WW"], 37, 37, {"W": "#ffffff"}, line=None)
        for x, n in ((32, 8), (12, 5), (50, 6)):
            for j in range(n):
                s.put(x + (j // 2) % 2, 1 + j, ["#4f8f55", "#7fbb70"][j % 2], ROOM); s.put(x + 1 - (j // 2) % 2 * 2, 1 + j, "#33663f", ROOM)
        r.light(18, 8, 44, "#fff0c4", .7); r.light(48, 8, 44, "#fff0c4", .7)


def canteen(r):
    """El comedor: aqui para quien acaba de responder."""
    f = r.floor
    with r.draw() as s:
        r.paint("#7d4553", "#e6dcc3", "#f3ecd8", ["#d9cfb6", "#5b3a40"], diamonds("#6f3a48", 18), 15)
        for x in range(r.w):
            for y in range(f - 12, f):
                if x % 6 == 5 or (f - y) % 6 == 1:
                    s.put(x, y, "#cabfa3", ROOM)
            for j in range(2):
                s.put(x, f + j, "#4a2f35" if (x // 5) % 2 else "#e6dcc3", ROOM)
            for j in range(10):                                  # vigas
                s.put(x, j, "#3a2429" if j == 9 else "#5b3540" if x % 14 > 2 else "#8a5a38", ROOM)
        pane(s, 68, 17, 32, 17, "#f3ecd8", cols=2)
        s.box(4, 14, 23, 15, "#2b3230", "#8a6848", "#8a6848")
        s.art(["w.w..", ".w.w.", "WWWW.", "WWWWW", "WWWWW", "WWWW."], 7, 17, {"W": "#f6f0e0", "w": "#a9b6b0"}, line=None)
        for j, w in enumerate((8, 5, 7)):
            s.rect(16, 18 + j * 3, w, 1, ["#f2c14e", "#d5ded8", "#d5ded8"][j], ROOM)
        s.box(3, f - 15, 34, 3, "#e2b57c", "#f4d3a2"); s.box(4, f - 12, 32, 12, "#3f6f66", "#5d958b")
        for x in range(9, 36, 6):
            s.rect(x, f - 11, 1, 11, "#335a53", ROOM)
        s.box(6, f - 29, 13, 13, "#c8453a", "#ee7f70"); s.rect(8, f - 24, 9, 6, "#2b1b19", ROOM); s.art(["WWW", "WWW"], 11, f - 20, {"W": "#f6f0e0"}, line=None)
        s.put(16, f - 27, "#8fe0a0", ROOM, True); s.rect(8, f - 27, 4, 1, "#f6d3cc", ROOM)
        s.box(22, f - 22, 9, 1, "#d5dbdf"); s.art([".OO.", "OooO", ".OO."], 23, f - 26, {"O": "#e9b469", "o": "#b97a3a"}); s.art(["PP", "PP"], 29, f - 25, {"P": "#e98aa0"}, line=None)
        s.box(46, f - 9, 14, 2, "#e2b57c", "#f4d3a2"); s.box(52, f - 7, 2, 6, "#5b4733"); s.box(49, f - 1, 8, 1, "#5b4733")
        s.art(["WW", "WW"], 49, f - 12, {"W": "#f6f0e0"}); s.art(["GG", "GG", "WW"], 55, f - 13, {"G": "#6fae6a", "W": "#f6f0e0"})
        s.line(40, 10, 40, 19, "#c9c0ac", 1, ROOM); s.line(62, 10, 62, 19, "#c9c0ac", 1, ROOM); s.box(38, 20, 27, 1, "#d9a83a", "#f7d777")      # barra para colgarse
        s.box(65, f - 17, 36, 10, "#3f9583", "#6bc4b1"); s.box(65, f - 8, 36, 5, "#358573", "#59b4a0"); s.box(63, f - 13, 5, 12, "#3f9583", "#6bc4b1"); s.box(98, f - 13, 5, 12, "#3f9583", "#6bc4b1")
        s.rect(83, f - 16, 1, 9, "#2c6d5f", ROOM); s.rect(66, f - 2, 3, 2, WOOD_D, ROOM); s.rect(97, f - 2, 3, 2, WOOD_D, ROOM); s.art(["YYYYY", "YyYyY", "YYYYY", "YyYyY"], 69, f - 13, {"Y": "#e9b93c", "y": "#c98f24"})
        bulbs(s, 2, r.w - 4, 10)
        for x in (14, 52, 88):
            r.light(x, 14, 54, "#ffcf8a", .85)


def kitchen(r):
    f = r.floor
    with r.draw() as s:
        r.paint("#e9cf8f", "#e6dcc3", "#f3ecd8", ["#d9cfb6", "#5b3a40"], tiles("#dfc27f", 6), 16)
        fridge(s, 26, f)
        s.box(1, f - 16, 23, 3, "#e2b57c", "#f4d3a2"); s.box(2, f - 13, 21, 13, "#3f6f66", "#5d958b"); s.rect(12, f - 12, 1, 12, "#2f5a52", ROOM)
        s.rect(5, f - 17, 11, 1, "#26272b", ROOM); s.rect(7, f - 18, 7, 1, "#ff8a35", ROOM, True); s.rect(9, f - 18, 3, 1, "#ffd569", ROOM, True)       # el hervidor, en su fogon
        s.art(["..KKK...", "K.KKKKK.", "KKKKKKKK", ".KKKKKK.", ".KKKKKK."], 6, f - 24, {"K": "#4a5359"}); s.rect(8, f - 23, 3, 1, "#8b98a4", ROOM)
        for i, col in enumerate(("#c8453a", "#e9b93c", "#4d93dc")):
            s.rect(4 + i * 7, 18, 1, 2, "#5b4733", ROOM); s.art(["cc.", "ccc", "cc."], 3 + i * 7, 20, {"c": col})
        s.rect(2, 17, 22, 1, WOOD_L, ROOM); frame(s, 30, 8, "reloj")
        r.lamp(13, 2, "#e2574c", 11, 48)


ROOMS = {2: [(track, 84), (lockers, 34), (shakes, 35)], 1: [(library, 92), (tearoom, 64)], 0: [(canteen, 113), (kitchen, 43)]}
TONE = {2: "#3166a6", 1: "#a35038", 0: "#d9c08a"}          # muros de la casa, uno por planta


def glass_door(s, x, y):
    """Puerta de cristal vista de canto; `y` es el suelo. Da al puente."""
    s.rect(x, y - 34, 5, 34, "#2b3338", ROOM); s.rect(x + 1, y - 32, 3, 31, "#a9d8d0", ROOM, True)
    s.rect(x + 1, y - 32, 1, 31, "#dff2ee", ROOM, True); s.rect(x, y - 17, 5, 1, "#2b3338", ROOM); s.rect(x, y, 5, 2, "#c9c4b6")


def house(s):
    x0, x1 = OX, OX + HOUSE[1]
    dome(s, x0, OY + FLOOR[3] + 54)
    for level, row in ROOMS.items():
        y, h = OY + FLOOR[level], tall(level)
        beam(s, x0 - 3, x1 + (3 if level else 0), y - 8)          # al de abajo se une el puente
        for yy in range(y, y + h):
            for i in range(5):
                s.put(x0 + i, yy, mix(TONE[level], "#ffffff", [.35, .12, 0, 0][i]) if i < 4 else mix(TONE[level], "#000000", .3))
                s.put(x1 - 5 + i, yy, mix(TONE[level], "#000000", [.3, 0, 0, .1, .25][i]))
        partition, x = {2: "#5d8fb0", 1: "#a87c4e", 0: "#f3ecd8"}[level], x0 + 5
        for draw, w in row:
            draw(Room(s, x, y, w, h))
            wall(s, x + w, y, h, partition, 3 if (draw, w) != row[-1] else OX + LADDER - x - w)
            x += w + 3
        r = Room(s, OX + LADDER, y, 17, h)                        # escalera y barra de bomberos
        tone = {2: "#24405e", 1: "#6f3f35", 0: "#7d4553"}[level]
        with r.draw():
            r.paint(tint(tone, "#ffffff", .12), tint(tone, "#000000", .2), tint(tone, "#ffffff", .4), ["#8a7f76", "#5f5650"], None, 8)
            for j in range(h):
                s.put(12, j, "#f7dc94", ROOM); s.put(13, j, "#c98f1f", ROOM); s.put(2, j, WOOD_L, ROOM); s.put(8, j, WOOD, ROOM)
                if j % 5 == 2:
                    s.rect(2, j, 7, 1, WOOD_L, ROOM)
        r.light(8, 4, 40, "#ffe6bd", .8)
    for level in (3, 2, 1):                                      # la escalera y la barra atraviesan los forjados
        y = OY + FLOOR[level] + tall(level)
        well(s, OX + LADDER, y, 17, 8, (2, 8), 4)
        s.rect(OX + LADDER + 12, y, 1, 8, "#f7dc94", ROOM); s.rect(OX + LADDER + 13, y, 1, 8, "#c98f1f", ROOM)
    for level, col in ((1, "#e98aa0"), (2, "#e9b93c")):          # ventanas de canto, con su jardinera
        y = OY + FLOOR[level] + 34
        s.rect(x0, y - 21, 4, 21, "#f3ecd8", ROOM); s.rect(x0, y - 19, 3, 17, "#bfe0e4", ROOM, True); s.rect(x0, y - 11, 4, 1, "#f3ecd8", ROOM)
        for i in range(6):                                       # palomilla
            s.put(x0 - 1 - i, y + 11 - i, "#4a4f55"); s.put(x0 - 1, y + 5 + i, "#4a4f55")
        s.box(x0 - 11, y, 11, 5, "#c9784f", "#e39878", layer=NEAR)
        for i in range(5):
            s.put(x0 - 10 + i * 2, y - 2, "#4f8f55"); s.put(x0 - 9 + i * 2, y - 2, "#7fbb70"); s.put(x0 - 10 + i * 2, y - 3 - i % 2, "#4f8f55"); s.put(x0 - 10 + i * 2, y - 4 - i % 2, col)
    top = OY + FLOOR[0]
    for i in range(24):
        for j in range(8):
            if j < 6 or i % 4 in (1, 2):
                s.put(x0 - 23 + i, top + 24 - i // 4 + j, "#fdf8ea" if (i // 4) % 2 else "#d9503f")
    s.rect(x0 - 22, top + 24, 1, 40, "#8a5a38"); s.rect(x0, top + 30, 5, 34, "#5b3540"); s.rect(x0 + 1, top + 32, 3, 30, "#c98f3a", NEAR, True)
    s.box(x0 - 18, OY - 8, 12, 2, WOOD, WOOD_L, layer=NEAR); s.rect(x0 - 16, OY - 6, 1, 6, "#4a4f55"); s.rect(x0 - 9, OY - 6, 1, 6, "#4a4f55")
    s.lights.append(((x0 - 26, top + 24, x0 + 5, OY), x0 - 8, top + 32, 38, "#ffdc94", .9))
    glass_door(s, x1 - 5, OY + FLOOR[1] + 52)                      # salida al puente
    s.rect(x1 - 5, top + 30, 5, 34, "#5b3540"); s.rect(x1 - 4, top + 32, 3, 30, "#c98f3a", NEAR, True)      # puerta al jardin
    s.lights.append(((x1 - 5, top + 24, x1 + 10, OY), x1, top + 44, 30, "#ffdc94", .7))
    sign(s, x0 + 118, OY + FLOOR[3] + 30, "Antigravity", "#1b7657")
    for level, word, tone in ((2, "Codex", "#25507f"), (1, "Claude", "#8c3b2a"), (0, "Comedor", "#5b3540")):
        sign(s, x0 + 8, OY + FLOOR[level] - 9, word, tone)


def cave(s):
    """La cueva de Trex, bajo la casa: huesos, brasas y una tele. Las brasas se animan encima."""
    x0, y0, w, h = OX + 5, 20, 178, 54
    r = Room(s, x0, y0, w, h)
    roof, foot, pad = 7 + np.abs(wave(71, 15, 6, w)) + wave(72, 5, 1.4, w), wave(73, 24, 1.2, w), 5
    rock = np.zeros((h + 2 * pad, w + 2 * pad), int)             # 1, el hueco; de 2 a 5, el borde de piedra que lo rodea
    for x in range(w):
        side = min(x, w - 1 - x)
        rock[pad + int(roof[x] + max(0, 8 - side) ** 1.5 * .9):pad + h - 1, pad + x] = 1
    for n in range(2, 6):
        full = rock > 0
        near = full.copy()
        near[1:] |= full[:-1]; near[:-1] |= full[1:]; near[:, 1:] |= full[:, :-1]; near[:, :-1] |= full[:, 1:]
        rock[near & ~full] = n
    for y, x in zip(*np.nonzero(rock)):
        n, i, j = rock[y, x], x - pad, y - pad
        if n == 1:
            col = "#5f7f78" if (i + j * 3) % 37 == 0 else "#4a665f" if (i // 9 + j // 6) % 5 else "#456059"
        else:
            col = {2: "#6b5a49", 5: "#2e2419"}.get(n, "#4d4035" if (i * 3 + j * 7) % 13 else "#5d4e41")
        s.put(x0 + i, y0 + j, col, ROOM)
    f = h - 2
    with r.draw():
        for x in range(w):
            for j in range(3):
                s.put(x, f - j + int(foot[x] * .4), ["#5b4a3a", "#8a7258", "#a58a6a"][j], ROOM)
        for j in range(f):                                       # escalera hasta el comedor
            s.put(LADDER - 3, j, WOOD_L, ROOM); s.put(LADDER + 3, j, WOOD, ROOM)
            if j % 5 == 2:
                s.rect(LADDER - 3, j, 7, 1, WOOD_L, ROOM)
        for x in range(LADDER - 5, LADDER + 6):                  # la roca se abre alrededor de la escalera
            for j in range(3, int(roof[x]) + 1):
                if not (x - LADDER in (-3, 3) or abs(x - LADDER) < 3 and j % 5 == 2):
                    s.put(x, j, "#2b211a" if abs(x - LADDER) < 5 else "#6b5a49", ROOM)
        ink = "#e9b469"                                          # pinturas rupestres
        s.art(["....kkk", "...kkkk", "k..kk..", ".kkkk..", "..kk...", "..k.k.."], 60, 20, {"k": ink}, line=None); s.art(["..k..", ".kkk.", "k.k.k", "..k..", ".k.k."], 71, 21, {"k": ink}, line=None); s.line(78, 19, 78, 27, ink, 1, ROOM)
        s.art(["r.r.r", ".rrr.", "rrrrr"], 82, 22, {"r": "#c96a4a"}, line=None); s.art(["k.k.k", "k.k.k", ".k.k."], 91, 21, {"k": "#7fd8c5"}, line=None)
        s.box(5, f - 7, 46, 5, "#8a5a38", "#c08a5a"); s.box(3, f - 11, 9, 9, "#c08a5a", "#e2b57c"); s.rect(14, f - 8, 34, 2, "#e6dcc1", ROOM)
        s.art(["NN....NN", "NNNNNNNN", "NN....NN"], 52, f - 4, {"N": "#f6f0de"})
        s.line(100, f - 1, 100, f - 21, WOOD_D, 2, ROOM); s.line(126, f - 1, 126, f - 21, WOOD_D, 2, ROOM); s.line(98, f - 21, 130, f - 21, WOOD_L, 1, ROOM)
        s.art([".mmmmm..", "mMMMMMm.", "mMMMMMMN", "mMMMMMm.", ".mmmmm.."], 109, f - 24, {"m": "#8c3b2a", "M": "#c96a4a", "N": "#fbf6e6"})
        s.rect(106, f - 3, 14, 2, "#5b3a26", ROOM); s.rect(108, f - 1, 10, 1, "#3b2417", ROOM)
        for x, y, col in ((94, f - 5, "#4fb8a3"), (131, f - 6, "#7fe6cf")):
            s.art([".c.", "ccc", "ccc", "ccc", "ccc"], x, y, {"c": col}, glow="c")
        s.art([".rrrrrrrrrrrrrrrr.", "rrrrrrrrrrrrrrrrrr", "RRRRRRRRRRRRRRRRRR"], 138, f - 8, {"r": "#8a7258", "R": "#5b4a3a"}); s.rect(138, f - 5, 18, 5, "#6b5744", ROOM)
        s.box(138, f - 25, 18, 16, "#94673c", "#bd8f58"); s.box(140, f - 23, 11, 12, "#10211d", line=None); s.rect(153, f - 21, 1, 1, "#f2c14e", ROOM); s.rect(153, f - 18, 1, 1, "#e2574c", ROOM)
        s.art(["g..g", "gggg", "g.g."], 143, f - 19, {"g": "#8fe0a0"}, glow="g", line=None); s.rect(141, f - 13, 8, 1, "#7fd8c5", ROOM, True)
        s.line(142, f - 30, 146, f - 26, "#aeb9c2", 1, ROOM); s.line(152, f - 30, 148, f - 26, "#aeb9c2", 1, ROOM)
    well(s, x0 + LADDER - 5, y0 - 8, 11, 12, (2, 8), 0)              # trampilla en la acera
    r.light(113, 46, 62, "#ff9a4a", 1.35); r.light(146, 34, 30, "#8fe0a0", .7); r.light(92, 46, 26, "#7fe6cf", .7); r.light(26, 26, 44, "#ffcf8a", .6)


# ------------------------------------------------------------------ el puente


def bridge(s):
    """Puente de cristal: quien recibe trabajo cruza de la casa a su oficina."""
    x0, x1, y = OX + GAP[0], OX + GAP[1], OY + FLOOR[1] + 52
    for x in range(x0, x1):
        for j, col in enumerate(["#e3dfd2", "#a39e90", "#4fb8a3", "#358573", "#77736a"]):
            s.put(x, y + j, col, NEAR, j == 2)
        for yy in range(y - 36, y):
            if yy < y - 34:
                s.put(x, yy, "#dfe6e4" if yy == y - 36 else "#8fa3a3")
            elif (x - x0) % 12 == 0:
                s.put(x, yy, "#dfe6e4")
            else:
                s.put(x, yy, "#e6fbf6", ROOM); s.alpha[yy, x] = .3 if (x + yy) % 11 < 2 else .16
        if (x - x0) % 12 in (5, 6, 7):
            s.put(x, y - 34, "#fff3cf", NEAR, True); s.alpha[y - 34, x] = 1
    for x in (x0 + 14, x1 - 16):                                     # pilares con enredadera
        for yy in range(y + 5, OY):
            for i in range(3):
                s.put(x + i, yy, ["#cfcabb", "#aaa596", "#77736a"][i])
            if yy % 4 < 2:
                s.put(x + (yy // 4) % 3, yy, "#4f8f55"); s.put(x + 1 + (yy // 3) % 3, yy, "#7fbb70")
    s.lights.append(((x0, y - 36, x1, y + 5), (x0 + x1) // 2, y - 30, 40, "#fff0cf", .6))


# ------------------------------------------------------------------ Trex, la oficina general
# Escena propia: la columna 0 es la del primer muro de Trex y la fila `TOP`, la del ultimo forjado.

TOP = 70


def roof(s):
    """Azotea: el craneo de la marca, antena, placas y climatizacion."""
    y, w = TOP - 1, SHORT - HQ[0]
    s.rect(9, y + 1, w + 2, 1, "#eeeadd")
    for x in (134, 152, 170):
        s.rect(x, y - 6, 2, 7, "#4a4f55")
    bones = rooms.skull()
    for j, i in zip(*np.nonzero(bones)):
        s.put(124 + i, y - 40 + j, {1: "#fdf6e2", 2: "#d9cdb0", 3: "#4fb8a3"}[bones[j, i]], NEAR, True)
    s.box(16, y - 15, 28, 16, "#b9b4a6", "#e3dfd2", "#8f8a7c", NEAR); s.rect(15, y - 17, 30, 2, "#8f8a7c"); s.rect(15, y - 17, 30, 1, "#e3dfd2")      # caseta del ascensor, sobre su hueco
    s.box(21, y - 11, 9, 12, "#5d6a72", "#8b98a4", layer=NEAR); s.put(28, y - 5, "#e9b93c")
    for j in range(3):
        s.rect(34, y - 10 + j * 3, 7, 1, "#77736a")
    for i in range(3):                                           # placas solares, cada una en su soporte
        a = 196 + i * 22
        s.rect(a + 15, y - 7, 1, 8, "#6d7a80"); s.rect(a + 2, y - 1, 1, 2, "#6d7a80"); s.line(a + 2, y, a + 15, y, "#6d7a80", 1)
        for j in range(8):
            for x in range(12):
                s.put(a + j + x, y - 1 - j, "#dfe6e4" if j == 7 else "#7fa0bf" if x % 4 == 3 or j == 3 else "#2f4a66")
    s.line(80, y, 80, y - 24, "#7a807e", 1); s.line(76, y - 17, 84, y - 17, "#7a807e", 1); s.line(77, y - 20, 83, y - 20, "#7a807e", 1)
    s.rect(78, y, 5, 1, "#4a4f55")
    for x in (266, 281):                                         # deposito de agua, con su tejadillo
        s.rect(x, y - 9, 2, 10, "#4a4f55")
    s.line(268, y - 8, 280, y, "#5d6a72", 1); s.line(280, y - 8, 268, y, "#5d6a72", 1)
    s.box(265, y - 24, 19, 15, "#8a6848", "#b58e66", "#5f452e", NEAR)
    for x in range(268, 284, 4):
        s.rect(x, y - 23, 1, 13, "#6d5038")
    for j in (y - 20, y - 13):
        s.rect(265, j, 19, 1, "#4a4f55")
    c = Cel(27, 10)
    for j in range(7):
        for i in range(-1 - j * 10 // 6, 2 + j * 10 // 6):
            c.px(13 + i, 1 + j, "#8b98a4" if i < -j // 2 else "#5d6a72")
    c.outline(OUT); s.cel(c, 261, y - 33)
    s.lights.append(((70, y - 60, 240, y + 2), 152, y - 20, 50, "#fff0cf", .5))


def garden(s):
    """El resto de la azotea cuando la ultima planta esta llena: huerto, telescopio y palomar."""
    y, w = TOP - 1, HQ[1] - SHORT
    s.rect(10, y + 1, w + 1, 1, "#eeeadd")
    for x in range(20, 74):
        s.put(x, y - 3, "#b98250"); s.put(x, y - 2, "#8a5a38"); s.put(x, y - 1, "#6f4629"); s.put(x, y, "#6f4629")
        if x % 5 != 4:
            for j in range(2 + (x * 7) % 4):
                s.put(x, y - 4 - j, ["#4f8f55", "#7fbb70", "#33663f"][(x + j) % 3])
        if x % 15 == 6:
            s.put(x, y - 7, "#e2574c"); s.put(x + 1, y - 7, "#e2574c")
    for x in (88, 96, 92):
        s.line(x, y, 92, y - 9, "#4a4f55", 1)
    c = Cel(26, 18); c.line(4, 12, 18, 4, "#8a96a0", 4); c.line(4, 12, 18, 4, "#c3cad0", 1); c.line(18, 3, 19, 8, "#e9b93c", 2); c.outline(OUT); s.cel(c, 81, y - 19)
    s.box(116, y - 6, 12, 7, "#aab0ae", "#d3d8d4", "#7a807e", NEAR)
    leafy(s, 145, y - 4, 11); s.art(["PPPPPPPP", "PPPPPPPP", ".PPPPPP."], 141, y - 2, {"P": "#e6dcc3"}, layer=NEAR)
    s.box(158, y - 7, 16, 2, WOOD, WOOD_L, layer=NEAR); s.rect(160, y - 5, 2, 6, "#4a4f55"); s.rect(170, y - 5, 2, 6, "#4a4f55")


def terrace(s):
    """Terraza del atico: huerto, sombrilla, hamaca y guirnaldas."""
    x0, w, y = 10, HQ[1] - SHORT, TOP - 1
    x1 = x0 + w
    s.rect(x0, y + 1, w + 2, 1, "#eeeadd")
    for x in range(x0, x1, 9):
        s.rect(x, y - 11, 1, 12, "#8fa3a3")
    s.rect(x0, y - 12, w, 1, "#dfe6e4")
    for x in range(x0 + 5, x0 + 40):
        s.put(x, y - 4, "#b98250"); s.rect(x, y - 3, 1, 4, "#6f4629")
        if x % 5 != 4:
            for j in range(3 + (x * 7) % 6):
                s.put(x, y - 5 - j, ["#4f8f55", "#7fbb70", "#33663f"][(x + j) % 3])
        if x % 11 == 3:
            s.put(x, y - 9, "#e2574c"); s.put(x + 1, y - 9, "#e2574c")
    a, posts = x0 + 64, (2, 42, 89, 147)
    s.rect(a, y - 30, 1, 31, "#d5dbdf"); s.rect(a, y - 34, 1, 2, "#d5dbdf")
    for j in range(7):                                           # sombrilla
        for i in range(-3 - j * 2, 4 + j * 2):
            stripe = (i + 3 + j * 2) * 7 // (7 + j * 4) % 2      # siete gajos, de la punta al borde
            s.put(a + i, y - 32 + j, mix("#f6f0de" if stripe else "#e98aa0", "#5b3540", .22 if j == 6 else 0))
    s.box(a - 9, y - 12, 19, 2, WOOD, WOOD_L, layer=NEAR); s.rect(a - 6, y - 10, 1, 11, WOOD_D); s.rect(a + 6, y - 10, 1, 11, WOOD_D)
    s.art(["WW", "WW"], a - 5, y - 15, {"W": "#ffffff"}, layer=NEAR); s.art([".OO.", "OooO", ".OO."], a + 3, y - 16, {"O": "#e9b469", "o": "#b97a3a"}, layer=NEAR)
    for i in (-19, 12):
        s.box(a + i, y - 7, 8, 2, "#4fa3a8", "#83cfd2", layer=NEAR); s.rect(a + i + 1, y - 5, 1, 6, "#4a4f55"); s.rect(a + i + 6, y - 5, 1, 6, "#4a4f55")
    b0, b1 = x0 + 96, x0 + 140
    for x in (b0, b1):                                           # hamaca: lona de rayas entre dos postes, con su almohada
        s.rect(x, y - 25, 2, 26, WOOD_D); s.rect(x, y - 25, 1, 26, WOOD)
    sag = lambda x: y - 22 + 12 * (1 - (2 * (x - b0) / (b1 - b0) - 1) ** 2)
    for x in range(b0 + 2, b1):
        if x < b0 + 7 or x > b1 - 6:
            s.put(x, sag(x), "#f0dcb0")
        else:
            for j in range(4):
                s.put(x, sag(x) + j, "#8c5a3a" if j == 3 else ["#4fa9a6", "#f6f0de", "#ee7f5c"][(x - b0) // 4 % 3])
    s.art(["PPPP.", "PPPPP", ".PPPP"], b0 + 8, sag(b0 + 10) - 3, {"P": "#fff3c4"}, layer=NEAR)
    for i in posts:                                              # luces: los postes no cortan ni la mesa ni la hamaca
        s.rect(x0 + i, y - 47, 1, 48, "#6f8285"); s.rect(x0 + i - 1, y - 47, 3, 1, "#4a4f55")
    for p, q in zip(posts, posts[1:]):
        for i in range(p, q):
            yy = round(y - 46 + 7 * (1 - (2 * (i - p) / (q - p) - 1) ** 2))
            s.put(x0 + i, yy, "#4a4f55")
            if (i - p) % 9 == 5:
                s.put(x0 + i, yy + 1, "#ffe3a0", NEAR, True); s.put(x0 + i, yy + 2, "#ffc861", NEAR, True)
    leafy(s, x1 - 9, y - 4, 7); s.art(["PPPPPPPPP", "PPPPPPPPP", ".PPPPPPP."], x1 - 13, y - 2, {"P": "#e6dcc3"}, layer=NEAR)
    s.lights += [((x0, y - 60, x1, y + 2), x0 + 20 + i, y - 36, 40, "#ffdc94", .6) for i in (0, 45, 90, 130)]


# Sotano: la columna 0 de la escena es la 179 del campus, donde empieza la galeria de la cueva.
UNDER = 179
GARAGE_W = 179


def hazard(s, x, y, w, h=1, step=5):
    """Franja amarilla y negra."""
    for j in range(h):
        for i in range(w):
            s.put(x + i, y + j, "#2b2c2f" if ((i + j) // step) % 2 else "#f2c14e", ROOM)


def garage(r):
    """El garaje: estanteria, banco de taller, cargador y, al fondo, la puerta que da al tunel."""
    f = r.floor
    with r.draw() as s:
        r.paint("#8f979b", "#6b747a", "#f2c14e", ["#a7a49b", "#6d6b64"], lambda x, y: "#868e93" if y % 9 == 0 or (x + (y // 9 % 2) * 11) % 22 == 0 else None, 14)
        hazard(s, 0, r.h - 14, r.w)
        for x in (5, 40):                                        # estanteria
            s.rect(x, 5, 2, f - 5, "#4d565c", ROOM)
        for y in (18, 35):
            s.box(5, y, 37, 2, "#5b656c", "#8b98a4")
        boxes(s, 0, 17, ((9, 0, 12, 9), (24, 0, 11, 6)))
        boxes(s, 0, 34, ((8, 0, 10, 8), (21, 0, 15, 10)))
        boxes(s, 0, f, ((9, 0, 14, 12), (26, 0, 12, 8)))
        s.box(50, 9, 34, 16, "#b98a58", "#d3a876")               # herramientas
        for y in range(11, 24, 3):
            for x in range(52, 83, 3):
                s.put(x, y, "#8f6538", ROOM)
        s.art(["S.S", "SSS", ".S.", ".S.", ".S.", ".S.", "SSS", "S.S"], 54, 13, {"S": "#d5dbdf"})
        s.art(["KKKKK", "KKKKK", "..R..", "..R..", "..R..", "..R..", "..R.."], 60, 13, {"K": "#6b747b", "R": "#c96a4a"})
        s.art([".Y.", ".Y.", ".Y.", ".S.", ".S.", ".S."], 69, 13, {"Y": "#e9b93c", "S": "#d5dbdf"})
        s.art(["GGGGGG", "G....G", ".G..G.", "..GG.."], 75, 13, {"G": "#4fb8a3"})
        s.box(48, f - 16, 38, 3, WOOD, WOOD_L); s.box(50, f - 13, 3, 13, WOOD_D); s.box(68, f - 13, 16, 13, "#c8453a", "#ee7f70")
        for y in (f - 9, f - 5):
            s.rect(68, y, 16, 1, "#8e2c24", ROOM)
        for y in (f - 11, f - 7, f - 3):
            s.rect(74, y, 4, 1, "#f6d3cc", ROOM)
        s.art(["KKK.", "KKKK", ".K..", "KKK."], 53, f - 21, {"K": "#5b656c"}); s.box(74, f - 20, 7, 3, "#5d8fb0", "#9cc6df")
        for i in range(3):                                       # ruedas de repuesto
            s.box(91, f - 4 - i * 4, 11, 3, "#26272b", "#4a4b50")
        s.box(93, 12, 8, 11, "#e6e2d4", "#ffffff"); s.rect(95, 14, 4, 2, "#8fe0a0", ROOM, True)      # cargador, con el cable recogido
        for x, v in ((93, 24), (92, 26), (92, 28), (93, 30), (95, 31), (97, 31), (99, 30), (100, 28), (100, 26), (99, 24)):
            s.rect(x, v, 2, 2, "#2b2c2f", ROOM)
        s.rect(96, 25, 1, 3, "#5b656c", ROOM)
        s.box(138, 9, 17, 8, "#1f7a55", "#3fa37a")               # salida
        s.art(["...w..", "wwwww.", "wwwwww", "wwwww.", "...w.."], 144, 11, {"w": "#f6f0de"}, glow="w", line=None); s.art(["ww", "ww", "ww", "ww", "ww"], 140, 11, {"w": "#f6f0de"}, glow="w", line=None)
        s.rect(108, f, 48, 1, "#f2c14e", ROOM)                   # plaza pintada en el suelo
        c = Cel(14, 14)                                          # persiana enrollada, vista de lado
        for j in range(12):
            for i in range(12):
                d = np.hypot(i - 5.5, j - 5.5)
                if d < 5.6:
                    c.px(1 + i, 1 + j, "#8b959c" if int(d) % 2 else "#c3cad0")
        c.outline(OUT); s.cel(c, r.w - 13, 1, ROOM)
        s.rect(r.w - 3, 13, 1, f - 13, "#5b656c", ROOM); s.rect(r.w - 2, 13, 1, f - 13, "#c3cad0", ROOM)
        for x in (16, 60, 112):                                  # tubos del techo
            s.rect(x, 1, 18, 1, "#5b656c", ROOM); s.rect(x + 1, 2, 16, 1, "#fff6e0", ROOM, True)
            r.light(x + 9, 5, 60, "#fff0d4", .9)
    r.light(r.w - 8, 34, 34, "#ffe9c4", .5)


def tunnel(s):
    """El tunel de carretera por el que sale la furgoneta. Se repite hacia la derecha hasta el borde del dibujo."""
    r = Room(s, 0, 20, 40, 60)
    rows = {8: "#2b2520", 9: "#8d897c", 10: "#77736a", 11: "#5f5b52", 26: "#3f9a88", 27: "#2f7a6c", 46: "#aaa596", 47: "#8d897c", 48: "#77736a", 49: "#77736a", 54: "#8d897c", 55: "#5f5b52", 56: "#4d4a42", 57: "#2b2520"}
    with r.draw():
        for x in range(40):
            for y in range(8, 58):
                if y in rows:
                    col = rows[y]
                elif y < 40:                                     # azulejo
                    col = "#66706f" if y % 7 == 5 or (x + (y // 7 % 2) * 5) % 10 == 0 else "#75807f"
                    col = mix(col, "#000000", .36 if y == 12 else .17 if y == 13 else 0)
                elif y < 46:
                    col = "#565e63"
                else:                                            # calzada, con su linea
                    col = "#e9e4d2" if y == 51 and x % 20 < 11 else "#3a3d40" if (x * 7 + y * 3) % 11 else "#484c50"
                s.put(x, y, col, ROOM)
        hazard(s, 0, 40, 40)
        s.rect(12, 12, 16, 1, "#5b656c", ROOM); s.rect(13, 13, 14, 1, "#fff6e0", ROOM, True)
        for x in (4, 24):                                        # captafaros del bordillo
            s.rect(x, 48, 2, 1, "#ff8a5a", ROOM, True)
    for x in (-20, 20, 60):                                      # las lamparas de al lado tambien llegan
        r.light(x, 14, 34, "#ffe6bd", .85)


def basement(s):
    """Lo que nadie mira: servidores, archivo, el garaje y la galeria que llega de la cueva."""
    y, at = 20, lambda x: x - UNDER
    end = at(HQ[1])
    for x in range(at(HQ[0]), end):                              # losa del techo y cimiento
        for j, col in enumerate(["#5c594f", "#8d897c", "#77736a", "#5f5b52"]):
            s.put(x, y - 4 + j, col)
        for j, col in enumerate(["#8d897c", "#5f5b52", "#4d4a42", "#2b2520"]):
            s.put(x, y + 54 + j, col, ROOM)
    for x0, top in ((at(HQ[0]), 17), (end - 5, 12)):             # los dos muros, cada uno con su paso
        for i in range(5):
            tone = mix("#9a9588", "#ffffff", .2) if i == 0 else mix("#9a9588", "#000000", .3) if i == 4 else "#9a9588"
            s.rect(x0 + i, y, 1, 54, tone, ROOM)
            s.rect(x0 + i, y + top, 1, 52 - top, "#2e2a26", ROOM)
        s.rect(x0, y + top - 1, 5, 1, "#5f5b52", ROOM)
    for j in range(12, 52):                                      # la puerta del garaje, de canto
        for i in (0, 4):
            s.put(end - 5 + i, y + j, "#2b2c2f" if (j // 4) % 2 else "#f2c14e", ROOM)
        for i in (1, 2, 3):
            s.put(end - 5 + i, y + j, "#565e63", ROOM)
    s.rect(end - 5, y + 52, 5, 2, "#a7a49b", ROOM)
    paste(s, rooms.shaft, (359, 84, 385, 138), at(241), y, "hueco")
    s.rect(at(267), y, 1, 54, OUT, ROOM)
    paste(s, rooms.servers, "servidores", at(268), y)
    wall(s, at(381), y, 54, "#8b979b")
    paste(s, rooms.archive, "archivo", at(384), y)
    wall(s, at(497), y, 54, "#f2c14e")
    garage(Room(s, at(500), y, GARAGE_W))
    vault = np.round(np.abs(wave(77, 7, 2.6, at(HQ[0])))).astype(int)
    for x in range(at(HQ[0])):                                   # galeria de la cueva, con la vagoneta de los recados
        for v in range(12 + vault[x], 54):
            post, lintel = (x - 5) % 19 < 3 and v < 51, 17 <= v < 20
            col = [WOOD_L, WOOD, WOOD_D][v - 17] if lintel else [WOOD_L, WOOD, WOOD_D][(x - 5) % 19] if post else "#2e2419" if v == 12 + vault[x] else "#8a7258" if v >= 51 else "#4a3d31" if (x * 5 + v * 3) % 29 else "#5b4c3d"
            s.put(x, y + v, mix(col, "#000000", .3) if v == 20 and not post else col, ROOM)
        s.put(x, y + 50, "#c3cad0", ROOM); s.put(x, y + 51, "#5b4a3a" if x % 5 else "#94673c", ROOM)
    for x in range(5, at(HQ[0]) - 3, 19):                        # tornapuntas
        for i in range(3):
            s.put(x + 3 + i, y + 22 - i, WOOD, ROOM); s.put(x - 1 - i, y + 22 - i, WOOD_D, ROOM)
    s.box(25, y + 39, 16, 9, "#7c8794", "#a9b3bd"); s.art(["KK...KK", "KK...KK"], 29, y + 48, {"K": "#26272b"}, line=None)
    s.art(["..WWW...", ".WWwWWW.", "WWWWWWWW"], 28, y + 35, {"W": "#ffffff", "w": "#9aa6ad"})
    for x in (15, 34, 53):
        s.rect(x, y + 20, 1, 2, "#2b2c2f", ROOM); s.rect(x - 1, y + 22, 3, 3, "#ffe3a0", ROOM, True)
        s.lights.append(((0, y + 12, at(HQ[0]), y + 54), x, y + 24, 32, "#ffc97a", .9))


def facade(s):
    """Los dos muros de Trex, uno al lado del otro: franjas que se estiran a lo alto."""
    for i in range(5):
        for x in (0, 5):
            s.rect(x + i, 100, 1, 2, mix("#b9b4a6", "#ffffff", .18) if i == 0 else mix("#b9b4a6", "#000000", .25) if i == 4 else "#b9b4a6")


def exit_(s):
    """La salida de Trex al puente."""
    glass_door(s, 0, 134)


def porch(s):
    """La puerta de Trex que da al jardin, de canto, con su marquesina. La columna 40 es la del muro y la fila 200, la acera."""
    x, y = 40, 200
    glass_door(s, x, y - 2)
    for i in range(14):
        for j in range(7):
            if j < 5 or i % 4 in (1, 2):
                s.put(x - 14 + i, y - 41 + (13 - i) // 4 + j, "#fdf8ea" if (i // 4) % 2 else "#2f8576")
    s.rect(x - 1, y - 43, 1, 12, "#4a4f55"); s.rect(x - 5, y - 2, 5, 2, "#a39e90"); s.rect(x - 5, y - 2, 5, 1, "#cfcabb")
    s.rect(x - 3, y - 32, 2, 3, "#ffe9ad", NEAR, True)
    s.lights.append(((x - 16, y - 44, x + 5, y), x - 4, y - 32, 36, "#ffdc94", 1.0))
