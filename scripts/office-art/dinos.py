"""Los dinosaurios de la oficina: una pose por estado, y sus crias.

Cada animacion son FRAMES celdas de CW x CH con los pies en la fila GROUND.
"""
import numpy as np

from bodies import (AGY, BABY_PTERO, BABY_RAPTOR, BABY_TREX, BABY_TRIKE, BONE, CLAUDE, CODEX, EDGE, PTERO_BODY, PTERO_HEAD, PTERO_SLEEP, QUESTION,
                    RAPTOR_BODY, RAPTOR_LEGS, RAPTOR_SLEEP, TREX, TREX_BODY, TREX_LEGS, TREX_SLEEP, TRIKE_BODY, TRIKE_LEGS, TRIKE_SEAT, WHITE, WOOD, ZED)
from canvas import FRAMES, OUT, Cel

GROUND = 46
LEFT = 9                         # margen izquierdo del cuerpo dentro de la celda
SHELL, SHELL_D = "#fbf6e6", "#d9cdb0"
NOD = [0, 0, 1, 1, 0, 1]
BREATH = [0, 0, 1, 1, 1, 0]
SWAY = [0, 0, 1, 1, 0, 0]


# ------------------------------------------------------------------ complementos


def board(cel, x, y, foot):
    """Cartel de aviso: ambar con interrogacion."""
    s = Cel()
    s.line(x + 6, y + 11, x + 6, foot, WOOD, 2)
    for j in range(12):
        for i in range(14):
            if i not in (0, 13) or j not in (0, 11):
                s.px(x + i, y + j, "#f2c14e" if j < 10 else "#c08d25", True)
    s.art(QUESTION, x + 4, y + 2, {"#": "#3a2808"}, glow="#")
    s.outline("#3a2808")
    cel.over(s)


def zeds(cel, x, y, k):
    """Dos zetas que suben en diagonal."""
    for start in (0, 3):
        t = (k + start) % FRAMES
        if t < 5:
            cel.art(ZED, x + int(t * 1.6), y - int(t * 2.5), {"#": "#f4ecd6", ".": "#f4ecd6"}, glow="#")


def headphones(cel, x, y, band, cup="#f4efe2", pad="#c9c0ac"):
    """De perfil: la copa sobre la oreja y la diadema que sube hasta la coronilla."""
    h = Cel()
    for j in range(band):
        h.px(x + 1, y - j - 1, "#3b3a40"); h.px(x + 2, y - j - 1, "#5b5a62")
    h.art([".cc.", "cccp", "cccp", "cccp", ".cp."], x, y, {"c": cup, "p": pad})
    h.outline(OUT)
    cel.over(h)


def trophy(cel, x, y):
    """El hueso de «he terminado»."""
    b = Cel()
    b.art(BONE, x, y, {"N": "#fbf3dc"})
    b.outline("#5b4c33")
    cel.over(b)


def mug(cel, x, y, k, tone):
    s = Cel()
    s.art(["WWWW.", "WWWWW", "WWWWW", "WWWW."], x, y, {"W": tone})
    s.outline("#2b2420")
    cel.over(s)
    for n in range(2):
        t = (k + n * 3) % FRAMES
        cel.px(x + 1 + n + (t // 2) % 2, y - 2 - t, "#ffffff" if t < 3 else "#cfc6b4", True)


def sleeper(rows, pal, edge, k, zx):
    """Tumbado: respira el lomo y la cabeza queda quieta."""
    c, top = Cel(), GROUND - len(rows) + 1
    c.art(rows[:5], LEFT, top - BREATH[k], pal)
    c.art(rows[4:], LEFT, top + 4, pal)
    c.outline(edge)
    zeds(c, LEFT + zx, top - 1, k)
    return c


# ------------------------------------------------------------------ Claude, el triceratops

EYES_SHUT = [("WE", "KK"), ("EE", "BB")]


def claude(state, k):
    c, x, top = Cel(), LEFT, GROUND - len(TRIKE_BODY) - 3
    if state == "sleep":
        rows = [r.replace("WE", "BB").replace("EE", "KK") for r in TRIKE_BODY]
        top = GROUND - len(rows)
        back, head = [r[:14] for r in rows], ["." * 14 + r[14:] for r in rows]
        c.art([back[11]], x, top + 11, CLAUDE)
        for j, row in enumerate(back):
            c.art([row], x, top + j - (BREATH[k] if j < 12 else 0), CLAUDE)
        c.art(head, x, top + 1, CLAUDE)
        c.art(["..DDDDDDBBBBDDDDDBBBBB"], x, GROUND, CLAUDE)
        c.outline(EDGE["claude"])
        zeds(c, x + 30, top - 1, k)
        return c
    if state in ("work", "coffee"):              # sentado
        top = GROUND - 26
        bob = NOD[k] if state == "work" else BREATH[k]
        c.art(TRIKE_SEAT, x, top + 13, CLAUDE)
        c.art([r[14:] for r in TRIKE_BODY[:14]], x + 5, top + bob, CLAUDE)
        for n, (dy, col) in enumerate([([0, -1, 0, 0, -1, 0][k], CLAUDE["D"]), ([-1, 0, 0, -1, 0, 0][k], CLAUDE["B"])]):
            if state == "coffee":
                dy = bob + 3
            c.line(x + 17 + n, top + 17 + n, x + 26 + n * 2, top + 11 + dy + n, col, 2)
            c.px(x + 27 + n * 2, top + 11 + dy + n, WHITE); c.px(x + 27 + n * 2, top + 12 + dy + n, WHITE)
        c.outline(EDGE["claude"])
        ex, ey = x + 11, top + 5 + bob           # gafas de leer
        for i in range(5):
            for px, py in ((i, 0), (i, 4), (0, i), (4, i)):
                c.px(ex + px, ey + py, "#2b1c16")
        c.px(ex + 3, ey + 1, "#fff3da")
        c.line(ex - 3, ey + 1, ex, ey + 1, "#2b1c16")
        if state == "work":
            headphones(c, x + 5, top + 6 + bob, 6, "#5fb7a5", "#3b8878")
        else:
            mug(c, x + 28, top + 11 + bob, k, "#8fc9bd")
        return c
    dy = [0, -2, -4, -4, -2, 0][k] if state == "done" else 0
    head = [0, 1, 1, 0, 1, 0][k] if state == "talk" else SWAY[k] if state == "ask" else [0, 0, 1, 0, 0, 1][k] if state == "walk" else 0
    rows = TRIKE_BODY
    if state == "done":
        for old, new in EYES_SHUT:
            rows = [r.replace(old, new) for r in rows]
    c.art(TRIKE_LEGS[(k // 2) % 2 if state == "walk" else 0], x, top + len(TRIKE_BODY) + dy, CLAUDE)
    c.art([r[:14] for r in rows], x, top + dy, CLAUDE)
    c.art([r[14:] for r in rows], x + 14, top + dy + head, CLAUDE)
    c.outline(EDGE["claude"])
    if state == "done":
        trophy(c, x + 21, top - 7 + dy)
    if state == "ask":
        board(c, x + 27, top - 17 + head, top + 13)
        c.art(["BBB", "LLL"], x + 32, top + 11 + head, CLAUDE)
    return c


# ------------------------------------------------------------------ Codex, el velociraptor


def codex(state, k):
    if state == "sleep":
        return sleeper(RAPTOR_SLEEP, CODEX, EDGE["codex"], k, 30)
    c, x, top = Cel(), LEFT, GROUND - 22
    if state in ("work", "walk"):                # en la cinta o por el pasillo
        bob = [0, 1, 0, 0, 1, 0][k]
        for leg, (shift, col) in enumerate([(3, CODEX["D"]), (0, CODEX["B"])]):
            a = 2 * np.pi * (k + shift) / FRAMES
            hx, hy = x + 13 + leg * 2, top + 15 + bob
            fx, fy = hx + 6.5 * np.cos(a), GROUND - max(0, 5 * np.sin(a))
            kx, ky = (hx + fx) / 2 + 2.6, (hy + fy) / 2 - 1
            c.line(hx, hy, kx, ky, col, 3)
            c.line(kx, ky, fx, fy - 1, col, 2)
            c.line(fx - 1, fy, fx + 2, fy, col)
            c.px(fx + 3, fy, WHITE)
        c.art(RAPTOR_BODY, x, top + bob, CODEX)
        for n, (dy, col) in enumerate([([0, -1, 0, 0, -1, 0][k], CODEX["D"]), ([-1, 0, 0, -1, 0, 0][k], CODEX["B"])]):
            hand = (27 + n * 2, 7 + dy) if state == "work" else (24 + n, 13 + dy + n)
            c.line(x + 19 + n, top + bob + 10 + n, x + hand[0], top + hand[1], col, 2)
            c.px(x + hand[0] + 1, top + hand[1], WHITE)
        c.outline(EDGE["codex"])
        if state == "work":
            headphones(c, x + 16, top + bob + 1, 1)
        return c
    bob = {"coffee": BREATH, "talk": SWAY, "ask": [0] * 6, "done": [0, -1, -2, -2, -1, 0]}[state][k]
    c.art(RAPTOR_LEGS[0], x, top + len(RAPTOR_BODY) + (bob if state == "done" else 0), CODEX)
    c.art(RAPTOR_BODY, x, top + bob, CODEX)
    if state == "coffee":
        c.line(x + 20, top + 11 + bob, x + 27, top + 11 + bob, CODEX["B"], 2)
    elif state == "talk":                        # gesticula y senala
        ax, ay = [(29, 5), (30, 6), (29, 10), (28, 12), (29, 10), (30, 7)][k]
        c.line(x + 20, top + 11 + bob, x + ax, top + ay, CODEX["B"], 2)
        c.px(x + ax + 1, top + ay, WHITE); c.px(x + ax + 1, top + ay + 1, WHITE)
    else:
        c.line(x + 20, top + 11 + bob, x + 24, top + 13 + bob, CODEX["B"], 2)
        c.px(x + 25, top + 14 + bob, WHITE)
    c.outline(EDGE["codex"])
    if state == "coffee":
        mug(c, x + 27, top + 7 + bob, k, "#f2c14e")
    if state == "done":
        trophy(c, x + 19, top - 7 + bob)
    if state == "ask":
        board(c, x + 21, top - 18 + SWAY[k], top + 10)
        c.line(x + 20, top + 11, x + 27, top + 6 + SWAY[k], CODEX["B"], 2)
        c.px(x + 28, top + 6 + SWAY[k], WHITE)
    return c


# ------------------------------------------------------------------ Trex, el tiranosaurio de la casa


def sticks(c, x, y, tips):
    """Dos pinzas: con esos brazos no llega al teclado."""
    s = Cel()
    for n, (tx, ty) in enumerate(tips):
        s.line(x, y + n * 4, tx, ty, "#e2574c" if n else "#b8423a")
        s.px(tx + 1, ty, "#d9dde0"); s.px(tx + 1, ty + 1, "#d9dde0"); s.px(tx + 2, ty + 1, "#aab2b8")
    s.outline("#2b1614")
    c.over(s)


def trex(state, k):
    if state == "sleep":
        return sleeper(TREX_SLEEP, TREX, EDGE["trex"], k, 33)
    c, x, top = Cel(), LEFT, GROUND - 23
    bob = {"work": NOD, "coffee": BREATH, "talk": SWAY, "ask": [0] * 6, "done": [0, -1, -2, -2, -1, 0], "walk": [0, 1, 0, 0, 1, 0]}[state][k]
    c.art(TREX_LEGS[(k // 2) % 2 if state == "walk" else 0], x, top + len(TREX_BODY) + (bob if state == "done" else 0), TREX)
    c.art(TREX_BODY, x, top + bob, TREX)
    c.outline(EDGE["trex"])
    hx, hy = x + 21, top + 11 + bob
    if state == "work":
        sticks(c, hx, hy, [(x + 31 + n * 2, top + 2 + n * 6 + [-2, 0, 0, -1, 0, 0][(k + n * 3) % FRAMES]) for n in range(2)])
        headphones(c, x + 14, top + 2 + bob, 3, "#4fb8a3", "#358573")
    elif state == "talk":
        sticks(c, hx, hy, [(x + 33, top + [4, 6, 9, 10, 8, 5][k])])
    elif state == "coffee":
        mug(c, x + 23, top + 12 + bob, k, "#e2574c")
    elif state == "done":
        trophy(c, x + 17, top - 7 + bob)
    elif state == "ask":
        board(c, x + 25, top - 17 + SWAY[k], top + 12)
        sticks(c, hx, hy + 1, [(x + 29, top + 8 + SWAY[k])])
    if state in ("work", "talk", "ask"):
        c.art(["BB", "BB"], x + 20, top + 13 + bob, TREX)
    return c


# ------------------------------------------------------------------ Antigravity, el pteranodon

WINGS = [((-3, -13), (-15, -17), (-8, 1)), ((-3, -7), (-18, -9), (-9, 1)), ((-2, 7), (-16, 10), (-9, 0)), ((0, 13), (-12, 18), (-9, 1))]


def agy(state, k):
    c, x = Cel(), LEFT + 8
    if state == "sleep":                         # duerme colgado de la barra
        c.art(PTERO_SLEEP[:6], x + 10, 6, AGY)
        c.art(PTERO_SLEEP[6:], x + 10, 12 + BREATH[k], AGY)
        c.art(["mMMmMMMmMMm"], x + 11, 12, AGY)
        c.outline(EDGE["agy"])
        zeds(c, x + 26, 22, k)
        return c
    y = 15 + [2, 1, -1, -2, -1, 1][k]
    wrist, end, back = WINGS[[0, 1, 2, 3, 2, 1][k]]
    sx, sy = x + 10, y + 10

    def wing(ox, oy, fill, arm, rib):
        s, w, t, r = ((sx + ox + dx, sy + oy + dy) for dx, dy in ((0, 0), wrist, end, back))
        mid = ((t[0] + r[0]) / 2 + 2, (t[1] + r[1]) / 2)
        c.poly([(s[0] + 1, s[1] + 2), w, t, mid, r], fill)
        c.line(*w, *mid, rib)
        c.line(*s, *w, arm, 2)
        c.line(*w, *t, arm)

    wing(5, -1, AGY["D"], "#145a43", "#145a43")
    c.art(PTERO_BODY, x, y + 9, AGY)
    c.art(PTERO_HEAD, x + 2, y, AGY)
    wing(0, 1, AGY["M"], AGY["B"], AGY["m"])
    c.outline(EDGE["agy"])
    if state == "work":
        headphones(c, x + 7, y + 3, 3)
        for n in range(2):                       # teclea con las patas
            c.line(x + 7 + n * 4, y + 13, x + 8 + n * 5, y + 17 + [0, 1, 0, 1, 0, 1][(k + n) % 6], AGY["D" if n == 0 else "B"], 2)
    if state == "ask":
        board(c, x + 24, y + 4, y + 22)
    if state == "done":
        trophy(c, x + 15, y - 8)
    return c


# ------------------------------------------------------------------ crias: los subagentes


def eggshell(cel, x, y, w=7):
    """Medio cascaron por sombrero: asi se distinguen las crias."""
    s = Cel()
    for i in range(1, w - 1):
        s.px(x + i, y, SHELL)
    for i in range(w):
        s.px(x + i, y + 1, SHELL if i < w - 2 else SHELL_D)
        if i % 2 == 0:
            s.px(x + i, y + 2, SHELL_D)
    s.outline("#5b4c33")
    cel.over(s)


def paper(cel, x, y):
    s = Cel()
    s.art(["WWWW", "WlWW", "WWlW", "WllW", "WWWW"], x, y, {"W": "#ffffff", "l": "#8fa0ad"})
    s.outline("#3a3a3a")
    cel.over(s)


def box(cel, x, y):
    s = Cel()
    s.art(["LLLyLLL", "BBByBBB", "BBByBBB", "BBByBBB", "BBBBBBB"], x, y, {"L": "#e0bd8c", "B": "#c39a66", "y": "#f0e2bd"})
    s.outline("#3a2817")
    cel.over(s)


BOB = [0, 1, 0, 0, 1, 0]


def baby_claude(load, k):
    c, x, top = Cel(), 20, GROUND - 8
    for n, (lx, col) in enumerate([(1, CLAUDE["D"]), (4, CLAUDE["B"]), (7, CLAUDE["D"])]):
        dx = (n + k // 3) % 2
        for j in range(2):
            c.px(x + lx + dx, GROUND - j, col); c.px(x + lx + 1 + dx, GROUND - j, col)
    c.art(BABY_TRIKE, x, top + BOB[k], CLAUDE)
    c.outline(EDGE["claude"])
    eggshell(c, x + 5, top - 2 + BOB[k])
    if load:
        paper(c, x + 14, top + 2 + BOB[k])
    return c


def runner(body, pal, edge, load, k, hip, hat, hand):
    """Cria que corre a dos patas."""
    c, x, top = Cel(), 20, GROUND - 10
    a = [-2, -1, 0, 2, 1, 0][k]
    for col, step in ((pal["D"], a), (pal["B"], -a)):
        fx = x + hip + step
        c.line(x + hip, top + 8 + BOB[k], fx, GROUND - 1, col, 2)
        c.px(fx, GROUND, col); c.px(fx + 1, GROUND, col); c.px(fx + 2, GROUND, WHITE)
    c.art(body, x, top + BOB[k], pal)
    c.line(x + 9, top + 5 + BOB[k], x + 11, top + 5 + BOB[k], pal["B"])
    c.outline(edge)
    eggshell(c, x + hat, top - 2 + BOB[k])
    if load:
        hand(c, x + 12, top + 2 + BOB[k])
    return c


def baby_codex(load, k):
    return runner(BABY_RAPTOR, CODEX, EDGE["codex"], load, k, 6, 6, box)


def baby_trex(load, k):
    return runner(BABY_TREX, TREX, EDGE["trex"], load, k, 5, 6, paper)


def baby_agy(load, k):
    c, x, y = Cel(), 20, 26 + [1, 0, 0, -1, 0, 0][k]
    up = k in (0, 1, 5)
    for dx, fill, arm in ((3, AGY["D"], "#145a43"), (1, AGY["M"], AGY["B"])):
        tip = (x - 5 + dx, y - 4) if up else (x - 4 + dx, y + 11)
        c.poly([(x + 3 + dx, y + 4), (x + 1 + dx, tip[1] + (1 if up else -1)), tip, (x - 1 + dx, y + 5)], fill)
        c.line(x + 3 + dx, y + 4, *tip, arm)
    c.art(BABY_PTERO, x, y, AGY)
    c.outline(EDGE["agy"])
    eggshell(c, x + 2, y - 3, 6)
    if load:
        c.line(x + 4, y + 8, x + 4, y + 9, "#d8c79d")
        box(c, x + 1, y + 10)
    return c


WHO = {"claude": claude, "codex": codex, "trex": trex, "agy": agy}
BABY = {"claude": baby_claude, "codex": baby_codex, "trex": baby_trex, "agy": baby_agy}
STATES = ("work", "ask", "done", "coffee", "sleep", "talk", "walk")
