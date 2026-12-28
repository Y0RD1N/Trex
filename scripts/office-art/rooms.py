"""Salas comunes de la oficina. Cada funcion dibuja una sala sola, en su sitio de la escena, y deja sus lamparas en `s.lights`."""
import numpy as np

from bodies import WOOD, WOOD_D, WOOD_L
from canvas import NEAR, OUT, ROOM, SKY, Cel, mix, strata, wave
from font import write

# sala: recuadro (x0, y0, x1, y1)
A = (141, 84, 254, 138)
ROOMS = {"servidores": A, "juegos": A, "archivo": A, "jardin": A, "hueco": (359, 84, 385, 146), "hueco-bajo": (359, 208, 385, 272), "vestibulo": (141, 208, 367, 272)}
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


def slab(s, x0, x1, y):
    """Forjado con el tubo de cristal por dentro; se repite cada 22 pixeles."""
    for x in range(x0, x1):
        ring = (x - x0) % 22 < 2
        for j, col in enumerate(["#e3dfd2", "#a39e90", "#79b8ac", "#24403f", "#2f524f", "#24403f", "#4f857c", "#77736a"]):
            s.put(x, y + j, "#d9d4c4" if ring and 1 < j < 7 else col, NEAR, 1 < j < 7 and not ring)


# ------------------------------------------------------------------ el ascensor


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


# ------------------------------------------------------------------ sotano y salas de recreo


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
    s.rect(201, 84, 48, 1, "#e8f3ff", ROOM, True)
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
    s.box(206, 114, 1, 4, "#f6f0de"); s.art([".RR", "RRR", "W.."], 190, 115, {"R": "#e2574c", "W": "#e0bd8c"}); s.put(197, 117, "#ffffff", ROOM); s.put(198, 117, "#ffffff", ROOM)
    s.box(240, 122, 9, 12, "#e9b93c", "#f7dc94"); s.rect(241, 126, 7, 4, "#b98a34", ROOM)
    for i in range(113):                                         # guirnalda
        y = 86 + round(2.4 * (1 - (i % 18.8 / 9.4 - 1) ** 2))
        s.put(141 + i, y, "#2a2338", ROOM)
        if i % 9 == 4:
            for j in (1, 2):
                s.put(141 + i, y + j, ["#ff9fb2", "#8fe0ff", "#ffe08a"][i // 9 % 3], ROOM, True)
    s.lights += [(n, 156, 108, 34, "#8fe0a0", .5), (n, 200, 88, 62, "#e6c8ff", .62), (n, 238, 92, 40, "#ffd9a0", .4)]


def archive(s):
    """El archivo: huesos etiquetados, cajas y planos enrollados."""
    n = "archivo"
    wall(s, n, "#8a7f66", "#5f5442", "#b3a680", ["#8f7a58", "#5c4d36"], lambda x, y: "#827760" if y % 8 == 0 else None)
    x, y = 227, 88                                                # el plano del campus en la pared
    s.box(x, y, 23, 17, "#cfe0ea", "#ffffff", "#7a6a50"); s.rect(x + 2, y + 13, 19, 1, "#4d93dc", ROOM)
    for a, w, h in ((3, 5, 8), (11, 6, 11), (17, 3, 7)):
        s.rect(x + a, y + 13 - h, w, 1, "#4d93dc", ROOM); s.rect(x + a, y + 13 - h // 2, w, 1, "#4d93dc", ROOM)
        s.rect(x + a, y + 13 - h, 1, h, "#4d93dc", ROOM); s.rect(x + a + w - 1, y + 13 - h, 1, h, "#4d93dc", ROOM)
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
        s.box(144, 248, 36, 3, "#e2b57c", "#f4d3a2")                 # mostrador
        s.box(146, 251, 32, 18, "#8a5a38", "#b07a4c")
        for x in range(150, 178, 5):
            s.rect(x, 252, 1, 17, "#6f4629", ROOM)
        s.rect(146, 265, 32, 1, "#4fb8a3", ROOM, True)
        s.box(164, 238, 11, 8, "#2b3138", "#5b6067"); s.box(168, 246, 3, 1, "#5b6067", line=None)
        s.art([".G.", "GGG"], 149, 245, {"G": "#e9b93c"})
        leafy(s, 188, 262, 8)
        s.art(["PPPPPPP", "PPPPPPP", ".PPPPP.", ".PPPPP.", ".PPPPP."], 185, 264, {"P": "#d9d4c4"})
        s.box(192, 266, 170, 3, "#e3dfd2", "#ffffff", "#a39e90")     # peana
        bones = {m: {(x + BONE_DX, y + BONE_DY): c for (x, y), c in part.items()} for m, part in skeleton().items()}
        for x, y in ((240, 238), (285, 238), (330, 244)):           # soportes de museo, hasta el hueso que sujetan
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
    s.cel(c, x, y - 24, ROOM)
    write(s, x + 6, y - 17, "main", "#1f7a69")
