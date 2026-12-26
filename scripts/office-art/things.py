"""Lo que se mueve en la oficina sin ser un dinosaurio: pantallas, muebles que flotan, luces, capsulas y ascensor."""
import numpy as np

from bodies import QUESTION
from canvas import FRAMES, OUT, Cel

# ------------------------------------------------------------------ pantallas (22 x 13)

SCREEN = {"term": ("#11161a", ["#8fe0a0", "#d5ded8", "#5fc08a", "#f2c14e"]),
          "claude": ("#2a1d1a", ["#e39878", "#f0cf9b", "#d9d2bf", "#9db98a"]),
          "codex": ("#0f1b29", ["#78aef0", "#c0dbf2", "#7fd0c0", "#e9c46a"]),
          "trex": ("#10211d", ["#7fd8c5", "#e6dcc1", "#4fb8a3", "#e9c46a"]),
          "agy": ("#10251c", ["#7fd0aa", "#e7f3dc", "#e7b94e", "#4cc296"])}


def code(cel, x, y, who, k, w=22, h=13):
    back, tones = SCREEN[who]
    r = np.random.default_rng(len(who) * 7 + w)
    lines = [(int(r.integers(0, 4)) * 2, [(int(r.integers(3, 8)), tones[int(r.integers(0, 4))]) for _ in range(3)]) for _ in range(12)]
    for j in range(h):
        for i in range(w):
            cel.px(x + i, y + j, back, True)
    for n in range(12):
        row = 1 + ((n * 2 - k * 2) % 24)
        if row >= h - 1:
            continue
        pad, parts = lines[n]
        px = x + 2 + pad
        for size, tone in parts:
            for i in range(size):
                if px + i < x + w - 2:
                    cel.px(px + i, y + row, tone, True)
            px += size + 1


def screen(who):
    def draw(k):
        c = Cel()
        code(c, 1, 1, who, k)
        return c
    return draw


def screen_ask(k):
    c = Cel()
    on = k < 4
    for j in range(13):
        for i in range(22):
            c.px(1 + i, 1 + j, "#f2c14e" if on else "#b98a26", True)
    for j, row in enumerate(QUESTION):
        for i, ch in enumerate(row):
            if ch == "#":
                c.px(9 + i, 4 + j, "#2f2005", True)
    return c


def screen_done(k):
    c = Cel()
    for j in range(13):
        for i in range(22):
            c.px(1 + i, 1 + j, "#173326", True)
    for i, (x, y) in enumerate([(7, 7), (8, 8), (9, 9), (10, 8), (11, 7), (12, 6), (13, 5), (14, 4)]):
        c.px(x + 1, y, "#98dfb0", True); c.px(x + 1, y + 1, "#7db58f", True)
    return c


# ------------------------------------------------------------------ cosas que se mueven

LIFT = [0, 0, 1, 1, 1, 0]


def float_desk(on):
    def draw(k):
        c = Cel()
        d = LIFT[k]
        for i in range(46):                              # tablero blanco, sin patas
            for j in range(3):
                c.px(-1 + i, 30 + d + j, ["#fbfaf2", "#dfe5d8", "#aebdae"][j])
        for i in range(12):
            c.px(2 + i, 28 + d, "#55635c"); c.px(2 + i, 29 + d, "#39443f")
        for j in range(17):
            for i in range(26):
                c.px(18 + i, 9 + d + j, "#3c4a44")
        if on:
            code(c, 20, 11 + d, "agy", k)
        else:
            for j in range(13):
                for i in range(22):
                    c.px(20 + i, 11 + d + j, "#18211d" if (i + j) % 9 else "#26332d")
        c.outline("#16211c")
        for i in range(-6, 36, 3):                       # chispas de sustentacion
            if (i // 3 + k) % 3 == 0:
                c.px(8 + i, 35 + d + (k % 2), "#8fe0b8", True)
        return c
    return draw


def float_plant(k):
    c = Cel()
    d = [1, 1, 0, 0, 0, 1][k]
    for a in np.linspace(-1.2, 1.2, 6):
        x, y = 14.0, 21.0 + d
        for n in range(9):
            x += np.sin(a) * 1.0; y += -np.cos(a) * 1.15 + n * .12
            c.px(x, y, "#4f9a5a" if n % 3 else "#8ccb7c"); c.px(x, y + 1, "#357245")
    c.art(["PPPPPPP", "pPPPPPp", ".PPPPP.", ".pPPPp."], 11, 22 + d, {"P": "#e7b94e", "p": "#b98a34"})
    c.outline("#1d2b1f")
    return c


def float_bits(k):
    """Taza, libro y pelota, cada uno a su ritmo."""
    c = Cel()
    a, b, e = LIFT[k], LIFT[(k + 2) % 6], LIFT[(k + 4) % 6]
    c.art(["WWWW.", "WWWWW", "WWWWW", "wWWw."], 6, 12 + a, {"W": "#f6f4ea", "w": "#c7ccbd"})
    c.art(["RRRRRRR", "NNNNNNN", "RRRRRRR"], 18, 14 + b, {"R": "#c96a4a", "N": "#f3ead2"})
    c.art([".OO.", "OOoO", "OoOO", ".OO."], 30, 10 + e, {"O": "#e7b94e", "o": "#fbe08a"})
    c.outline("#1d2b1f")
    c.px(8, 9 + a - k % 2, "#ffffff", True)
    return c


def leds(k):
    c = Cel()
    r = np.random.default_rng(5)
    for row in range(7):
        for i in range(5):
            on = r.random() + ((k * (i + 2) + row) % 6) / 6 > 1.0
            c.px(2 + i * 2, 2 + row * 5, ["#7fe0a0", "#78aef0", "#f2c14e"][int(r.integers(0, 3))] if on else "#22303c", on)
    return c


def steam(k):
    c = Cel()
    for n in range(3):
        t = (k + n * 2) % FRAMES
        c.px(4 + n + (1 if (t // 2) % 2 else 0), 12 - t * 1.6, "#f4ecdc" if t < 3 else "#b9ad9c", True)
    return c


def beacon(k):
    c = Cel()
    if k < 3:
        c.art([".r.", "rRr", ".r."], 1, 1, {"r": "#b8372c", "R": "#ff8a70"}, glow="rR")
    else:
        c.px(2, 2, "#6b2a24")
    return c


def bubble(kind):
    """Bocadillo de la reunion; el contenido cambia segun quien habla."""
    def draw(k):
        c = Cel()
        if k == 5:
            return c
        for j in range(11):
            for i in range(17):
                if i in (0, 16) and j in (0, 10):
                    continue
                c.px(3 + i, 3 + j, "#ffffff", True)
        c.art(["WWW", ".WW", "..W"] if kind == "left" else ["WWW", "WW.", "W.."], 7 if kind == "left" else 13, 14, {"W": "#ffffff"}, glow="W")
        c.outline("#22262b")
        if kind == "left":
            for i in range(min(3, k // 1 + 1)):
                c.art(["oo", "oo"], 6 + i * 4, 8, {"o": "#d06e4c"}, glow="o")
        else:
            for i, h in enumerate((2, 4, 3, 6)[:k + 1]):
                for j in range(h):
                    c.px(6 + i * 3, 11 - j, "#3987e5", True); c.px(7 + i * 3, 11 - j, "#3987e5", True)
        return c
    return draw


def plan(k):
    """El plan del equipo en la pantalla de la sala (30 x 18)."""
    c = Cel()
    for j in range(18):
        for i in range(30):
            c.px(1 + i, 1 + j, "#13222b", True)
    nodes = [(3, 8, "#7fd8c5"), (11, 3, "#f2c14e"), (11, 13, "#78aef0"), (19, 8, "#e39878"), (26, 8, "#98dfb0")]
    for a, b in ((0, 1), (0, 2), (1, 3), (2, 3), (3, 4)):
        c.line(1 + nodes[a][0] + 2, 1 + nodes[a][1], 1 + nodes[b][0], 1 + nodes[b][1], "#5d7683")
    for n, (x, y, col) in enumerate(nodes):
        on = n <= k
        for j in range(3):
            for i in range(4 if n < 4 else 3):
                c.px(1 + x + i - 1, y + j, col if on else "#36505d", True)
    c.e[c.a] = True
    return c


def capsule(k):
    c = Cel()
    c.art([".yyyyyy.", "yYYWWYYy", "yYYWWYYy", ".yyyyyy."], 1, 1, {"y": "#c98a1f", "Y": "#f7c64f", "W": "#fff6d8"}, glow="yYW")
    return c


def cabin(k):
    """Cabina de cristal del ascensor: 22 x 44."""
    c = Cel()
    for j in range(44):
        for i in range(22):
            edge = i in (0, 21) or j < 3 or j > 41
            c.px(1 + i, 2 + j, "#dfe6e8" if edge and j < 42 else "#7b8890" if edge else "#5f7f88" if (i + j) % 13 < 2 else "#4a656e")
    for i in range(16):
        c.px(4 + i, 5, "#fff3cf", True)
    for j in range(5, 42):
        c.px(12, 2 + j, "#6d8a93")
    c.outline(OUT)
    return c


def printer(k):
    """La fotocopiadora no para."""
    c = Cel()
    out = [0, 1, 2, 3, 4, 4][k]
    for j in range(out):
        for i in range(8):
            c.px(5 + i, 8 - j, "#ffffff" if j % 2 == 0 else "#d5dbdf")
    for j in range(9):
        for i in range(14):
            c.px(2 + i, 9 + j, "#eef0ec" if j < 3 else "#c9ced0")
    for i in range(8):
        c.px(5 + i, 13, "#4b5359")
    c.px(13, 10, "#7fe0a0" if k % 2 else "#3b6b50", True)
    c.outline(OUT)
    return c


ROWS = {"screen-claude": screen("claude"), "screen-codex": screen("codex"), "screen-trex": screen("trex"), "screen-term": screen("term"), "screen-ask": screen_ask, "screen-done": screen_done,
        "desk-on": float_desk(True), "desk-off": float_desk(False), "plant": float_plant, "plant-dark": float_plant, "bits": float_bits, "bits-dark": float_bits,
        "leds": leds, "steam": steam, "beacon": beacon, "talk-left": bubble("left"), "talk-right": bubble("right"), "plan": plan,
        "capsule": capsule, "cabin": cabin, "printer": printer}
