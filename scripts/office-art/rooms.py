"""Salas de la oficina. Cada funcion dibuja una sala sola, en su sitio de la escena, y deja sus lamparas en `s.lights`."""
import numpy as np

from bodies import WOOD, WOOD_D, WOOD_L
from canvas import NEAR, OUT, ROOM, SKY, Cel, mix, strata, wave
from font import write

# sala: recuadro (x0, y0, x1, y1). Un despacho mide 113 x 54.
A, B = (141, 84, 254, 138), (254, 84, 367, 138)
ROOMS = {"claude": A, "sala": B, "codex": (406, 84, 519, 138), "trex": (141, 146, 254, 200), "cafe": (254, 146, 367, 200), "agy": (406, 146, 519, 200),
         "libre": A, "servidores": A, "juegos": A, "archivo": A, "jardin": A, "pasillo": (385, 84, 406, 138), "hueco": (359, 84, 385, 146),
         "hueco-bajo": (359, 208, 385, 272), "vestibulo": (141, 208, 367, 272), "garaje": (385, 208, 519, 272)}
TUBE = 399                                            # eje del tubo vertical, en los pasillos
BONE_DX, BONE_DY = -44, -8

LOGO = """.......1111..................
.....1111111.................
..11111333111111111..........
.11111133311111111111111.....
21...1133311......1111111111.
21...111.111.....1111111...11
211.1111.1111...111..111..111
21...111.1111..11111111111111
21...111111111111111111111111
21112222222211111111111111111
2111........1111111111111111.
.11..........1.1.1.1.1.1.1.1.
.111.........1.1111111.1.1...
.11111111.....1111111.1.1.1..
.111111111111111111111111111.
.22211111111111111111111222..
....11111111111111122222.....
....222222222222222..........""".split("\n")


def monitor(s, x, y, stand=4, col="#33363b", light="#5b6067"):
    """Marco de 26 x 17 con pantalla de 22 x 13. La animacion se pinta encima."""
    s.box(x, y, 26, 17, col, light)
    for j in range(13):
        for i in range(22):
            s.put(x + 2 + i, y + 2 + j, "#26292e" if (i + j) % 11 == 0 else "#15171a", ROOM)
    s.box(x + 11, y + 18, 4, stand - 1, light, line=None)
    s.box(x + 7, y + 17 + stand, 12, 1, light, line=None)


def pendant(s, x, y0, length, shade, w=11):
    for y in range(y0, y0 + length):
        s.put(x, y, "#2a2522", ROOM)
    c = Cel(w + 4, 9)
    for j in range(4):
        half = 1 + j * (w // 2 - 1) / 3
        for i in range(int(-half), int(half) + 1):
            c.px(w // 2 + 2 + i, 1 + j, shade)
    for i in range(-w // 2 + 2, w // 2):
        c.px(w // 2 + 2 + i, 5, "#fff0bf", True)
    c.outline(OUT)
    s.cel(c, x - w // 2 - 2, y0 + length - 1, ROOM)
    return (x, y0 + length + 4)


def books(s, x, y, w, seed, tones):
    r = np.random.default_rng(seed)
    px = x
    while px < x + w - 1:
        bw, bh = int(r.integers(2, 4)), int(r.integers(6, 10))
        if px + bw > x + w:
            break
        tone = tones[int(r.integers(0, len(tones)))]
        if r.random() < .14:
            px += 2; continue
        for j in range(bh):
            for i in range(bw):
                s.put(px + i, y - 1 - j, mix(tone, "#000000", .22) if i == bw - 1 and bw > 2 else tone, ROOM)
        s.put(px, y - bh + 2, mix(tone, "#ffffff", .5), ROOM)
        px += bw


def leafy(s, x, y, size, tones=("#4f8f55", "#7fbb70", "#33663f"), n=7, spread=1.2):
    c = Cel(60, 60)
    for m, a in enumerate(np.linspace(-spread, spread, n)):
        px, py = 30.0, 50.0
        for k in range(size):
            px += np.sin(a) * (.55 + k * .06); py += -np.cos(a) * 1.15 + k * .045
            c.px(px, py, tones[m % 2]); c.px(px + 1, py, tones[2])
            if k > size * .45:
                c.px(px, py - 1, tones[1]); c.px(px - 1, py, tones[m % 2])
    c.outline("#1b2a1e")
    s.cel(c, x - 30, y - 50, ROOM)


def wall(s, room, top, low, trim, floor, pattern=None, dado=12):
    x0, y0, x1, y1 = ROOMS[room]
    for y in range(y0, y1):
        for x in range(x0, x1):
            if y >= y1 - 2:
                col = floor[0] if y == y1 - 2 and (x - x0) % 17 else floor[1]
            elif y >= y1 - dado:
                col = trim if y == y1 - dado else low
            else:
                col = (pattern and pattern(x - x0, y - y0)) or top
            s.put(x, y, col, ROOM)
    for x in range(x0, x1):                           # sombra bajo el techo
        s.c[y0, x] *= .62; s.c[y0 + 1, x] *= .82


def window(s, x, y, w, h, frame, cols=0, rows=0, round_=False):
    """Hueco transparente: detras quedan el cielo, el volcan y la ciudad."""
    for j in range(-2, h + 2):
        for i in range(-2, w + 2):
            inside = 0 <= i < w and 0 <= j < h
            if round_:
                d = np.hypot((i - w / 2 + .5) / (w / 2), (j - h / 2 + .5) / (h / 2))
                if d > 1 + 4 / w:
                    continue
                inside = d <= 1
            if not inside:
                s.put(x + i, y + j, frame if j < h else mix(frame, "#000000", .25), ROOM)
            elif (cols and i % (w // cols) == w // cols - 1 and i < w - 2) or (rows and j == h // 2):
                s.put(x + i, y + j, frame, ROOM)
            else:
                s.put(x + i, y + j, "#000000", SKY)


def glass(s):
    """Tabique de cristal visto de canto, con su puerta abierta hacia la derecha. Ocupa 12 x 54 desde (140, 84)."""
    x, y0, y1 = 141, 84, 138
    for y in range(y0, y1):
        for i in range(2):
            if y < y0 + 12 or y > y1 - 4:
                s.put(x + i, y, (["#e9efec", "#9fb0b0"] if y < y0 + 12 else ["#cfdedb", "#8fa3a3"])[i], ROOM)
    s.rect(x - 1, y0 + 11, 4, 2, "#6f8285", ROOM)
    for y in range(y0 + 13, y1 - 3):
        for i in range(9):
            if i == 8 or y == y0 + 13:
                s.put(x + 1 + i, y, "#dfeae7", ROOM)
            else:
                s.put(x + 1 + i, y, "#e6fbf6", ROOM); s.alpha[y, x + 1 + i] = .34 if (i + y) % 9 < 2 else .17
    s.rect(x + 6, y1 - 24, 1, 5, "#f2c14e", ROOM); s.alpha[y1 - 24:y1 - 19, x + 6] = 1


def stub(s, x, room, length=9):
    """Boca del tubo neumatico: aqui llegan los mensajes de cada asistente."""
    y0 = ROOMS[room][1]
    pipe(s, x, y0, y0 + length, ROOM)
    s.box(x - 3, y0 + length, 7, 3, "#d9a83a", "#f7d777", "#a87a22")


def pipe(s, x, y0, y1, layer):
    for y in range(y0, y1):
        for i, col in enumerate(["#8fc9bd", "#24403f", "#3a605c", "#24403f", "#5d958b"]):
            s.put(x - 2 + i, y, "#d9d4c4" if y % 14 == 0 else col, layer, layer == NEAR)


def slab(s, x0, x1, y):
    """Forjado con el tubo de cristal por dentro; se repite cada 22 pixeles."""
    for x in range(x0, x1):
        ring = (x - x0) % 22 < 2
        for j, col in enumerate(["#e3dfd2", "#a39e90", "#79b8ac", "#24403f", "#2f524f", "#24403f", "#4f857c", "#77736a"]):
            s.put(x, y + j, "#d9d4c4" if ring and 1 < j < 7 else col, NEAR, 1 < j < 7 and not ring)


# ------------------------------------------------------------------ despachos


def office_claude(s, look=0):
    """Biblioteca: madera, libros, te y alfombra."""
    n = "claude"
    paint, stripe = [("#5f8069", "#587862"), ("#7a5a5e", "#725357"), ("#56718a", "#4f6980")][look]
    wall(s, n, paint, "#6b4a30", "#a87c4e", ["#a06c42", "#6f4629"], lambda x, y: stripe if (x // 7) % 2 else None)
    window(s, 180, 87, 23, 17, WOOD_L, cols=2)
    tones = ["#e0a94a", "#6f9a86", "#e9dcc0", "#8c3b2a", "#7f94ab", "#d06e4c", "#4c5f7a"]
    with s.at(ROOMS[n]):
        for y in range(85, 110):                          # cortinas
            for i in range(3):
                for x in (175, 205):
                    s.put(x + i, y, ["#8c3b2a", "#a84f38", "#7a3223"][i], ROOM)
        s.box(142, 100, 30, 36, WOOD_D, WOOD_L)             # estanteria
        for i, y in enumerate((111, 123, 135)):
            s.box(144, y - 10, 26, 10, "#3f2a1b", line=None)
            books(s, 145, y, 16 if i == 0 else 24, 20 + i, tones)
            s.rect(143, y, 28, 1, WOOD_L, ROOM)
        s.art([".BB.", "BGGB", "BGBB", ".BB.", "..K.", ".KKK"], 163, 105, {"B": "#5d8fb0", "G": "#7fae74", "K": "#c9a227"})
        for x in range(174, 206):                         # alfombra
            s.put(x, 136, "#c9a227" if (x // 3) % 4 == 0 else "#8c3b2a", ROOM); s.put(x, 137, "#6b2c20", ROOM)
    with s.at(ROOMS[n], -99, -10):
        s.box(279, 124, 4, 15, "#c98f3a", "#e9b95e"); s.box(280, 137, 17, 3, "#c98f3a", "#e9b95e")   # silla
        s.box(287, 140, 2, 4, "#3b3a40", line=None); s.box(281, 144, 14, 2, "#3b3a40", line=None)
        monitor(s, 316, 110)
        s.box(306, 132, 39, 3, "#b98250", "#dba970")        # escritorio
        s.box(308, 135, 3, 11, WOOD_D); s.box(329, 135, 14, 11, WOOD, WOOD_L)
        s.rect(331, 139, 10, 1, WOOD_D, ROOM); s.put(336, 137, "#e8d3a4", ROOM); s.put(336, 142, "#e8d3a4", ROOM)
        s.rect(307, 130, 9, 2, "#ece3cf", ROOM); s.rect(307, 131, 9, 1, "#b3a78c", ROOM)
        s.art(["WWW.", "WWWW", "WWW."], 341, 128, {"W": "#f4efe2"})
    with s.at(ROOMS[n]):
        x, y = pendant(s, 212, 84, 5, "#e0a94a", 13)
        stub(s, 232, n, 7)
    s.lights += [(n, x, y, 62, "#ffca7d", 1.0), (n, 229, 108, 26, "#ffb98a", .35), (n, 157, 94, 34, "#ffb463", .4)]


def office_codex(s, look=0):
    """Laboratorio rapido: servidor, pizarra, cinta de correr y latas."""
    n = "codex"
    paint, joint, low, trim = [("#48617c", "#435972", "#2d3e52", "#6d8aa8"), ("#5d5878", "#555070", "#38344c", "#8d86ad")][look]
    wall(s, n, paint, low, trim, ["#7d8b98", "#4a5560"], lambda x, y: joint if x % 24 == 0 else None)
    window(s, 471, 88, 43, 10, "#c3ced8", cols=3)
    with s.at(ROOMS[n]):
        s.box(409, 100, 15, 36, "#1d2732", "#3a4b5c")       # servidores
        for r in range(7):
            s.rect(410, 101 + r * 5, 13, 3, "#2c3a48", ROOM)
    with s.at(ROOMS[n], 10, -9):
        s.box(427, 95, 23, 16, "#eef2f0", "#ffffff")          # pizarra
        for i, h in enumerate((3, 5, 4, 8, 11)):
            s.rect(434 + i * 3, 109 - h, 2, h, "#4d93dc" if i < 4 else "#e9a23c", ROOM)
        s.rect(429, 98, 6, 1, "#9aa6ad", ROOM); s.rect(429, 100, 4, 1, "#9aa6ad", ROOM)
    with s.at(ROOMS[n], 8, -10):
        s.box(417, 142, 33, 4, "#23282e", "#5a646e")          # cinta de correr
        for x in range(419, 449, 4):
            s.put(x, 143, "#7b8791", ROOM)
        s.line(448, 141, 450, 134, "#aeb9c2", 2, ROOM); s.box(447, 132, 6, 2, "#e0674f")
        monitor(s, 459, 112, 1, "#20262d", "#4d5b69")
        s.box(453, 131, 40, 3, "#dfe6ec", "#ffffff")          # escritorio alto
        s.box(457, 134, 2, 12, "#8b98a4"); s.box(487, 134, 2, 12, "#8b98a4")
        s.rect(454, 129, 5, 2, "#2b333b", ROOM)
        s.box(486, 116, 8, 14, "#20262d", "#4d5b69")           # segunda pantalla, vertical
        for j in range(5):
            s.rect(488, 118 + j * 2, 2 + (j * 3) % 4, 1, ["#78aef0", "#7fd0c0", "#e9c46a"][j % 3], ROOM)
        for i, col in enumerate(("#5fc08a", "#e0674f", "#5fc08a")):
            s.box(463 + i * 5, 141, 3, 5, col, "#e8edf0")
    with s.at(ROOMS[n]):
        s.rect(505, 118, 14, 1, "#c3ced8", ROOM)              # repisa con trofeo
        s.art(["YYYYY", ".YYY.", "..Y..", ".YYY."], 508, 113, {"Y": "#e9b93c"})
        s.art(["Y..........Y", ".YYYYYYYYYY.", ".WW......WW."], 505, 133, {"Y": "#e9a23c", "W": "#f4f4ee"})  # monopatin
        for x in range(410, 516):                            # tira de luz del techo
            s.put(x, 85, "#e8f3ff", ROOM, True)
        stub(s, 465, n, 7)
    s.lights += [(n, 440, 86, 66, "#cfe4ff", .72), (n, 492, 88, 54, "#cfe4ff", .55), (n, 480, 106, 30, "#8fc0ff", .5), (n, 416, 116, 20, "#7fc8e0", .4)]


def chair(s, x, y, tone, light, way):
    """Silla de reunion, de perfil."""
    s.box(x if way > 0 else x + 9, y, 2, 11, tone, light); s.box(x, y + 11, 11, 2, tone, light)
    s.box(x + 5, y + 13, 1, 5, "#3b3a40", line=None); s.box(x + 1, y + 18, 9, 1, "#3b3a40", line=None)


def meeting(s):
    """La sala de reuniones: mesa larga, el plan en la pantalla y el volcan por la ventana."""
    n = "sala"
    wall(s, n, "#cdb78d", "#7b5a3c", "#a87c4e", ["#8a7f76", "#5f5650"], lambda x, y: "#c3ac80" if x % 13 == 0 else None)
    window(s, 259, 88, 27, 24, "#5b4733", cols=0, rows=0)
    window(s, 338, 88, 24, 24, "#5b4733", cols=2, rows=0)
    with s.at(ROOMS[n]):
        s.box(291, 87, 34, 22, "#23282c", "#4d565c")          # pantalla de la sala
        for j in range(18):
            for i in range(30):
                s.put(293 + i, 89 + j, "#1a1f24" if (i + j) % 13 else "#232a30", ROOM)
        chair(s, 270, 117, "#2f8576", "#57b3a2", 1)
        chair(s, 334, 117, "#2f8576", "#57b3a2", -1)
        s.box(284, 121, 48, 3, "#b98250", "#e2b57c")          # mesa
        for x in (290, 323):
            s.box(x, 124, 3, 12, WOOD_D)
        s.rect(295, 119, 7, 2, "#ffffff", ROOM); s.rect(295, 120, 7, 1, "#b9c2c6", ROOM)
        s.art(["SSSS", "SLLS", "SSSS"], 306, 118, {"S": "#5b656c", "L": "#7fd8c5"})
        s.art(["WW", "WW"], 316, 119, {"W": "#f4efe2"}, line=None)
        s.art([".r.", "rRr", ".g.", "gGg"], 320, 117, {"r": "#e2574c", "R": "#f29a86", "g": "#4f8f55", "G": "#7fbb70"}, line=None)
        stub(s, 329, n, 5)
        for x in range(290, 325):
            s.put(x, 85, "#fff0c9", ROOM, True)
    s.lights += [(n, 308, 88, 66, "#ffe0ad", .95), (n, 270, 96, 40, "#ffe0ad", .5), (n, 346, 96, 40, "#ffe0ad", .5)]


# ------------------------------------------------------------------ taller y cafeteria


def office_trex(s):
    """Taller: herramientas, un PC abierto y cajas."""
    n = "trex"
    brick = lambda x, y: "#7d8f86" if y % 6 == 5 or (x + (y // 6 % 2) * 6) % 12 == 0 else None
    wall(s, n, "#8c9e94", "#4f6159", "#a9bab0", ["#a39a86", "#6d6656"], brick)
    window(s, 145, 163, 21, 15, "#d7ddd6", cols=2)
    with s.at(ROOMS[n]):
        s.box(143, 184, 17, 14, "#c8453a", "#ee7f70")          # carro de herramientas
        for y in (187, 191, 195):
            s.rect(144, y, 15, 1, "#8e2c24", ROOM); s.rect(150, y - 1, 3, 1, "#f6d3cc", ROOM)
        s.box(145, 180, 6, 3, "#e9b93c", "#f7dc94"); s.box(154, 178, 3, 5, "#5d8fb0", "#9cc6df")
        s.line(166, 176, 164, 195, WOOD_L, 1, ROOM)              # la escoba sigue por aqui
        s.art(["YYYY", "YYYY", "YyYy"], 162, 194, {"Y": "#e2b354", "y": "#b98a34"})
    with s.at(ROOMS[n], -106, -8):
        s.box(298, 157, 34, 19, "#b98a58", "#d3a876")          # panel de herramientas
        for y in range(159, 175, 3):
            for x in range(300, 331, 3):
                s.put(x, y, "#8f6538", ROOM)
        s.art(["S.S", "SSS", ".S.", ".S.", ".S.", ".S.", "SSS", "S.S"], 301, 160, {"S": "#d5dbdf"})
        s.art(["KKKKK", "KKKKK", "..R..", "..R..", "..R..", "..R..", "..R.."], 307, 161, {"K": "#6b747b", "R": "#c96a4a"})
        s.art([".Y.", ".Y.", ".Y.", ".S.", ".S.", ".S."], 316, 161, {"Y": "#e9b93c", "S": "#d5dbdf"})
        s.art(["GGGGGG", "G....G", ".G..G.", "..GG.."], 322, 160, {"G": "#4fb8a3"})
        monitor(s, 312, 168, 3)
        s.box(306, 189, 46, 3, "#b98250", "#dba970")            # banco de trabajo
        s.box(309, 192, 3, 14, WOOD_D); s.box(346, 192, 3, 14, WOOD_D); s.rect(312, 200, 34, 2, WOOD, ROOM)
        s.rect(306, 187, 7, 2, "#ece3cf", ROOM)
        s.box(340, 172, 11, 16, "#d9dcd2", "#f8f9f2")           # el PC que esta limpiando
        s.rect(342, 174, 7, 12, "#1f2a28", ROOM)
        s.art([".TT.", "TKKT", "TKKT", ".TT."], 343, 175, {"T": "#7fe6cf", "K": "#24443d"}, glow="T", line=None)
        s.rect(343, 181, 5, 1, "#4fb8a3", ROOM, True); s.rect(343, 183, 4, 1, "#e9b93c", ROOM, True)
        for x, y, w, h in ((314, 194, 11, 6), (328, 193, 13, 7)):
            s.box(x, y, w, h, "#c39a66", "#e0bd8c"); s.rect(x + w // 2 - 1, y, 2, h, "#e9d9b4", ROOM)
    with s.at(ROOMS[n]):
        x, y = pendant(s, 187, 146, 3, "#e2574c", 7)
        x2, y2 = pendant(s, 244, 146, 3, "#e2574c", 13)
        stub(s, 231, n, 6)
    s.lights += [(n, x, y, 58, "#ffd9a0", 1.0), (n, x2, y2, 52, "#ffd9a0", .85), (n, 218, 170, 24, "#7fe6cf", .35)]


def cafe(s):
    """La cafeteria: aqui descansan los que estan en espera."""
    n = "cafe"
    tile = lambda x, y: "#6f3a48" if (x + y) % 18 == 0 or (x - y) % 18 == 0 else None
    wall(s, n, "#7d4553", "#e6dcc3", "#f3ecd8", ["#d9cfb6", "#5b3a40"], tile, 15)
    x0, _, x1, y1 = ROOMS[n]
    for y in range(y1 - 14, y1 - 2):                            # azulejo
        for x in range(x0, x1):
            if (x - x0) % 6 == 5 or (y1 - y) % 6 == 3:
                s.put(x, y, "#cabfa3", ROOM)
    for x in range(x0, x1):                                     # suelo de damero
        for j in range(2):
            s.put(x, y1 - 2 + j, "#4a2f35" if ((x - x0) // 5) % 2 else "#e6dcc3", ROOM)
    window(s, 322, 153, 32, 17, "#f3ecd8", cols=2)
    with s.at(ROOMS[n]):
        s.box(258, 150, 23, 15, "#2b3230", "#8a6848", "#8a6848")   # la pizarra del cafe
        s.art(["w.w..", ".w.w.", "WWWW.", "WWWWW", "WWWWW", "WWWW."], 261, 153, {"W": "#f6f0e0", "w": "#a9b6b0"}, line=None)
        for j, w in enumerate((8, 5, 7)):
            s.rect(270, 154 + j * 3, w, 1, ["#f2c14e", "#d5ded8", "#d5ded8"][j], ROOM)
        s.box(257, 183, 34, 3, "#e2b57c", "#f4d3a2")             # barra
        s.box(258, 186, 32, 12, "#3f6f66", "#5d958b")
        for x in range(263, 290, 6):
            s.rect(x, 187, 1, 11, "#335a53", ROOM)
        s.box(260, 169, 13, 13, "#c8453a", "#ee7f70"); s.rect(262, 174, 9, 6, "#2b1b19", ROOM)   # cafetera
        s.art(["WWW", "WWW"], 265, 178, {"W": "#f6f0e0"}, line=None)
        s.put(270, 171, "#8fe0a0", ROOM, True); s.rect(262, 171, 4, 1, "#f6d3cc", ROOM)
        s.box(276, 176, 9, 1, "#d5dbdf"); s.art([".OO.", "OooO", ".OO."], 277, 172, {"O": "#e9b469", "o": "#b97a3a"}); s.art(["PP", "PP"], 283, 173, {"P": "#e98aa0"}, line=None)
        s.box(300, 189, 14, 2, "#e2b57c", "#f4d3a2"); s.box(306, 191, 2, 6, "#5b4733"); s.box(303, 197, 8, 1, "#5b4733")   # mesita
        s.art(["WW", "WW"], 303, 186, {"W": "#f6f0e0"}); s.art(["GG", "GG", "WW"], 309, 185, {"G": "#6fae6a", "W": "#f6f0e0"})
        s.line(294, 146, 294, 155, "#c9c0ac", 1, ROOM); s.line(316, 146, 316, 155, "#c9c0ac", 1, ROOM); s.box(292, 156, 27, 1, "#d9a83a", "#f7d777")   # barra para colgarse
        for i, x in enumerate(range(258, 358, 9)):                # guirnalda de bombillas
            s.put(x, 148 + (i % 2), "#ffe3a0", ROOM, True); s.put(x + 1, 148 + (i % 2), "#ffc861", ROOM, True)
        for x in range(255, 359):
            if not s.glow[147, x]:
                s.put(x, 147, "#3a2429", ROOM)
    with s.at(ROOMS[n], 61, -8):                                       # sofa
        s.box(258, 189, 36, 10, "#3f9583", "#6bc4b1"); s.box(258, 198, 36, 5, "#358573", "#59b4a0")
        s.box(256, 193, 5, 12, "#3f9583", "#6bc4b1"); s.box(291, 193, 5, 12, "#3f9583", "#6bc4b1")
        s.rect(276, 190, 1, 9, "#2c6d5f", ROOM); s.rect(259, 204, 3, 2, WOOD_D, ROOM); s.rect(290, 204, 3, 2, WOOD_D, ROOM)
        s.art(["YYYYY", "YyYyY", "YYYYY", "YyYyY"], 262, 193, {"Y": "#e9b93c", "y": "#c98f24"})
    s.lights += [(n, 268, 152, 54, "#ffcf8a", .9), (n, 306, 150, 56, "#ffcf8a", .8), (n, 342, 150, 54, "#ffcf8a", .85)]


def office_agy(s):
    """Sin gravedad: medio mobiliario esta en el techo y el resto flota."""
    n = "agy"
    wall(s, n, "#cfdccb", "#a9c2ab", "#eef4e6", ["#e6e2d2", "#a9a693"], lambda x, y: "#c5d4c2" if (x + y) % 16 == 0 or (x - y) % 16 == 0 else None)
    window(s, 486, 155, 30, 30, "#f6f7ee", round_=True)
    with s.at(ROOMS[n], 16, -8):                                       # butaca pegada al techo
        s.box(446, 154, 3, 1, WOOD_D, line=None); s.box(459, 154, 3, 1, WOOD_D, line=None)
        s.box(444, 155, 20, 5, "#e7b94e", "#f4d583"); s.box(444, 159, 4, 5, "#d6a63a"); s.box(460, 159, 4, 5, "#d6a63a"); s.box(448, 160, 12, 7, "#d6a63a", "#e7b94e")
    with s.at(ROOMS[n], 22, -7):                                       # planetas colgantes
        for x, y, r, col in ((390, 179, 3, "#e0674f"), (398, 187, 2, "#e7b94e"), (406, 178, 2, "#4d93dc")):
            s.line(x, 171, x, y - r, "#8c9a90", 1, ROOM)
            cel = Cel(12, 12)
            for j in range(-r, r + 1):
                for i in range(-r, r + 1):
                    if i * i + j * j <= r * r + .6:
                        cel.px(5 + i, 5 + j, mix(col, "#ffffff", .3) if i + j < -1 else col)
            cel.outline("#3b4a42")
            s.cel(cel, x - 5, y - 5, ROOM)
        s.rect(388, 171, 21, 1, "#8c9a90", ROOM)
    with s.at(ROOMS[n]):                                               # barra para dormir colgado, y cojines por si vuelve la gravedad
        s.line(411, 146, 411, 157, "#7b8a80", 1, ROOM); s.line(434, 146, 434, 157, "#7b8a80", 1, ROOM); s.box(409, 158, 28, 1, "#b98250")
        for x, col, lit in ((410, "#2ba67b", "#7fd0aa"), (424, "#e7b94e", "#f7dc94"), (416, "#e0674f", "#f29a86")):
            s.box(x, 191 if x != 416 else 186, 15, 6, col, lit)
        leafy(s, 511, 193, 7)
        s.art(["WWWWW", "WWWWW", ".WWW."], 509, 195, {"W": "#f6f7ee"})
        stub(s, 485, n, 3)
        for x in range(410, 516):
            if s.layer[146, x] == ROOM and not 482 <= x <= 488:
                s.put(x, 146, "#fff6d8", ROOM, True)
    s.lights += [(n, 478, 162, 56, "#fff0c4", .62), (n, 426, 152, 62, "#fff3d8", .5), (n, 456, 176, 30, "#9ff0c4", .22)]


# ------------------------------------------------------------------ comunicaciones


def corridor(s, look):
    """Pasillo junto al ascensor, con el tubo de los mensajes."""
    n, y0 = "pasillo", 84
    wall(s, n, "#b9c7bf", "#8ea099", "#dfe8e2", ["#8a7f76", "#5f5650"], lambda x, y: "#afbeb5" if x % 7 == 0 else None)
    pipe(s, TUBE, y0, 138, ROOM)
    s.rect(387, y0 + 1, 8, 1, "#fff6d8", ROOM, True)
    if look == 0:                                               # agua fria y corcho
        s.art([".BBBB.", "BbBBBB", "BbBBBB", "BBBBBB", ".BBBB."], 387, 109, {"B": "#7cc0e0", "b": "#d3eefa"})
        s.box(387, 115, 6, 20, "#eef0ec", "#ffffff", "#c3c9c6"); s.rect(389, 118, 2, 1, "#e2574c", ROOM); s.rect(389, 120, 2, 3, "#8b98a4", ROOM)
        s.box(386, 92, 8, 9, "#c99a5f", "#e2b57c"); s.rect(387, 94, 3, 3, "#fff3c4", ROOM); s.rect(391, 96, 2, 3, "#9fd8cf", ROOM); s.put(388, 98, "#e98aa0", ROOM)
    elif look == 1:                                             # cartel y ficus
        s.box(386, 94, 8, 11, "#f4efe2", "#ffffff"); s.art([".r.", "rrr", "..."], 389, 97, {"r": "#e2574c"}, line=None); s.rect(387, 102, 6, 1, "#9aa6ad", ROOM)
        leafy(s, 390, 128, 8, spread=.9)
        s.art(["PPPPPP", "PPPPPP", ".PPPP.", ".PPPP."], 387, 131, {"P": "#e6dcc3"})
    else:                                                       # la fotocopiadora: la hoja que sale se anima encima
        s.box(386, 92, 8, 6, "#4fb8a3", "#8fdccb"); s.rect(388, 94, 4, 1, "#f6f0de", ROOM)
    s.lights += [(n, 391, y0 + 3, 50, "#fff0d0", .85)]


def shaft(s, n):
    """Un piso del hueco del ascensor. Los de arriba incluyen el canto del forjado."""
    x0, y0, x1, y1 = ROOMS[n]
    floor = y1 if n == "hueco-bajo" else y1 - 8
    for y in range(y0, y1):
        for x in range(x0, x1):
            i = x - x0
            col = "#dfe6e4" if i in (0, 25) else "#8b979b" if i in (1, 24) else "#566369" if i in (4, 21) else "#2a3338" if (y % 14) else "#3f4b51"
            if i in (12, 13):
                col = "#6d7a80" if (y // 2) % 2 else "#4d595f"
            s.put(x, y, col, ROOM)
    for x in range(x0, x1):                                      # rellano
        for j, col in enumerate(["#c9c4b6", "#8a7f76", "#5f5650"]):
            s.put(x, floor - 3 + j, col if 0 < x - x0 < 25 else "#dfe6e4", ROOM)
    s.box(x0 + 7, y0, 12, 8, "#15171a")                          # aqui se escribe el numero de planta
    s.lights += [(n, x0 + 13, y0 + 12, 40, "#fff0d0", .8)]
    if floor < y1:
        s.rect(x0 + 1, floor, 24, 1, "#77736a", ROOM); s.rect(x0 + 1, y1 - 1, 24, 1, "#77736a", ROOM)


# ------------------------------------------------------------------ salas sin dueno


def office_free(s):
    """Despacho libre: mesa por estrenar, plastico en la silla y una caja con la planta de bienvenida."""
    n = "libre"
    wall(s, n, "#c9c3b2", "#a9a18c", "#e6e0cf", ["#b49a78", "#7d6648"], lambda x, y: "#c1bba9" if x % 19 == 0 else None)
    window(s, 180, 90, 30, 18, "#f1ecdd", cols=2)
    s.box(146, 92, 19, 13, "#e9b93c", "#f7dc94")                  # «se busca asistente»
    s.rect(155, 95, 1, 7, "#3a2808", ROOM); s.rect(152, 98, 7, 1, "#3a2808", ROOM)
    s.box(196, 121, 40, 3, "#d3b27f", "#ecd3a6")
    s.box(199, 124, 3, 12, "#a5814f"); s.box(230, 124, 3, 12, "#a5814f")
    s.box(180, 113, 3, 13, "#8fa3a3", "#b9c7c7"); s.box(181, 125, 13, 3, "#8fa3a3", "#b9c7c7"); s.box(187, 128, 2, 4, "#5f6b6b", line=None); s.box(183, 132, 10, 2, "#5f6b6b", line=None)
    s.box(212, 109, 14, 11, "#c39a66", "#e0bd8c"); s.rect(218, 109, 2, 11, "#e9d9b4", ROOM)
    leafy(s, 219, 107, 6)
    s.box(145, 124, 15, 12, "#c39a66", "#e0bd8c"); s.rect(152, 124, 2, 12, "#e9d9b4", ROOM)
    s.box(148, 115, 10, 8, "#c39a66", "#e0bd8c"); s.rect(152, 115, 2, 8, "#e9d9b4", ROOM)
    x, y = pendant(s, 216, 84, 4, "#8fa3a3", 11)
    s.lights += [(n, x, y, 60, "#ffe6bd", .8), (n, 160, 96, 44, "#ffe6bd", .35)]


def servers(s):
    """Sala de maquinas: cada terminal abierta da vida a estos armarios."""
    n = "servidores"
    wall(s, n, "#34424c", "#26313a", "#51636f", ["#5b666d", "#363f45"], lambda x, y: "#303d46" if y % 11 == 0 else None, 8)
    for x in range(145, 252, 3):                                  # bandeja de cables
        s.put(x, 88, "#6f8285", ROOM)
    for y, col in ((86, "#4fb8a3"), (87, "#e9a23c"), (89, "#5d8fb0")):
        s.rect(143, y, 109, 1, col, ROOM)
    for n_, x in enumerate((145, 163, 181)):
        s.box(x, 95, 15, 40, "#1b2329", "#3a4852")
        for r in range(7):
            s.rect(x + 1, 97 + r * 5, 13, 3, "#29343c", ROOM)
        s.line(x + 7, 90, x + 7, 94, ["#4fb8a3", "#e9a23c", "#5d8fb0"][n_], 1, ROOM)
    monitor(s, 212, 99, 3, "#20262b", "#4d5b63")
    s.box(204, 120, 42, 3, "#7f8d94", "#b3c0c5"); s.box(207, 123, 3, 13, "#4d5b63"); s.box(240, 123, 3, 13, "#4d5b63")
    s.rect(214, 118, 13, 2, "#12171a", ROOM); s.art(["OO", "OO", "OO"], 240, 116, {"O": "#e2574c"})
    s.rect(201, 86, 48, 1, "#e8f3ff", ROOM, True)
    s.lights += [(n, 225, 88, 58, "#cfe4ff", .7), (n, 172, 112, 46, "#7fe0a0", .28), (n, 225, 108, 26, "#8fe0a0", .4)]


def arcade(s):
    """Sala de juegos: una recreativa, dianas y la mesa de ping-pong."""
    n = "juegos"
    wall(s, n, "#4c4468", "#332e4a", "#7a6fa3", ["#6d5f7d", "#40384f"], lambda x, y: "#544b72" if (x * 3 + y * 5) % 23 == 0 else None)
    s.box(146, 97, 19, 38, "#c8453a", "#ee7f70"); s.box(148, 102, 15, 12, "#15171a")
    s.art(["...G....G...", "..GGGGGGGG..", ".GG.GGGG.GG.", "GGGGGGGGGGGG", "G.G......G.G"], 150, 105, {"G": "#8fe0a0"}, glow="G", line=None)
    s.rect(148, 98, 15, 2, "#f7dc94", ROOM, True); s.box(147, 116, 17, 3, "#8e2c24", "#e98a7c"); s.rect(151, 115, 1, 2, "#f6f0de", ROOM); s.put(158, 116, "#f2c14e", ROOM); s.put(160, 116, "#7fd8c5", ROOM)
    window(s, 226, 90, 22, 20, "#8d82b8", cols=2)
    c = Cel(17, 17)                                               # diana
    for j in range(15):
        for i in range(15):
            d = np.hypot(i - 7, j - 7)
            if d < 7.4:
                c.px(1 + i, 1 + j, "#e2574c" if d < 1.6 or 3.4 < d < 5.4 else "#f6f0de")
    c.outline(OUT); s.cel(c, 176, 90, ROOM)
    s.line(183, 98, 189, 93, "#f2c14e", 1, ROOM)
    s.box(178, 119, 58, 3, "#2f8576", "#57b3a2"); s.box(182, 122, 3, 14, "#d5dbdf"); s.box(229, 122, 3, 14, "#d5dbdf")
    s.box(206, 112, 1, 6, "#f6f0de"); s.art([".RR", "RRR", "W.."], 190, 115, {"R": "#e2574c", "W": "#e0bd8c"}); s.put(198, 113, "#ffffff", ROOM)
    s.box(240, 122, 9, 12, "#e9b93c", "#f7dc94"); s.rect(241, 126, 7, 4, "#b98a34", ROOM)
    for i, x in enumerate(range(144, 253, 9)):
        s.put(x, 86 + i % 2, ["#ff9fb2", "#8fe0ff", "#ffe08a"][i % 3], ROOM, True)
    s.lights += [(n, 156, 108, 34, "#8fe0a0", .5), (n, 200, 88, 62, "#e6c8ff", .62), (n, 238, 92, 40, "#ffd9a0", .4)]


def archive(s):
    """El archivo: huesos etiquetados, cajas y planos enrollados."""
    n = "archivo"
    wall(s, n, "#8a7f66", "#5f5442", "#b3a680", ["#8f7a58", "#5c4d36"], lambda x, y: "#827760" if y % 8 == 0 else None)
    window(s, 226, 89, 21, 15, "#d8cfb4", rows=1)
    s.box(145, 93, 70, 42, WOOD_D, WOOD_L)
    for r, y in enumerate((106, 120, 134)):
        s.box(147, y - 11, 66, 11, "#3f2a1b", line=None); s.rect(146, y, 68, 1, WOOD_L, ROOM)
    for x, y, w, col in ((148, 97, 13, "#c39a66"), (163, 99, 10, "#b58a55"), (197, 98, 14, "#c39a66"), (149, 111, 11, "#b58a55"), (186, 110, 12, "#c39a66"), (150, 125, 14, "#c39a66"), (199, 124, 12, "#b58a55")):
        h = (106 if y < 106 else 120 if y < 120 else 134) - y - 1
        s.box(x, y, w, h, col, "#e0bd8c"); s.rect(x + w // 2 - 2, y + h // 2, 4, 2, "#f6f0de", ROOM)
    s.art(["NN....NN", "NNNNNNNN", "NN....NN"], 178, 101, {"N": "#ece3cf"}); s.art([".NNN.", "NENNN", "NNNNN", ".N.N."], 170, 114, {"N": "#ece3cf", "E": "#1d1a15"})
    for t in np.arange(0, 3.4 * np.pi, .1):                        # amonita
        s.put(182 + .42 * t * np.cos(t), 128 + .42 * t * np.sin(t), "#d8b66c" if int(t * 2) % 3 else "#a0764a", ROOM)
    s.box(222, 118, 26, 17, "#7c8794", "#a9b3bd"); s.rect(223, 126, 24, 1, "#4c545c", ROOM); s.rect(233, 121, 4, 1, "#e9ecee", ROOM); s.rect(233, 129, 4, 1, "#e9ecee", ROOM)
    for i, h in enumerate((9, 12, 8)):
        s.box(226 + i * 6, 117 - h, 3, h, ["#f4efe2", "#cfe0ea", "#f0dcb0"][i])
    x, y = pendant(s, 219, 84, 3, "#4fb8a3", 11)
    s.lights += [(n, x, y, 58, "#ffd9a0", .95), (n, 164, 98, 40, "#ffcf8a", .45)]


def greenhouse(s):
    """El invernadero: helechos, una fuente y un banco."""
    n = "jardin"
    wall(s, n, "#a9c8b4", "#6f8f6a", "#e6f2e4", ["#8a7a58", "#5a4a34"], lambda x, y: "#e6f2e4" if x % 28 == 0 else "#9fbfab" if (x + y) % 13 == 0 else None)
    window(s, 147, 89, 40, 25, "#eef4e6", cols=2, rows=1)
    window(s, 197, 89, 50, 25, "#eef4e6", cols=2, rows=1)
    for x, z in ((149, 12), (166, 9), (236, 12), (247, 8)):
        leafy(s, x, 131, z)
    for x, w in ((143, 32), (230, 23)):
        s.box(x, 128, w, 7, "#c9784f", "#e39878")
    s.box(190, 123, 26, 2, WOOD, WOOD_L); s.box(190, 116, 26, 2, WOOD, WOOD_L); s.rect(193, 118, 1, 17, "#4a4f55", ROOM); s.rect(212, 118, 1, 17, "#4a4f55", ROOM)
    for x, length in ((158, 7), (178, 11), (222, 9), (240, 6)):     # enredaderas del techo
        for j in range(length):
            s.put(x + (j // 2) % 2, 85 + j, ["#4f8f55", "#7fbb70"][j % 2], ROOM); s.put(x + 1 - (j // 2) % 2 * 2, 85 + j, "#33663f", ROOM)
    for x, y in ((170, 121), (238, 119), (150, 118)):
        s.put(x, y, "#e98aa0", ROOM); s.put(x + 1, y, "#f7c6d0", ROOM)
    s.lights += [(n, 170, 90, 60, "#fff0c4", .6), (n, 226, 90, 60, "#fff0c4", .6)]


# ------------------------------------------------------------------ planta baja


def lobby(s, uncovered):
    """Vestibulo: recepcion y el esqueleto, que crece con cada tarea terminada."""
    n = "vestibulo"
    x0, y0, x1, y1 = ROOMS[n]
    wall(s, n, "#3f5a58", "#2c4140", "#5d7f7a", ["#cfcabb", "#8d897c"], None, 12)
    layers, y = strata("trex"), y0 + 12                            # mural con los estratos del proyecto
    total = sum(h for h, _ in layers)
    for i, (h, col) in enumerate(layers):
        edge = y + wave(300 + i, 40, 3) + wave(320 + i, 11, 1)
        for x in range(192, 364):
            for yy in range(max(y0 + 2, int(edge[x])), y1 - 12):
                s.put(x, yy, mix(col, "#33494a", .66 if yy > edge[x] + 1 else .42), ROOM)
        y += h / total * 44
    for yy in range(y0 + 2, y1 - 12):
        s.put(191, yy, "#5d7f7a", ROOM); s.put(364, yy, "#24393a", ROOM)
    with s.at(ROOMS[n]):
        s.art(LOGO, 153, 213, {"1": "#fdf6e2", "2": "#d9cdb0", "3": "#4fb8a3"}, glow="123", line=None)   # la marca, encendida
        s.box(150, 248, 36, 3, "#e2b57c", "#f4d3a2")                 # mostrador
        s.box(152, 251, 32, 18, "#8a5a38", "#b07a4c")
        for x in range(156, 184, 5):
            s.rect(x, 252, 1, 17, "#6f4629", ROOM)
        s.rect(152, 265, 32, 1, "#4fb8a3", ROOM, True)
        s.box(170, 238, 11, 8, "#2b3138", "#5b6067"); s.box(174, 246, 3, 1, "#5b6067", line=None)
        s.art([".G.", "GGG"], 155, 245, {"G": "#e9b93c"})
        leafy(s, 145, 262, 13)
        s.art(["PPPPPPP", "PPPPPPP", ".PPPPP.", ".PPPPP.", ".PPPPP."], 142, 264, {"P": "#d9d4c4"})
        s.box(192, 266, 170, 3, "#e3dfd2", "#ffffff", "#a39e90")     # peana
        bones = {m: {(x + BONE_DX, y + BONE_DY): c for (x, y), c in part.items()} for m, part in skeleton().items()}
        for x, y in ((240, 238), (285, 238), (326, 254)):           # soportes de museo
            s.rect(x, y, 2, 266 - y, "#9fb0b0", ROOM); s.rect(x - 2, 264, 6, 2, "#6f8285", ROOM)
        for m, part in bones.items():
            for (x, y), col in part.items():
                if m <= uncovered:
                    s.put(x, y, col, ROOM, col == "#4fb8a3")
                elif any((x + i, y + j) not in part for i, j in ((1, 0), (-1, 0), (0, 1), (0, -1))) and (x + y) % 2:
                    s.put(x, y, mix(s.c[y, x], "#f3e7c8", .62), ROOM)
            if m <= uncovered:                                      # sombra para separarlo del mural
                for x, y in part:
                    for i, j in ((0, 1), (1, 1)):
                        if (x + i, y + j) not in part and y + j < 266 and s.layer[y + j, x + i] == ROOM and not any((x + i, y + j) in p for p in bones.values()):
                            s.put(x + i, y + j, "#1c2a2a", ROOM)
        for x in (236, 266, 296, 326):                              # focos
            s.rect(x, 208, 7, 2, "#22282a", ROOM); s.rect(x + 1, 210, 5, 1, "#fff0c9", ROOM, True)
    s.lights += [(n, 168, 222, 46, "#ffe6b8", .9), (n, 239, 224, 48, "#ffe3b0", .7), (n, 269, 224, 50, "#ffe3b0", .62), (n, 299, 224, 50, "#ffe3b0", .56), (n, 329, 224, 50, "#ffe3b0", .52)]


def garage(s):
    """Garaje: la furgoneta main se lleva los cambios."""
    n = "garaje"
    wall(s, n, "#8f979b", "#6b747a", "#f2c14e", ["#a7a49b", "#6d6b64"], lambda x, y: "#868e93" if y % 9 == 0 or (x + (y // 9 % 2) * 11) % 22 == 0 else None, 14)
    with s.at(ROOMS[n]):
        s.rect(385, 269, 134, 1, "#7f7c74", ROOM)
        for x in range(385, 519):
            if (x // 5) % 2:
                s.put(x, 259, "#2b2c2f", ROOM)
        for y in range(213, 226):                                  # persiana recogida
            s.rect(470, y, 46, 1, "#c3cad0" if y % 3 else "#8b959c", ROOM)
        s.box(468, 211, 50, 2, "#5b656c", "#8b98a4")
        s.box(389, 222, 32, 2, "#5b656c", "#8b98a4"); s.box(389, 238, 32, 2, "#5b656c", "#8b98a4")    # estanteria
        for x in (389, 419):
            s.rect(x, 214, 2, 55, "#4d565c", ROOM)
        for x, y, w, h in ((393, 214, 11, 7), (406, 216, 9, 5), (394, 230, 9, 7), (405, 228, 12, 9), (393, 252, 15, 16), (410, 258, 13, 10), (412, 249, 10, 8)):
            s.box(x, y, w, h, "#c39a66", "#e0bd8c"); s.rect(x + w // 2 - 1, y, 2, h, "#e9d9b4", ROOM)
        for i in range(3):                                          # herramientas y rueda de repuesto
            s.rect(430 + i * 5, 226, 2, 8 + i * 2, ["#e2574c", "#e9b93c", "#5d8fb0"][i], ROOM)
        s.rect(427, 224, 18, 1, "#5b656c", ROOM)
        s.art([".KKKK.", "KKKKKK", "KKGGKK", "KKGGKK", "KKKKKK", ".KKKK."], 432, 243, {"K": "#26272b", "G": "#c3cad0"})
        for x in (408, 448, 492):
            s.rect(x, 208, 13, 1, "#fff6e0", ROOM, True)
    s.lights += [(n, 414, 214, 58, "#fff0d4", .85), (n, 454, 214, 58, "#fff0d4", .85), (n, 498, 214, 58, "#fff0d4", .9), (n, 512, 262, 22, "#ffe9ad", .5)]


def skull():
    """El craneo de la marca (public/trex.svg) a doble tamano con Scale2x: sin mezclar pixeles."""
    rows = """.......1111..................
.....1111111.................
..11111333111111111..........
.11111133311111111111111.....
21...1133311......1111111111.
21...111.111.....1111111...11
211.1111.1111...111..111..111
21...111.1111..11111111111111
21...111111111111111111111111
21112222222211111111111111111
2111........1111111111111111.
.11..........1.1.1.1.1.1.1.1.
.111.........1.1111111.1.1...
.11111111.....1111111.1.1.1..
.111111111111111111111111111.
.22211111111111111111111222..
....11111111111111122222.....
....222222222222222..........""".split("\n")
    a = np.array([[0 if c == "." else int(c) for c in r.ljust(29, ".")[:29]] for r in rows])
    p = np.pad(a, 1)
    out = np.zeros((a.shape[0] * 2, a.shape[1] * 2), int)
    for y in range(a.shape[0]):
        for x in range(a.shape[1]):
            e, b, d, f, h = p[y + 1, x + 1], p[y, x + 1], p[y + 1, x], p[y + 1, x + 2], p[y + 2, x + 1]
            q = [e] * 4
            if b != h and d != f:
                q = [d if d == b else e, f if b == f else e, d if d == h else e, f if h == f else e]
            out[2 * y:2 * y + 2, 2 * x:2 * x + 2] = [[q[0], q[1]], [q[2], q[3]]]
    return out


BONE_C, BONE_S, BONE_H = "#ece3cf", "#b3a78c", "#fdf8e8"


def skeleton():
    """Ocho piezas, una por tarea. Devuelve {numero: {(x, y): color}} en coordenadas del mundo."""
    parts = {n: {} for n in range(1, 9)}

    def dot(n, x, y, r=0, col=None):
        for j in range(-r, r + 1):
            for i in range(-r, r + 1):
                if i * i + j * j <= r * r + .5:
                    parts[n][(int(round(x + i)), int(round(y + j)))] = col or (BONE_S if j > 0 and j == r else BONE_C)

    def bone(n, x0, y0, x1, y1, r=1):
        k = int(max(abs(x1 - x0), abs(y1 - y0))) or 1
        for t in range(k + 1):
            dot(n, x0 + (x1 - x0) * t / k, y0 + (y1 - y0) * t / k, r)
        dot(n, x0, y0, r + 1)
        dot(n, x1, y1, r + 1)

    sk = skull()
    ox, oy = 346, 219
    for y, x in zip(*np.nonzero(sk)):
        parts[1][(ox + x, oy + y)] = {1: BONE_C, 2: BONE_S, 3: "#4fb8a3"}[sk[y, x]]
    # columna: de la nuca a la punta de la cola
    pts = [(349, 238), (340, 246), (326, 243), (312, 238), (298, 236), (284, 239), (270, 245), (256, 251), (242, 254), (233, 253)]
    path = []
    for i in range(len(pts) - 1):
        p0, p1, p2, p3 = pts[max(i - 1, 0)], pts[i], pts[i + 1], pts[min(i + 2, len(pts) - 1)]
        for t in np.arange(0, 1, .02):
            path.append([.5 * ((2 * p1[a]) + (p2[a] - p0[a]) * t + (2 * p0[a] - 5 * p1[a] + 4 * p2[a] - p3[a]) * t * t + (3 * p1[a] - p0[a] - 3 * p2[a] + p3[a]) * t ** 3) for a in (0, 1)])
    last = None
    for x, y in path:
        if last and np.hypot(x - last[0], y - last[1]) < 5:
            continue
        last = (x, y)
        n = 2 if x > 328 else 3 if x > 296 else 5 if x > 281 else 7 if x > 256 else 8
        dot(n, x, y, 1 if x < 262 else 2)
        if x > 246:
            for j in range(3, 6 if x > 280 else 5):
                parts[n][(int(x) - 1, int(y) - j)] = BONE_S
        if x < 282:
            parts[n][(int(x), int(y) + 3)] = BONE_S
    for i, x in enumerate(range(329, 298, -6)):           # costillas
        y0 = float(np.interp(-x, [-p[0] for p in pts], [p[1] for p in pts])) + 2
        size = [15, 18, 19, 17, 14, 10][i]
        for t in np.linspace(0, 1, 40):
            px, py = x + np.sin(t * np.pi) * 5 - t * 3, y0 + t * size
            parts[3][(int(round(px)), int(round(py)))] = BONE_C if t < .75 else BONE_S
            parts[3][(int(round(px)) + 1, int(round(py)))] = BONE_C
    bone(4, 336, 251, 341, 257, 0); bone(4, 341, 257, 347, 256, 0)  # bracito
    for d in (-1, 2):
        parts[4][(349, 256 + d)] = BONE_H
        parts[4][(350, 256 + d)] = BONE_H
    for t in np.linspace(0, 1, 16):                       # cadera
        dot(5, 280 + 14 * t, 243 + 2 * np.sin(t * np.pi), 2)
    dot(5, 286, 247, 3)
    bone(6, 287, 249, 298, 258, 2)                        # pata
    bone(6, 298, 258, 286, 266, 1)
    bone(6, 286, 266, 293, 271, 1)
    for d in (0, 3, 6):
        parts[6][(296 + d, 272)] = BONE_C
        parts[6][(297 + d, 273)] = BONE_H
    return parts



def van(s, x, y):
    """La furgoneta que lleva los cambios a main."""
    c = Cel(48, 28)
    for j in range(17):
        for i in range(27):
            c.px(2 + i, 4 + j, "#fbf8ee" if j == 0 else "#e6e2d4" if j < 12 else "#4fb8a3")
    for j in range(13):
        for i in range(12 + min(j, 3)):
            c.px(29 + i, 8 + j, "#4fb8a3" if j > 7 else "#e6e2d4")
    for j in range(5):
        for i in range(6 + min(j, 3)):
            c.px(32 + i, 10 + j, "#9fd0dc" if i + j > 4 else "#cfe9ee")
    c.px(43, 17, "#fff0b0", True); c.px(43, 18, "#fff0b0", True); c.px(2, 17, "#e0674f", True)
    for wx in (7, 32):
        c.art([".KKKK.", "KKKKKK", "KKGGKK", "KKGGKK", "KKKKKK", ".KKKK."], wx, 18, {"K": "#26272b", "G": "#c3cad0"})
    c.outline(OUT)
    s.cel(c, x, y - 24)
    write(s, x + 6, y - 17, "main", "#1f7a69")
