"""Oficinas de Trex: un estilo por proyecto, varios despachos distintos por asistente y cuartitos sueltos.

Cada pieza se dibuja un poco mas ancha de lo necesario: la app recorta lo que sobra para que la planta encaje.
Los anchos minimos estan tambien en `src/office/rooms.ts` y una prueba comprueba que coinciden.
"""
import numpy as np

import nooks
from bodies import WOOD, WOOD_D, WOOD_L
from canvas import ROOM
from font import write
from furniture import (boards, boxes, brick, bulbs, cactus, copier, deco, diamonds, dots, frame, kanban, mix, pane, pot, puff, shelf, slats, spot_claude,
                       spot_codex, spot_trex, stripes, strip, tiles)
from nooks import DECK, LOG, SAWDUST, TATAMI, petals, plaid, scales, stars

OFFICE, OFFICE_EXTRA, EXTRA = 78, 12, 14
SEAT = {"claude": 7, "codex": 4, "trex": 4, "agy": -5}            # esquina de la celda del dinosaurio (60 px)
LOOKS = {"claude": 4, "codex": 3, "trex": 3, "agy": 3}


def theme(walls, frame, lamp, seat, desks, accent, wall, first):
    return dict(walls=walls, frame=frame, lamp=lamp, seat=seat, desks=dict(zip(("claude", "codex", "trex"), desks)), accent=accent, wall=wall, first=dict(zip(LOOKS, first)))


leaves = lambda col: lambda x, y: col if (x * 5 + y * 3) % 17 < 2 else None
diagonal = lambda col, n=12, w=3: lambda x, y: col if (x - y) % n < w else None
waves = lambda col: lambda x, y: col if (y + int(2 * np.sin(x / 3.2))) % 9 == 0 else None

# walls: papel de Claude, de Codex, de Trex, de Antigravity y de lo comun (arriba, zocalo, moldura, suelo, dibujo y alto del zocalo)
OAK, STONE, TILE, SAND, METAL = ["#a06c42", "#6f4629"], ["#8a7f76", "#5f5650"], ["#e6dcc3", "#4a2f35"], ["#e2c48f", "#a8844f"], ["#7d8b98", "#4a5560"]
THEMES = {
    "ladrillo": theme([("#7f978a", "#4f6159", "#a9bab0", OAK, brick("#718a7d")), ("#3d5a5c", "#2b4143", "#6d9a98", METAL, slats("#365153", 5)), ("#b7754f", "#6f4630", "#dca27c", OAK, brick("#a86845")),
                       ("#a9c4a6", "#7f9f7c", "#dcebd2", ["#c9a878", "#8a6b48"], leaves("#93b590")), ("#c9d8cf", "#8fa79b", "#eef4ea", STONE, stripes("#c0d0c6", 5))],
                      WOOD_L, "#e2574c", ("#c98f3a", "#e9b95e", "alta"), ("roble", "metal", "roble"), "#e0674f", "#4fb8a3", (0, 0, 1, 0)),
    "madera": theme([("#4c6b52", "#3b2922", "#c9a227", ["#7a4a30", "#4a2b1c"], deco("#577a5e"), 14), ("#2f4a66", "#22303f", "#c9a227", ["#6d7b88", "#3b4754"], diamonds("#37557a", 14)),
                     ("#6b2f35", "#3b2922", "#c9a227", ["#5b4033", "#3b2922"], stripes("#74363c", 4), 15), ("#57496b", "#33283f", "#c9a227", ["#6b4a38", "#432a1e"], deco("#64557a"), 14),
                     ("#8a7452", "#4a3426", "#c9a227", ["#7a4a30", "#4a2b1c"], diamonds("#96805d", 14), 15)],
                    "#c9a227", "#2f8576", ("#8c3b2a", "#c96a4a", "orejero"), ("oscura",) * 3, "#c9a227", "#c9a227", (1, 1, 0, 1)),
    "vineta": theme([("#6fb7bd", "#3f7f86", "#ffffff", ["#f0c8a0", "#b98a68"], diagonal("#80c5ca")), ("#8f7fc4", "#5d4f94", "#ffd3de", ["#f0c8a0", "#b98a68"], dots("#a497d6", 5)),
                     ("#f2c56b", "#d08a3c", "#fff3c4", ["#f0c8a0", "#b98a68"], dots("#f8d78e", 5)), ("#f3a9bb", "#cf7790", "#ffffff", ["#f0c8a0", "#b98a68"], diagonal("#f8bccb", 10, 4)),
                     ("#a9d6b4", "#6da77f", "#ffffff", ["#f0c8a0", "#b98a68"], dots("#bfe3c8", 6))],
                    "#ffffff", "#e2574c", ("#e98aa0", "#fbd3dd", "pelota"), ("caballetes", "puerta", "puerta"), "#ffe08a", "#e98aa0", (2, 2, 2, 2)),
    "costa": theme([("#e6ece0", "#4fa9a6", "#ffffff", SAND, boards("#d2dcd0", 7), 16), ("#5c9db8", "#e9e2cc", "#ffffff", SAND, waves("#6fb0ca"), 14), ("#ee9f80", "#c9694f", "#ffe9d2", SAND, stripes("#f4b094", 6)),
                    ("#8fd0c8", "#e9e2cc", "#ffffff", SAND, waves("#a4ddd5"), 14), ("#f0dcae", "#4fa9a6", "#ffffff", SAND, boards("#e2cb98", 7), 14)],
                   "#ffffff", "#f2c14e", ("#3f9fa6", "#8fd8d6", "madera"), ("tronco", "caballetes", "tronco"), "#f2c14e", "#f4efe2", (3, 1, 2, 0)),
    "metro": theme([("#ebe5d3", "#e0a526", "#26282c", ["#6b6e73", "#43464b"], tiles("#d7d0bb", 7), 13), ("#3b4149", "#24282d", "#e0a526", ["#6b6e73", "#43464b"], tiles("#454c55", 7), 13),
                    ("#b3453d", "#26282c", "#ebe5d3", ["#6b6e73", "#43464b"], tiles("#a03b34", 7), 13), ("#5f8a78", "#26282c", "#ebe5d3", ["#6b6e73", "#43464b"], tiles("#547c6b", 7), 13),
                    ("#d3ccb7", "#4d6c8f", "#26282c", ["#6b6e73", "#43464b"], tiles("#c2bba5", 7), 13)],
                   "#26282c", "#e0a526", ("#3a3f47", "#7b828c", "alta"), ("metal", "metal", "oscura"), "#e0a526", "#e0a526", (0, 2, 1, 2)),
    "nieve": theme([("#b5794a", "#7d4e30", "#e9c79a", LOG, boards("#9c6540", 8), 14), ("#7fa6c2", "#5b3f2e", "#eaf3f7", LOG, dots("#a9c8da", 8), 14), ("#a8463f", "#5b3a2a", "#f0d9b8", LOG, plaid("#7f2f2b", "#963d37"), 14),
                    ("#dfe9ee", "#8fb0c4", "#ffffff", LOG, diamonds("#c6d9e3", 12), 14), ("#c99a68", "#7d4e30", "#f0d9b8", LOG, boards("#b78856", 8), 14)],
                   "#f4f8fa", "#3f6f8f", ("#3f6f8f", "#7fb0cc", "orejero"), ("tronco", "roble", "roble"), "#d9534a", "#7d4e30", (1, 2, 2, 2)),
    "espacio": theme([("#dfe5ec", "#7f92ac", "#5fd0e0", DECK, tiles("#cdd5df", 12), 13), ("#232b4a", "#161c33", "#5fd0e0", DECK, stars("#8fa6e0", "#5f74b0"), 12), ("#c7ccd6", "#e2733c", "#ffffff", DECK, tiles("#b6bdc9", 12), 13),
                      ("#4a3f78", "#2c2650", "#b9a5ff", DECK, stars("#8f7fd0", "#6b5ea8"), 13), ("#dfe5ec", "#7f92ac", "#5fd0e0", DECK, tiles("#cdd5df", 12), 13)],
                     "#5b6a80", "#5fd0e0", ("#e2733c", "#f7a87a", "alta"), ("metal",) * 3, "#5fd0e0", "#aeb9c8", (3, 0, 1, 1)),
    "circo": theme([("#f3e6c8", "#c8343c", "#f2c14e", SAWDUST, stripes("#d9484a", 6), 13), ("#2f4fa0", "#1f3470", "#f2c14e", SAWDUST, stars("#f2d27a", "#8fa6e0"), 13), ("#f2c14e", "#c8343c", "#fff3d4", SAWDUST, stripes("#e9ae33", 6), 13),
                    ("#2f8f8a", "#1d5c5a", "#f2c14e", SAWDUST, dots("#5fb8b0", 8), 13), ("#f6ecd4", "#2f4fa0", "#f2c14e", SAWDUST, stripes("#e9d8b4", 8), 13)],
                   "#c8343c", "#f2c14e", ("#2f8f8a", "#7fd0c8", "pelota"), ("roble", "caballetes", "roble"), "#f2c14e", "#c8343c", (2, 1, 0, 2)),
    "papel": theme([("#efe6cc", "#2e2a28", "#2e2a28", TATAMI, tiles("#cdbf98", 11), 11), ("#2f3f5c", "#1d2638", "#d9c7a0", TATAMI, scales("#43567a"), 13), ("#a9b48a", "#5c6844", "#efe6cc", TATAMI, slats("#98a478", 4), 13),
                    ("#e8b9b0", "#8c4a48", "#fff3ea", TATAMI, petals("#fbe3dc"), 13), ("#e6d9b8", "#4a3b30", "#2e2a28", TATAMI, slats("#d8c9a2", 6), 13)],
                   "#2e2a28", "#d9483c", ("#5c6844", "#8f9c6c", "madera"), ("tronco", "oscura", "oscura"), "#d9483c", "#3a302a", (0, 2, 2, 2)),
    "general": theme([("#d9b67a", "#a5764a", "#f3dcae", ["#a39a86", "#6d6656"], boards("#cfaa6c", 9), 16), ("#8fa7a0", "#5f7770", "#c9dbd2", ["#a39a86", "#6d6656"], boards("#859d96", 9), 16),
                      ("#d9b67a", "#a5764a", "#f3dcae", ["#a39a86", "#6d6656"], boards("#cfaa6c", 9), 16), ("#b7c79c", "#7f9468", "#e8f0d8", ["#a39a86", "#6d6656"], boards("#abbb90", 9), 16),
                      ("#cbbf9f", "#94815c", "#efe5c9", ["#a39a86", "#6d6656"], boards("#c0b393", 9), 16)],
                     "#f6ead0", "#4fb8a3", ("#a8794a", "#d8ac74", "madera"), ("tronco",) * 3, "#4fb8a3", "#e9b469", (1, 0, 2, 1)),
}
ORDER = {"claude": 0, "codex": 1, "trex": 2, "agy": 3}


def office(r, who, look, name):
    """Despacho numero `look` de un asistente, con el estilo `name`."""
    t = THEMES[name]
    # Cada variante estrena papel: dos companeros de planta nunca comparten pared y muebles.
    paper = t["walls"][(ORDER[who] + look * 2) % 5]
    with r.draw() as s:
        r.paint(*paper)
        DRAW[who][(t["first"][who] + look) % LOOKS[who]](r, s, t)


# ------------------------------------------------------------------ Claude


def seat_claude(r, s, t):
    tone, lit, kind = t["seat"]
    spot_claude(s, SEAT["claude"], r.floor, t["desks"]["claude"], kind, (tone, lit), 36)
    r.light(60, r.floor - 26, 26, "#ffb98a", .35)


def claude_books(r, s, t):
    pane(s, 45, 5, 26, 14, t["frame"], cols=2)
    shelf(s, 4, 17, 25, 3); shelf(s, 4, 30, 20, 8)
    seat_claude(r, s, t)
    for x in range(9, 49):
        s.put(x, r.floor, "#c9a227" if (x // 3) % 4 == 0 else "#8c3b2a", ROOM)
    r.lamp(36, 3, t["lamp"], 9)


def claude_library(r, s, t):
    pane(s, 46, 5, 25, 11, t["frame"], cols=3)
    s.box(2, 7, 17, r.floor - 7, WOOD_D, WOOD_L)
    for i, y in enumerate(range(18, r.floor, 11)):
        s.box(4, y - 9, 13, 9, "#2e1f15", line=None); shelf(s, 4, y, 13, 30 + i)
    frame(s, 24, 12, "volcan")
    seat_claude(r, s, t)
    r.lamp(34, 2, t["lamp"], 13)


def claude_pages(r, s, t):
    frame(s, 4, 5, "hojas"); pane(s, 48, 5, 22, 10, t["frame"], rows=1)
    seat_claude(r, s, t)
    y = r.floor - 19
    s.box(43, y, 5, 5, "#ffcf5c", "#ffe8a6"); s.rect(43, y - 4, 1, 4, "#e2574c", ROOM); s.rect(45, y - 5, 1, 5, "#4d93dc", ROOM); s.rect(47, y - 3, 1, 3, "#4f8f55", ROOM)
    r.lamp(40, 3, t["lamp"], 9)


def claude_map(r, s, t):
    """El mapa con las chinchetas de cada sitio visitado."""
    s.box(3, 6, 32, 20, "#bfe0e4", "#e6f4f2", "#5b4733")
    land = ["...ggg.....gggggg....", "..ggggg...gggggggg...", "...gggg....gggggg.g..", "....gg.....ggg.gg....", ".....gg.....gg....g..", ".....ggg....ggg..ggg.", "......gg.....g....gg.", "......g.............."]
    s.art(land, 8, 11, {"g": "#8fb87a"}, line=None)
    for x, y in ((12, 13), (21, 14), (27, 18), (15, 17)):
        s.put(x, y, "#e2574c", ROOM); s.put(x, y - 1, "#ff9a86", ROOM)
    pane(s, 51, 5, 21, 10, t["frame"])
    pot(s, 3, r.floor, 7, t["accent"], 7)
    seat_claude(r, s, t)
    r.lamp(42, 2, t["lamp"], 9, 50)


# ------------------------------------------------------------------ Codex


def seat_codex(r, s, t):
    spot_codex(s, SEAT["codex"], r.floor, t["desks"]["codex"], 38, t["accent"])
    r.light(60, r.floor - 27, 28, "#8fc0ff", .5)


def codex_servers(r, s, t):
    pane(s, 24, 5, 36, 9, t["frame"], cols=3)
    s.box(3, 12, 12, r.floor - 12, "#1d2732", "#3a4b5c")
    for y in range(14, r.floor - 5, 5):
        s.rect(4, y, 10, 3, "#2c3a48", ROOM)
    frame(s, 67, 4, "neon")
    seat_codex(r, s, t)
    strip(r, 18, 52, "#cfe4ff")


def codex_trophies(r, s, t):
    frame(s, 2, 8, "grafica"); pane(s, 37, 5, 12, 16, t["frame"], arch=True)
    frame(s, 54, 5, "medallas")
    seat_codex(r, s, t)
    r.lamp(29, 2, t["accent"], 9); r.light(66, 6, 34, "#ffd9a0", .6)


def codex_poster(r, s, t):
    frame(s, 3, 6, "comic"); pane(s, 42, 5, 28, 10, t["frame"], cols=2)
    seat_codex(r, s, t)
    r.lamp(30, 3, t["lamp"], 11)


# ------------------------------------------------------------------ Trex


def seat_trex(r, s, t):
    spot_trex(s, SEAT["trex"], r.floor, t["desks"]["trex"], 32)
    r.light(62, r.floor - 28, 26, "#7fe6cf", .35)


def trex_safe(r, s, t):
    f = r.floor
    pane(s, 7, 5, 18, 19, t["frame"], cols=2, arch=True)
    frame(s, 29, 11, "calendario")
    s.box(3, f - 19, 14, 19, "#5d6a72", "#8b98a4")
    s.art([".YYY.", "Y...Y", "Y.Y.Y", "Y...Y", ".YYY."], 7, f - 13, {"Y": "#e9b93c"}, line=None); s.rect(5, f - 2, 10, 1, "#39434a", ROOM)
    shelf(s, 54, 11, 22, 0, "carpetas")
    seat_trex(r, s, t)
    r.lamp(47, 1, t["lamp"], 9, 60)


def trex_tools(r, s, t):
    f = r.floor
    s.box(3, 7, 34, 17, "#b98a58", "#d3a876")
    for y in range(9, 23, 3):
        for x in range(5, 36, 3):
            s.put(x, y, "#8f6538", ROOM)
    s.art(["S.S", "SSS", ".S.", ".S.", ".S.", ".S.", "SSS", "S.S"], 6, 10, {"S": "#d5dbdf"})
    s.art(["KKKKK", "KKKKK", "..R..", "..R..", "..R..", "..R..", "..R.."], 12, 11, {"K": "#6b747b", "R": "#c96a4a"})
    s.art([".Y.", ".Y.", ".Y.", ".S.", ".S.", ".S."], 21, 11, {"Y": "#e9b93c", "S": "#d5dbdf"})
    s.art(["GGGGGG", "G....G", ".G..G.", "..GG.."], 27, 11, {"G": "#4fb8a3"})
    s.box(3, f - 15, 17, 14, "#c8453a", "#ee7f70")
    for y in (f - 12, f - 8, f - 4):
        s.rect(4, y, 15, 1, "#8e2c24", ROOM); s.rect(10, y - 1, 3, 1, "#f6d3cc", ROOM)
    s.box(5, f - 19, 6, 3, "#e9b93c", "#f7dc94"); s.box(14, f - 21, 3, 5, "#5d8fb0", "#9cc6df")
    pane(s, 52, 4, 22, 8, t["frame"], cols=2)
    seat_trex(r, s, t)
    r.lamp(44, 1, t["lamp"], 9, 56)


def trex_workshop(r, s, t):
    """La escoba, el cubo y un PC abierto: lo mismo limpia que arregla."""
    f = r.floor
    pane(s, 4, 6, 22, 14, t["frame"], cols=2); frame(s, 30, 7, "fosil")
    s.rect(6, f - 25, 1, 18, WOOD_L, ROOM); s.rect(7, f - 25, 1, 18, WOOD_D, ROOM); s.rect(4, f - 7, 6, 1, "#8c3b2a", ROOM)      # escoba
    s.art([".YYYY.", "YYYYYY", "YyYyYy", "YyYyYy"], 4, f - 5, {"Y": "#e2b354", "y": "#b98a34"})
    for i, v in ((0, 9), (1, 10), (2, 11), (3, 11), (4, 11), (5, 11), (6, 10), (7, 9)):                      # y cubo, con su asa
        s.put(14 + i, f - v, "#39434a", ROOM)
    s.art(["BBBBBBBB", "bBBBBBBb", ".BBBBBB.", ".BBBBBB.", ".BBBBBB.", "..BBBB.."], 14, f - 7, {"B": "#d5dbdf", "b": "#8b98a4"})
    seat_trex(r, s, t)
    r.lamp(60, 1, t["lamp"], 13, 60)


# ------------------------------------------------------------------ Antigravity: la mesa flota y se pinta encima


def agy_garden(r, s, t):
    pane(s, 5, 6, 20, 20, t["frame"], round_=True)
    for x, n in ((34, 7), (48, 10), (69, 5)):
        for i in range(5):                                       # maceta colgada de sus dos cuerdas
            s.put(x - 3 + i * .9, 6 - i * 1.4, "#5b4733", ROOM); s.put(x + 4 - i * .9, 6 - i * 1.4, "#5b4733", ROOM)
        s.box(x - 3, 8, 8, 4, "#c9784f", "#e39878")
        for i in range(8):
            s.put(x - 3 + i, 7 - (i * 5 % 3) // 2, "#7fbb70" if i % 2 else "#4f8f55", ROOM)
        for j in range(n):
            s.put(x - 2 + (j // 2) % 2, 13 + j, "#4f8f55", ROOM); s.put(x + 1 - (j // 2) % 2, 13 + j * .8, "#7fbb70", ROOM); s.put(x + 4, 13 + j * .6, "#4f8f55", ROOM)
    pot(s, 8, r.floor, 9, "#f6f7ee", 8)
    r.light(48, 10, 54, "#fff0c4", .85); r.light(14, 14, 28, "#fff6d8", .4)


def agy_planets(r, s, t):
    """La butaca esta en el techo y los planetas, en su sitio."""
    s.box(6, 2, 20, 5, "#e7b94e", "#f4d583"); s.box(6, 6, 4, 5, "#d6a63a"); s.box(22, 6, 4, 5, "#d6a63a"); s.box(10, 7, 12, 7, "#d6a63a", "#e7b94e")
    s.rect(32, 1, 24, 1, "#8c9a90", ROOM)
    for x, y, n, col in ((35, 9, 3, "#e0674f"), (44, 6, 2, "#e7b94e"), (53, 11, 3, "#4d93dc")):
        s.line(x, 1, x, y - n, "#8c9a90", 1, ROOM)
        for j in range(-n - 1, n + 2):
            for i in range(-n - 1, n + 2):
                d = i * i + j * j
                if d <= n * n + .6:
                    s.put(x + i, y + j, mix(col, "#ffffff", .3) if i + j < -1 else col, ROOM)
                elif d <= (n + 1) ** 2:
                    s.put(x + i, y + j, "#3b4a42", ROOM)
    pane(s, 61, 6, 14, 14, t["frame"], round_=True)
    for x, y, col, lit in ((4, 7, "#2ba67b", "#7fd0aa"), (17, 7, "#e7b94e", "#f7dc94"), (10, 13, "#e0674f", "#f29a86")):
        s.box(x, r.floor - y, 13, 6, col, lit)
    r.light(36, 6, 58, "#fff3d8", .8); r.light(66, 12, 30, "#fff0c4", .4)


def agy_lanterns(r, s, t):
    """Farolillos de papel a distintas alturas."""
    pane(s, 4, 6, 25, 15, t["frame"], cols=3)
    for x, n, col in ((37, 3, "#ffd98a"), (48, 8, "#ffb09a"), (60, 2, "#c9ecd8"), (71, 7, "#ffd98a")):
        s.line(x, 0, x, n, "#5b4f45", 1, ROOM)
        s.art([".LLLL.", "LLLLLL", "lLLLLl", "LLLLLL", ".LLLL."], x - 3, n, {"L": col, "l": mix(col, "#c98f3a", .3)}, glow="Ll")
        r.light(x, n + 4, 34, col, .5)
    s.box(3, r.floor - 7, 22, 6, "#8c3b2a", "#c96a4a"); s.box(6, r.floor - 12, 14, 5, "#e9dcc0", "#ffffff")
    pot(s, 68, r.floor, 8, "#e9b93c", 7)


DRAW = {"claude": [claude_books, claude_library, claude_pages, claude_map], "codex": [codex_servers, codex_trophies, codex_poster],
        "trex": [trex_safe, trex_tools, trex_workshop], "agy": [agy_garden, agy_planets, agy_lanterns]}


# ------------------------------------------------------------------ despacho libre y sala de reuniones


def free(r, name):
    """Por estrenar: el cartel, la mesa embalada y una caja con la planta de bienvenida."""
    t, f = THEMES[name], r.floor
    with r.draw() as s:
        r.paint(*t["walls"][4])
        s.box(4, 9, 17, 13, "#e9b93c", "#f7dc94"); s.rect(12, 12, 1, 7, "#3a2808", ROOM); s.rect(9, 15, 7, 1, "#3a2808", ROOM)
        pane(s, 35, 7, 20, 13, t["frame"], cols=2)
        s.box(26, f - 15, 29, 3, "#d3b27f", "#ecd3a6"); s.box(28, f - 12, 3, 12, "#a5814f"); s.box(50, f - 12, 3, 12, "#a5814f")
        s.box(36, f - 26, 12, 10, "#c39a66", "#e0bd8c"); s.rect(41, f - 26, 2, 10, "#e9d9b4", ROOM)
        pot(s, 38, f - 27, 5, "#c39a66", 6, 1.0)
        boxes(s, 3, f, ((0, 0, 15, 12), (3, 13, 10, 8)))
        r.lamp(28, 2, t["lamp"], 9, 56, power=.8)


def meeting(r, name):
    """Para los chats de dos: mesa larga y el plan en la pantalla."""
    t, f = THEMES[name], r.floor
    with r.draw() as s:
        r.paint(*t["walls"][4])
        pane(s, 5, 5, 26, 20, t["frame"], cols=2); pane(s, 82, 5, 26, 20, t["frame"], cols=2)
        s.box(39, 4, 34, 22, "#23282c", "#4d565c"); s.rect(41, 6, 30, 18, "#13222b", ROOM)
        for x in (17, 86):
            s.box(x, f - 13, 10, 2, t["accent"], "#ffffff"); s.box(x + 4, f - 11, 1, 10, "#3b3a40", line=None); s.rect(x + 1, f - 1, 8, 1, "#3b3a40", ROOM)
        s.box(32, f - 15, 48, 3, "#b98250", "#e2b57c"); s.box(37, f - 12, 3, 12, WOOD_D); s.box(72, f - 12, 3, 12, WOOD_D)
        s.rect(44, f - 17, 7, 2, "#ffffff", ROOM); s.art(["SSSS", "SLLS", "SSSS"], 54, f - 18, {"S": "#5b656c", "L": "#7fd8c5"}); s.art(["WW", "WW"], 64, f - 17, {"W": "#e2574c"}, line=None)
        strip(r, 34, 46, "#fff0c9", 62, .85)
        r.light(16, 10, 40, "#ffe0ad", .5); r.light(96, 10, 40, "#ffe0ad", .5)


# ------------------------------------------------------------------ cuartitos de ladrillo


def nursery(r):
    """La guarderia: un altillo a la medida de las crias."""
    f = r.floor
    with r.draw() as s:
        r.paint("#e9cf8f", "#c98f5a", "#f7e6bd", ["#7fae74", "#4f7a48"], dots("#f3dfae", 7), 8)
        s.box(12, f - 25, 48, 3, "#4fb8a3", "#8fdccb")            # el altillo llega hasta la pared, mida lo que mida el cuarto
        for i in range(13, 58, 5):
            s.rect(i, f - 32, 1, 7, "#f6f0de", ROOM)
        s.rect(12, f - 33, 48, 1, "#f6f0de", ROOM)
        s.art(["..WWWW..", ".WWWWWW.", ".WWwWWW.", "WWWWWWwW", "WWWWWWWW", "WwWWWWWW"], 24, f - 36, {"W": "#fbf6e6", "w": "#c9b98f"}); s.box(20, f - 30, 16, 4, "#a8794a", "#d8ac74", "#7d5a3a")      # el huevo, en su nido
        for i in range(12):
            s.rect(1 + i, f - 4 - i * 2, 3, 3, "#e2574c", ROOM); s.put(1 + i, f - 5 - i * 2, "#ff9a86", ROOM)
        for x, y, col in ((26, 4, "#e2574c"), (31, 4, "#4d93dc"), (28, 8, "#f2c14e")):
            s.box(x, f - y, 4, 4, col, mix(col, "#ffffff", .4))
        bulbs(s, 0, 58, 2, ("#ff9fb2", "#8fe0ff", "#ffe08a"))
        s.box(36, f - 12, 7, 12, "#6f62a8", "#978bd0"); s.rect(38, f - 9, 3, 2, "#ffe08a", ROOM, True)
        r.light(22, 6, 40, "#ffe6b0", .9); r.light(28, 36, 30, "#ffe6b0", .7)


def tank(r):
    """La pecera: para hablar un momento de pie."""
    with r.draw() as s:
        r.paint("#c9d8cf", "#8fa79b", "#eef4ea", STONE, stripes("#c0d0c6", 5))
        pane(s, 45, 6, 19, 22, "#5b4733", cols=2)
        s.box(6, 5, 34, 22, "#23282c", "#4d565c"); s.rect(8, 7, 30, 18, "#13222b", ROOM)
        for i, (x, y, col) in enumerate(((11, 15, "#7fd8c5"), (19, 10, "#f2c14e"), (19, 20, "#78aef0"), (27, 15, "#e39878"))):
            s.rect(x, y, 4, 3, col, ROOM, True); s.rect(x + 5, y + 1, 2, 1, "#5d7683", ROOM)
        s.box(18, 34, 34, 3, "#b98250", "#e2b57c"); s.box(33, 37, 4, 13, WOOD_D); s.box(27, 50, 16, 2, WOOD_D)
        s.rect(22, 32, 7, 2, "#ffffff", ROOM); s.art(["WW", "WW"], 44, 32, {"W": "#e2574c"}, line=None)
        for x in (4, 57):
            s.box(x, 38, 9, 2, "#2f8576", "#57b3a2"); s.box(x + 4, 40, 1, 12, "#3b3a40", line=None)
        strip(r, 6, 58, "#fff0c9", 48)


def board(r):
    with r.draw() as s:
        r.paint("#c96a4a", "#8c4630", "#e9a07f", OAK, brick("#b65c3e"))
        kanban(s, 5, 11, 30)
        cactus(s, 4, r.floor); s.box(16, 41, 19, 2, "#b98250", "#dba970"); s.box(18, 43, 2, 9, WOOD_D); s.box(31, 43, 2, 9, WOOD_D)
        s.rect(18, 40, 6, 1, "#fff3c4", ROOM); s.art([".R", "RR"], 29, 38, {"R": "#4d93dc"}, line=None)
        r.lamp(20, 0, "#f2c14e", 11, 44)


def seedlings(r):
    """Semillero: baldas con macetas y la regadera."""
    f = r.floor
    with r.draw() as s:
        r.paint("#dfe8d2", "#7f9f7c", "#ffffff", OAK, tiles("#cddabf", 6), 10)
        for y in (17, 31):
            s.rect(3, y, 32, 1, WOOD_L, ROOM); s.rect(3, y + 1, 32, 1, WOOD_D, ROOM)
            for i, x in enumerate(range(4, 32, 8)):
                pot(s, x, y, 5 + (i * 3 + y) % 4, ["#c9784f", "#4fb8a3", "#e9b93c", "#e98aa0"][(i + y) % 4], 6, 1.1)
        s.rect(4, 2, 30, 1, "#ffd9f0", ROOM, True)
        s.box(3, f - 9, 22, 2, WOOD, WOOD_L); s.rect(5, f - 7, 2, 7, WOOD_D, ROOM); s.rect(21, f - 7, 2, 7, WOOD_D, ROOM)
        s.art(["..BBBB....", ".B....B..b", "BBBBBBB.b.", "BBBBBBBb..", "BBBBBBB..."], 8, f - 14, {"B": "#5d8fb0", "b": "#9cc6df"})
        pot(s, 27, f, 9, "#c9784f", 8, 1.0)
        r.light(18, 4, 46, "#ffe6f2", .9)


# ------------------------------------------------------------------ cuartitos de madera


def coffee(r):
    with r.draw() as s:
        r.paint("#2f5d54", "#e6dcc3", "#c9a227", TILE, deco("#3a6b61"), 16)
        for x in range(r.w):
            for y in range(39, 52):
                if x % 6 == 5 or y % 6 == 3:
                    s.put(x, y, "#cabfa3", ROOM)
        shelf(s, 5, 16, 26, 1, "tarros")
        s.box(2, 36, 30, 3, "#4a342b", "#7a5a45"); s.box(3, 39, 28, 13, "#24463f", "#3a6b61")
        s.box(5, 23, 13, 13, "#c9a227", "#f7dc94"); s.rect(7, 28, 9, 5, "#2b1b19", ROOM); s.art(["WW", "WW"], 11, 33, {"W": "#f6f0e0"}, line=None)
        s.art(["OO.OO", "ooooo"], 22, 33, {"O": "#e9b469", "o": "#b97a3a"}, line=None)
        s.box(35, 39, 9, 2, "#8c3b2a", "#c96a4a"); s.box(39, 41, 1, 11, "#c9a227", line=None); s.rect(36, 51, 7, 1, "#c9a227", ROOM)
        r.lamp(18, 1, "#c9a227", 9, 40); r.lamp(38, 5, "#c9a227", 9, 36)


def ladder(r):
    """Archivo estrecho, con su escalera."""
    with r.draw() as s:
        r.paint("#8a7f66", "#5f5442", "#b3a680", ["#8f7a58", "#5c4d36"], boards("#7d725a", 8))
        s.box(2, 6, 34, 46, WOOD_D, WOOD_L)
        for i, y in enumerate((17, 28, 39, 50)):
            s.box(4, y - 9, 30, 9, "#2e1f15", line=None); shelf(s, 4, y, 30, i, "carpetas" if i % 2 == 0 else "libros")
        s.line(27, 4, 34, 51, "#d8b06c", 1, ROOM); s.line(23, 4, 30, 51, "#d8b06c", 1, ROOM)
        for i in range(9):
            s.rect(24 + i * .75, 8 + i * 5, 5, 1, "#f0d49a", ROOM)
        r.light(16, 3, 44, "#ffcf8a", 1.0)


def booth(r):
    """Cabina para llamadas."""
    with r.draw() as s:
        r.paint("#6b4a3a", "#3b2922", "#c9a227", ["#5b4033", "#3b2922"], stripes("#75523f", 5), 12)
        s.box(3, 5, 24, 47, "#8c2f2c", "#c8453a"); s.rect(5, 12, 20, 38, "#4a1b1a", ROOM)
        for y in range(13, 49):
            for x in range(6, 24):
                s.put(x, y, "#c98f5a" if (x // 3 + y // 3) % 2 else "#b97f4c", ROOM)
        s.rect(6, 7, 18, 3, "#fff0cf", ROOM, True)
        s.box(17, 22, 6, 10, "#2b2520", "#5b4f45"); s.rect(18, 24, 4, 2, "#c3cad0", ROOM); s.line(17, 24, 14, 30, "#2b2520", 1, ROOM)
        s.box(8, 41, 9, 3, "#2f5d54", "#4f8b7e"); s.box(12, 44, 2, 7, "#2b2520", line=None)
        r.light(15, 12, 34, "#ffe3b0", 1.0)


def copies(r):
    with r.draw() as s:
        r.paint("#d8c9a3", "#a08a5e", "#c9a227", TILE, stripes("#cfbf97", 3))
        copier(s, 5, r.floor); shelf(s, 4, 15, 25, 2, "carpetas"); s.rect(8, 22, 9, 1, "#ffffff", ROOM)
        r.light(16, 3, 42, "#fff0cf", .95); s.rect(8, 1, 16, 1, "#fff6e0", ROOM, True)


# ------------------------------------------------------------------ cuartitos de vineta


def reading(r):
    """Rincon de lectura: tomos y pufs."""
    f = r.floor
    with r.draw() as s:
        r.paint("#f7b7c6", "#e0869e", "#ffffff", ["#f0c8a0", "#b98a68"], stripes("#fac6d2", 6))
        for i, y in enumerate((14, 24, 34)):
            shelf(s, 4, y, 38, i * 5, "manga")
        puff(s, 3, f, "#4fa3a8", "#83cfd2"); puff(s, 19, f, "#ffcf5c", "#ffe8a6"); s.art(["WWW", "PPP"], 34, f - 3, {"W": "#ffffff", "P": "#e2574c"}, line=None); s.art(["CCC", "WWW"], 36, f - 5, {"C": "#8fd3e0", "W": "#ffffff"}, line=None)
        bulbs(s, 0, 60, 0, ("#ffffff", "#ffe08a")); r.light(22, 4, 48, "#ffe9d0", .9)


def drawing(r):
    """La mesa de luz donde se repasan las paginas."""
    with r.draw() as s:
        r.paint("#4a4168", "#332c4d", "#8f7fc4", ["#b98a68", "#7d5c46"], dots("#5a5080", 4))
        frame(s, 9, 6, "comic")
        for i in range(27):
            y = 40 - i * .34
            for j in range(4):
                s.put(3 + i, y + j, "#eaf7ff" if j < 2 else "#ffd3de" if j == 2 else "#8f7fc4", ROOM, j < 2)
        s.line(7, 43, 7, 51, "#d5dbdf", 2, ROOM); s.line(24, 37, 24, 51, "#d5dbdf", 2, ROOM); s.rect(5, 50, 23, 1, "#d5dbdf", ROOM)
        cactus(s, 28, r.floor)
        r.light(17, 34, 30, "#d8f0ff", 1.1); r.light(18, 6, 30, "#ffd3de", .6)


def photos(r):
    """Fotomaton, con la cortina a medio correr."""
    f = r.floor
    with r.draw() as s:
        r.paint("#ffe08a", "#e98aa0", "#ffffff", ["#f0c8a0", "#b98a68"], diagonal("#ffe9a8", 8, 2))
        s.box(3, 6, 27, f - 6, "#4fa3a8", "#83cfd2"); s.rect(5, 8, 24, 8, "#fff6d8", ROOM, True)
        write(s, 6, 9, "FOTOS", "#e2574c")
        s.rect(6, 18, 14, f - 21, "#2b2430", ROOM)
        for x in range(6, 14):
            for y in range(18, f - 12):
                s.put(x, y, "#e2574c" if x % 3 else "#b8372c", ROOM)
        s.box(9, f - 9, 9, 3, "#fbd3dd", "#ffffff"); s.rect(13, f - 6, 1, 4, "#8f7fc4", ROOM)
        s.box(22, 19, 6, 21, "#ffffff")
        for j in range(4):
            s.rect(23, 20 + j * 5, 4, 4, ["#f7a8bd", "#8fd3e0", "#ffe08a", "#c7b6f0"][j], ROOM); s.rect(24, 21 + j * 5, 2, 2, "#2b2430", ROOM)
        r.light(16, 14, 36, "#fff0cf", 1.0); r.light(16, 30, 18, "#ffffff", .5)


def figures(r):
    """Vitrina de figuras."""
    f = r.floor
    with r.draw() as s:
        r.paint("#c7b6f0", "#7f6fbc", "#ffffff", ["#f0c8a0", "#b98a68"], dots("#d6c9f6", 6))
        s.box(3, 7, 35, f - 7, "#f3ecff", "#ffffff"); s.rect(5, 9, 31, f - 12, "#3a3358", ROOM)
        for y in (21, 34, f - 4):
            s.rect(5, y, 31, 1, "#ffffff", ROOM); s.rect(5, y + 1, 31, 1, "#8f7fc4", ROOM)
        s.art([".rr.", "yrry", "rrrr", "wrrw", ".rr.", "r..r", "r..r"], 7, 14, {"r": "#e2574c", "y": "#ffe08a", "w": "#ffffff"}, line=None)
        s.art(["..b..", ".bbb.", "bbwbb", ".bbb.", ".b.b.", "bb.bb"], 16, 15, {"b": "#4d93dc", "w": "#ffffff"}, line=None)
        s.art(["w....", ".w.p.", "..wpp", ".pwp.", ".ppp.", ".p.p."], 26, 15, {"w": "#d5e4ec", "p": "#f7a8bd"}, line=None)
        s.art(["..ggg", "..gkg", "g.ggg", "gggg.", ".ggg.", ".g.g."], 8, 28, {"g": "#7fbb70", "k": "#1d1a15"}, line=None)
        s.art([".yyy.", "ykyky", "yyyyy", ".yyy.", ".y.y."], 18, 29, {"y": "#ffcf5c", "k": "#2b2430"}, line=None)
        s.art(["ww.ww", "wwwww", "wpwpw", ".www."], 28, 30, {"w": "#ffffff", "p": "#e98aa0"}, line=None)
        s.art(["..cc..", ".cccc.", "cckkcc", "cccccc", "c.cc.c"], 9, f - 9, {"c": "#8fe0d0", "k": "#2b2430"}, line=None); s.art([".oo.", "oooo", "oyyo", "oooo"], 24, f - 8, {"o": "#e0674f", "y": "#ffe08a"}, line=None)
        for y in (9, 22, 35):
            s.rect(6, y, 29, 1, "#fff6e0", ROOM, True)
        r.light(20, 20, 38, "#f0e4ff", 1.0)


# ------------------------------------------------------------------ cuartitos de costa


def aquarium(r):
    f = r.floor
    with r.draw() as s:
        r.paint("#24566b", "#e9e2cc", "#ffffff", SAND, waves("#2c6379"), 12)
        s.box(3, 8, 38, 28, "#dfe9e4", "#ffffff"); s.box(5, f - 15, 34, 14, "#8a5a38", "#b07a4c")
        for y in range(10, 34):
            for x in range(5, 39):
                s.put(x, y, "#c3a56c" if y > 31 else "#e6cf98" if y == 31 else mix("#4fc3d6", "#1d6f95", (y - 10) / 22), ROOM, y < 31)
        for x, n in ((9, 9), (12, 6), (33, 11), (30, 5)):
            for j in range(n):
                s.put(x + (j // 2) % 2, 31 - j, "#4fae6a" if j % 3 else "#8fdc8a", ROOM, True)
        s.art(["oo..o", "ooooo", "oo..o"], 14, 15, {"o": "#ff9a3d"}, glow="o", line=None); s.art(["y..yy", "yyyyy", "y..yy"], 24, 20, {"y": "#ffe08a"}, glow="y", line=None); s.art([".pp", "ppp", ".pp"], 18, 25, {"p": "#ff9fd0"}, glow="p", line=None)
        s.art(["..r..", ".rrr.", "rr.rr"], 20, 29, {"r": "#e2574c"}, glow="r", line=None)
        for x, y in ((28, 13), (29, 17), (11, 20)):
            s.put(x, y, "#d9f7ff", ROOM, True)
        r.light(22, 22, 44, "#7fe0f0", 1.2); r.light(22, 4, 40, "#fff0d0", .5)


def surf(r):
    """Las tablas, en su sitio y con arena."""
    f = r.floor
    with r.draw() as s:
        r.paint("#f3efe0", "#e58a6d", "#ffffff", SAND, boards("#e2dcc8", 7), 12)
        for i, (x, tone, line) in enumerate(((3, "#ee7f5c", "#fff3c4"), (13, "#3f9fa6", "#ffffff"), (23, "#f2c14e", "#e2574c"))):
            top = 8 + (i % 2) * 5
            for y in range(top, f):
                u = (y - top) / (f - top)
                half = 4.2 * min(1, np.sqrt(np.sin(np.pi * min(max(u * .94 + .03, .03), .97))) * 1.12)
                for k in range(int(-half - 1), int(half) + 2):
                    s.put(x + 5 + k, y, "#3b332c" if abs(k) > half else line if k == 0 or 6 < y - top < 10 else tone, ROOM)
        s.box(1, f - 20, 34, 2, WOOD, WOOD_L)
        s.art([".WW.", "WwWw", "wWwW"], 1, f - 3, {"W": "#ffe9d2", "w": "#e9a07f"}, line=None)
        r.light(17, 3, 46, "#fff0c9", .9)


def juice(r):
    """Chiringuito de zumos."""
    f = r.floor
    with r.draw() as s:
        r.paint("#6cc3bd", "#e9e2cc", "#ffffff", SAND, waves("#7fd0ca"), 12)
        for j in range(8):
            for i in range(2 - j // 3, 42 + j // 3):
                s.put(i + 1, 4 + j, ["#d9b25c", "#f2d488", "#b98f3f"][(i * 3 + j * 5) % 7 % 3], ROOM)
            if j % 3 == 2:
                for i in range(2, 44, 3):
                    s.put(i, 12, "#b98f3f", ROOM)
        s.rect(4, 12, 1, f - 24, "#a8794a", ROOM); s.rect(41, 12, 1, f - 24, "#a8794a", ROOM)
        s.box(2, f - 17, 42, 3, "#f4efe2", "#ffffff"); s.box(3, f - 14, 40, 14, "#ee9f80", "#ffc3aa")
        for x in range(8, 43, 7):
            s.rect(x, f - 13, 1, 13, "#d98468", ROOM)
        for x, col in ((8, "#ff9a3d"), (14, "#e2574c"), (20, "#8fd06a")):
            s.art(["..r.", "cccc", "cccc", ".cc."], x, f - 22, {"c": col, "r": "#ffffff"})
        s.art([".OO.OO.", "OOyOOOO", "OOOOOyO"], 28, f - 21, {"O": "#ff9a3d", "y": "#ffd08a"}); s.art([".gg.", "gggg", "gGGg"], 36, f - 25, {"g": "#5a4632", "G": "#fbf6e6"})
        s.box(10, 17, 24, 9, "#2b3230", "#8a6848", "#8a6848")
        for j, w in enumerate((14, 10)):
            s.rect(13, 19 + j * 3, w, 1, ["#ffe08a", "#ffffff"][j], ROOM)
        bulbs(s, 3, 40, 13, ("#ffe3a0", "#ffb09a")); r.light(22, 14, 48, "#ffe0a8", 1.0)


def hammock(r):
    f = r.floor
    with r.draw() as s:
        r.paint("#f7c98b", "#e9e2cc", "#ffffff", SAND, waves("#fad6a3"), 12)
        pane(s, 13, 6, 18, 14, "#ffffff", rows=1)
        s.rect(3, 12, 2, f - 12, "#8a5a38", ROOM); s.rect(39, 12, 2, f - 12, "#8a5a38", ROOM)
        for i in range(34):
            u = i / 33
            y = f - 26 + 14 * (1 - (2 * u - 1) ** 2)
            for j in range(4):
                s.put(5 + i, y + j, "#8c5a3a" if j == 3 else ["#4fa9a6", "#ffffff", "#ee7f5c"][i // 4 % 3], ROOM)
        s.art(["PPPPP", "PPPPPP", ".PPPPP"], 9, f - 22, {"P": "#fff3c4"})
        pot(s, 33, f, 8, "#3f9fa6", 7); s.art(["..C.", "CCCC", ".CC."], 14, f - 4, {"C": "#8c5a3a"}); s.box(20, f - 5, 9, 4, "#e2574c", "#ff9a86")
        r.light(22, 4, 46, "#ffe6b0", .9)


# ------------------------------------------------------------------ cuartitos de metro


def studio(r):
    """Sala de ensayo: espuma en la pared, guitarra y ampli."""
    f = r.floor
    with r.draw() as s:
        r.paint("#4b3f57", "#2a2433", "#e0a526", ["#7d3f3a", "#4d2723"], lambda x, y: "#3f354a" if (x // 5 + y // 5) % 2 else None, 9)
        s.box(9, 4, 19, 8, "#1d1a22", "#4b3f57"); write(s, 11, 5, "AIRE", "#ff7a66")
        s.art([".N.", ".N.", ".N.", ".N.", ".N.", ".N.", ".N.", ".N.", "RRR", "RRRR", "RWR.", "RRRRR", "RRRRR", ".RRR."], 4, f - 27, {"N": "#c98f5a", "R": "#e2574c", "W": "#fff3c4"})
        s.box(14, f - 16, 16, 16, "#1d1a22", "#5b4f66"); s.rect(16, f - 14, 12, 3, "#e0a526", ROOM)
        for y in range(f - 10, f - 2):
            for x in range(16, 28):
                if (x + y) % 2:
                    s.put(x, y, "#5b5060", ROOM)
        s.box(31, f - 19, 16, 4, "#f1efe6", "#ffffff"); s.line(33, f - 14, 44, f - 1, "#8b98a4", 1, ROOM); s.line(44, f - 14, 33, f - 1, "#8b98a4", 1, ROOM)
        for x in range(32, 46, 3):
            s.rect(x, f - 19, 1, 2, "#1d1a22", ROOM)
        s.line(43, 0, 43, 19, "#8b98a4", 1, ROOM); s.art([".K.", "KkK", "KKK"], 42, 20, {"K": "#2b2f35", "k": "#aeb9c2"})
        r.lamp(35, 1, "#e0a526", 9, 44); r.light(20, 8, 26, "#ff8a7a", .6)


def vending(r):
    f = r.floor
    with r.draw() as s:
        r.paint("#d3ccb7", "#e0a526", "#26282c", ["#6b6e73", "#43464b"], tiles("#c2bba5", 7), 13)
        s.box(3, f - 41, 20, 41, "#4d6c8f", "#8fb0d0"); s.rect(5, f - 38, 12, 27, "#14202b", ROOM)
        for j in range(5):
            s.rect(5, f - 33 + j * 5, 12, 1, "#8fb0d0", ROOM)
            for i in range(4):
                s.rect(5 + i * 3, f - 37 + j * 5, 2, 4, ["#e2574c", "#ffe08a", "#5fc08a", "#ff9fd0", "#8fe0ff"][(i * 2 + j) % 5], ROOM, True)
        s.rect(19, f - 34, 2, 5, "#26282c", ROOM); s.rect(19, f - 33, 2, 1, "#8fe0a0", ROOM, True); s.rect(6, f - 8, 12, 4, "#26282c", ROOM)
        s.box(25, f - 14, 8, 14, "#5f8a78", "#8fc0aa"); s.rect(26, f - 11, 6, 2, "#26282c", ROOM)
        s.rect(6, 1, 20, 1, "#f0f6ff", ROOM, True); r.light(12, f - 24, 34, "#cfe4ff", 1.0); r.light(18, 3, 36, "#f0f6ff", .6)


def train(r):
    """La maqueta y el plano de la red."""
    f = r.floor
    with r.draw() as s:
        r.paint("#dcd6c4", "#4d6c8f", "#26282c", ["#6b6e73", "#43464b"], tiles("#ccc5b1", 7), 13)
        s.box(4, 10, 36, 18, "#ffffff", "#ffffff", "#26282c")
        for pts, col in ((((7, 14), (18, 14), (25, 21), (37, 21)), "#e2574c"), (((7, 23), (15, 23), (22, 14), (37, 14)), "#4d93dc"), (((11, 12), (11, 18), (33, 18), (33, 25)), "#e0a526")):
            for a, b in zip(pts, pts[1:]):
                s.line(*a, *b, col, 1, ROOM)
        for x, y in ((11, 14), (22, 18), (33, 21), (18, 18), (33, 14)):
            s.rect(x, y, 2, 2, "#26282c", ROOM); s.put(x, y, "#ffffff", ROOM)
        s.box(2, f - 14, 41, 3, "#5f8a78", "#8fc0aa"); s.rect(5, f - 11, 2, 11, "#43464b", ROOM); s.rect(37, f - 11, 2, 11, "#43464b", ROOM)
        for x in range(3, 42):
            s.put(x, f - 15, "#8b98a4" if x % 3 else "#5b4a3a", ROOM)
        s.art(["RRRRRRRR.RRRRRRR..", "RwwRwwRR.RwwRwwRR.", "RRRRRRRRkRRRRRRRRR", ".k..k.k...k..k..k."], 14, f - 19, {"R": "#c8453a", "w": "#fff3c4", "k": "#26282c"}, glow="w")
        s.art([".GG.", "GGGG", ".GG.", "..b."], 4, f - 19, {"G": "#4f8f55", "b": "#7d5a3a"}, line=None); s.box(33, f - 21, 8, 6, "#e9dcc0", "#e2574c")
        r.lamp(22, 0, "#e0a526", 9, 48)


def gate(r):
    """El control de acceso, con torniquete y reloj de estacion."""
    f = r.floor
    with r.draw() as s:
        r.paint("#5f8a78", "#26282c", "#ebe5d3", ["#6b6e73", "#43464b"], tiles("#547c6b", 7), 13)
        s.box(4, 5, 29, 7, "#26282c", "#4d545c"); s.rect(7, 8, 14, 1, "#ffb84d", ROOM, True); s.rect(24, 8, 5, 1, "#ffb84d", ROOM, True)
        s.line(18, 13, 18, 15, "#26282c", 1, ROOM)
        for j in range(-7, 8):
            for i in range(-7, 8):
                d = np.hypot(i, j)
                if d < 7.4:
                    s.put(18 + i, 23 + j, "#26282c" if d > 6.2 else "#fbf6e6", ROOM, d <= 6.2)
        s.line(18, 23, 18, 18, "#26282c", 1, ROOM); s.line(18, 23, 22, 24, "#e2574c", 1, ROOM)
        s.box(4, f - 16, 8, 16, "#aeb9c2", "#e3eaee", "#7b8791"); s.box(25, f - 16, 8, 16, "#aeb9c2", "#e3eaee", "#7b8791")
        s.rect(6, f - 14, 4, 2, "#8fe0a0", ROOM, True); s.rect(27, f - 14, 4, 2, "#ff8a7a", ROOM, True)
        s.line(12, f - 10, 19, f - 10, "#e3eaee", 2, ROOM); s.line(13, f - 9, 17, f - 4, "#aeb9c2", 1, ROOM)
        r.light(18, 22, 36, "#fff6e0", .9); r.light(18, 6, 30, "#ffd08a", .5)


# ------------------------------------------------------------------ planta baja: los mensajes


def mail(r):
    """Paqueteria: un casillero por proyecto."""
    f = r.floor
    with r.draw() as s:
        r.paint("#8fa7a0", "#5f7770", "#c9dbd2", ["#a39a86", "#6d6656"], tiles("#879f98", 9), 14)
        s.box(4, 11, 40, 26, WOOD, WOOD_L)
        for j in range(3):
            for i in range(5):
                a, b = 6 + i * 8, 13 + j * 8
                s.rect(a, b, 6, 6, "#3f2a1b", ROOM)
                if (i * 3 + j * 5) % 4:
                    s.rect(a, b + 3 + (i + j) % 2, 5, 3 - (i + j) % 2, ["#fff3c4", "#ffffff", "#9fd8cf", "#f7a8bd"][(i + j * 2) % 4], ROOM)
        s.box(3, f - 13, 44, 3, "#b98250", "#dba970"); s.box(6, f - 10, 3, 10, WOOD_D); s.box(41, f - 10, 3, 10, WOOD_D)
        boxes(s, 0, f, ((12, 0, 13, 8), (27, 0, 11, 9), (52, 0, 16, 13), (55, 13, 11, 9), (69, 0, 12, 9), (84, 0, 6, 6)))
        s.box(20, f - 18, 10, 5, "#c39a66", "#e0bd8c"); s.rect(24, f - 18, 2, 5, "#e2574c", ROOM)
        pane(s, 54, 12, 22, 14, "#e6f2ea", cols=2)
        r.lamp(24, 1, "#e2574c", 13, 50); r.lamp(66, 1, "#e2574c", 11, 52)


# nombre: (dibujo, ancho minimo). Los de `mail` miden lo que la planta baja.
NOOKS = {"nursery": (nursery, 44), "tank": (tank, 70), "board": (board, 40), "seedlings": (seedlings, 38),
         "coffee": (coffee, 46), "ladder": (ladder, 38), "booth": (booth, 30), "copies": (copies, 33),
         "reading": (reading, 46), "drawing": (drawing, 37), "photos": (photos, 33), "figures": (figures, 41),
         "aquarium": (aquarium, 44), "surf": (surf, 36), "juice": (juice, 46), "hammock": (hammock, 44),
         "studio": (studio, 48), "vending": (vending, 35), "train": (train, 45), "gate": (gate, 37), **nooks.NOOKS}
FREE, FREE_EXTRA, MEETING, MAIL = 58, 18, 113, 104
