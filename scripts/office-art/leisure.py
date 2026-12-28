"""Salas de recreo: una grande por estilo, para las plantas con sitio de sobra. Todas miden 113 x 54.

Los recreativos y el invernadero, que tambien lo son, estan en `rooms.py`.
"""
import numpy as np

from bodies import WOOD_D
from canvas import ROOM
from font import write
from furniture import bulbs, deco, mix, pane, strip, tiles
from nooks import DECK, disc, stars

WIDTH = 113


def cinema(r):
    """El cine: hoy ponen la del volcan."""
    f = r.floor
    with r.draw() as s:
        r.paint("#4a1c28", "#2c1018", "#c9a227", ["#7a2433", "#4a141f"], deco("#572331"), 9)
        for x in range(58, 113):                                  # gradas
            top = f - 3 * ((x - 58) // 14)
            s.rect(x, top, 1, f + 2 - top, "#5c1b28" if (x - 58) % 14 else "#8c3444", ROOM)
        for y in range(6, 33):                                   # la pelicula
            for x in range(9, 53):
                sky = "#ffd98a" if y > 24 else "#ffb765" if y > 18 else "#f58a5a" if y > 12 else "#d9605a"
                hill = 33 - max(0, 13 - abs(x - 40) * .95)
                s.put(x, y, "#4a2a3a" if y >= hill or y > 30 + np.sin(x / 4) else sky, ROOM, True)
        disc(s, 21, 21, 4, "#fff3c4", True); s.rect(39, 18, 3, 2, "#ff7a3a", ROOM, True); s.put(38, 16, "#c98a7a", ROOM, True); s.put(41, 14, "#c98a7a", ROOM, True); s.put(40, 12, "#c98a7a", ROOM, True)
        s.art(["......KKKK", "......KkKK", "......KKKK", "K....KKK..", "KK..KKKKK.", ".KKKKKKK..", "..KKKKK...", "...KK.K...", "...K..K...", "...KK.KK.."], 23, 22, {"K": "#2c1822", "k": "#ffd98a"}, glow="Kk", line=None)
        for x in (3, 53):                                        # telon
            for i in range(6):
                s.rect(x + i, 4, 1, 32, "#c8343c" if i % 2 else "#8c1f28", ROOM)
        s.rect(2, 3, 58, 2, "#e9b93c", ROOM); s.rect(8, 33, 46, 1, "#1e1a18", ROOM)
        for i in range(4):                                       # butacas, mirando a la pantalla
            x, y = 62 + i * 14 - (i > 2), f - 3 * i
            s.box(x + 6, y - 15, 4, 12, "#c8343c", "#f07a76"); s.box(x - 1, y - 7, 9, 4, "#c8343c", "#f07a76"); s.rect(x + 2, y - 3, 3, 3, "#1e1a18", ROOM)
        s.art(["wyw", "RwR", "RwR"], 76, f - 13, {"w": "#fff3d4", "y": "#ffd97a", "R": "#d9484a"})
        s.box(98, 6, 11, 7, "#34383c", "#5a6066"); disc(s, 100, 5, 2, "#5a6066"); disc(s, 107, 5, 2, "#5a6066"); s.rect(95, 8, 3, 3, "#fff3c4", ROOM, True)
        for x in range(60, 95):                                  # el haz del proyector
            for y in range(6, 30):
                if abs(y - (9 + (95 - x) * .22)) < 1 + (95 - x) * .3 and (x + y * 2) % 5 == 0:
                    s.put(x, y, "#a8705c", ROOM)
        r.light(30, 20, 56, "#ffb98a", .9); r.light(96, 10, 30, "#ffe6b0", .5)


def pool(r):
    """La piscina, con trampolin y pato."""
    f = r.floor
    with r.draw() as s:
        r.paint("#d3eef0", "#5fb8c4", "#ffffff", ["#e8f4f4", "#8fc6cc"], tiles("#b9e0e4", 8), 8)
        pane(s, 8, 6, 24, 15, "#ffffff", cols=2); pane(s, 80, 6, 24, 15, "#ffffff", cols=2)
        for x in range(27, 113):                                 # el agua, tras el cristal
            edge = 31 + round(.8 * np.sin(x / 3.4))
            for y in range(edge, f + 2):
                s.put(x, y, "#e6fbff" if y == edge else "#6fd3e6" if y < edge + 3 else "#3fb0d0" if (x + y * 3) % 23 and (x - y * 2) % 29 else "#7fdcec", ROOM)
        s.rect(26, 29, 1, f - 27, "#ffffff", ROOM); s.rect(25, 29, 1, f - 27, "#8fc6cc", ROOM)
        for x in range(30, 113, 9):
            s.rect(x, f - 1, 5, 1, "#2f8fb4", ROOM)
        s.box(3, f - 14, 5, 14, "#f4f6f4", "#ffffff"); s.box(15, f - 14, 4, 14, "#f4f6f4", "#ffffff")             # trampolin
        s.box(2, f - 24, 38, 2, "#f2c14e", "#ffe9a6"); s.rect(4, f - 22, 2, 9, "#8b98a4", ROOM); s.rect(16, f - 22, 2, 9, "#8b98a4", ROOM)
        for y in range(f - 21, f, 4):
            s.rect(6, y, 10, 1, "#c3cad0", ROOM)
        s.art([".....YYY....", "....YYkYY...", "....YYYYOO..", "Y...YYYY....", "YYYYYYYYYY..", "YyYYYYYYYYY.", ".YyyyYYYYYY.", "..YYYYYYYY.."], 56, 24, {"Y": "#ffd84f", "y": "#e9b23a", "k": "#1e1a18", "O": "#ff8a35"})
        for i in range(-7, 8):                                   # y un flotador de rosquilla
            for j in range(-3, 4):
                d = (i / 7.4) ** 2 + (j / 3.4) ** 2
                if .16 < d <= 1:
                    s.put(91 + i, 31 + j, "#f7a8bd" if j < 1 else "#e2b57c", ROOM)
        for x, y, col in ((86, 30, "#ffffff"), (91, 29, "#7fd8c5"), (95, 30, "#ffe08a"), (89, 32, "#8fb0f0")):
            s.put(x, y, col, ROOM)
        s.art(["RwBw", "wRwB", "BwRw", "wBwR"], 20, f - 4, {"R": "#e2574c", "w": "#ffffff", "B": "#4d93dc"})
        strip(r, 38, 36, "#f0ffff", 60, .8); r.light(20, 10, 40, "#fff6d8", .5); r.light(80, 42, 46, "#9ff0ff", .5)


def karaoke(r):
    """El escenario: esta noche canta quien termine antes."""
    f = r.floor
    with r.draw() as s:
        r.paint("#3a2450", "#221430", "#e0a526", ["#6b4a7a", "#3f2a4c"], stars("#8f6fc0", "#6b4a94"), 8)
        s.box(0, f - 7, 60, 8, "#8a5a3a", "#d8ac74"); s.rect(2, f - 3, 56, 1, "#5c3a26", ROOM)
        for x in range(4, 58, 6):
            s.put(x, f - 5, "#ffe08a", ROOM, True)
        for i in range(12):                                      # telon recogido
            s.rect(i, 3, 1, f - 10 - (i > 6) * (i - 6) * 3, "#e0a526" if i % 3 else "#a8741a", ROOM)
        s.box(18, 6, 30, 17, "#1e1a28", "#4a3f66"); s.rect(20, 8, 26, 13, "#26346b", ROOM); write(s, 23, 11, "LA LA", "#8fe0ff"); s.rect(23, 19, 12, 1, "#ff9fe0", ROOM, True); s.rect(36, 19, 7, 1, "#5a6ab0", ROOM)
        s.line(35, f - 21, 35, f - 8, "#c3cad0", 1, ROOM); s.rect(32, f - 8, 7, 1, "#c3cad0", ROOM); s.art(["kk", "KK", "KK"], 34, f - 25, {"k": "#8b98a4", "K": "#34383c"})
        s.box(50, f - 21, 8, 14, "#2b2520", "#4a4038"); disc(s, 53, f - 17, 2, "#5b656c"); disc(s, 53, f - 11, 3, "#5b656c")
        s.line(74, 0, 74, 6, "#8b98a4", 1, ROOM)                  # bola de espejos y sus reflejos
        disc(s, 74, 12, 6, "#1e1a18"); disc(s, 74, 12, 5, lambda i, j: ("#ffffff", "#b9a5ff", "#8fe0ff", "#ff9fe0")[(i * 2 + j * 3) % 4] if (i + j) % 2 else "#8f94b8", True)
        for x, y, col in ((64, 20, "#ff9fe0"), (88, 9, "#8fe0ff"), (96, 22, "#ffe08a"), (84, 25, "#ff9fe0"), (104, 13, "#b9a5ff"), (66, 32, "#8fe0ff"), (14, 30, "#ff9fe0")):
            s.rect(x, y, 2, 1, col, ROOM, True)
        s.box(80, f - 16, 28, 9, "#c8453a", "#f07a6a"); s.box(78, f - 11, 5, 9, "#a8352c", "#e0645a"); s.box(105, f - 11, 5, 9, "#a8352c", "#e0645a"); s.box(83, f - 8, 22, 5, "#d9584c", "#f58a7a"); s.rect(94, f - 8, 1, 5, "#a8352c", ROOM)
        s.box(64, f - 9, 11, 2, "#e0a526", "#f7dc94"); s.box(69, f - 7, 1, 6, "#34383c", line=None); s.rect(66, f - 1, 7, 1, "#34383c", ROOM); s.art(["LL", "LL", "LL"], 66, f - 12, {"L": "#8fe0ff"}, glow="L"); s.art(["OO", "OO"], 71, f - 11, {"O": "#ff9a3c"}, glow="O")
        r.light(35, 14, 46, "#ffb0f0", .85); r.light(74, 12, 50, "#cdbcff", .75); r.light(35, 34, 26, "#ffe6b0", .6)


def laundry(r):
    """La lavanderia: aqui acaban los calcetines desparejados."""
    f = r.floor
    with r.draw() as s:
        r.paint("#dcebf2", "#7fa6c2", "#ffffff", ["#c3cad0", "#8b98a4"], tiles("#c9dde8", 9), 12)
        for i, (a, b) in enumerate((("#e2574c", "#ffb09a"), ("#4d93dc", "#a9d4f7"), ("#f2c14e", "#ffe9a6"))):
            x = 5 + i * 22
            s.box(x, f - 26, 19, 26, "#f4f6f8", "#ffffff", "#c3cad0"); s.rect(x, f - 21, 19, 1, "#c3cad0", ROOM)
            s.rect(x + 2, f - 24, 6, 2, "#8b98a4", ROOM); s.put(x + 12, f - 24, "#8fe0a0" if i != 1 else "#ffb84d", ROOM, True); disc(s, x + 15, f - 23, 1, "#5b656c")
            disc(s, x + 9, f - 11, 7, "#8b98a4"); disc(s, x + 9, f - 11, 6, "#34566e")
            disc(s, x + 9, f - 11, 5, lambda c, d, a=a, b=b, i=i: a if (c * (1 - i % 2 * 2) + d) % 6 < 2 else b if (c * (1 - i % 2 * 2) + d) % 6 < 4 else "#bfe6f2")
        s.line(0, 6, 36, 8, "#8a6848", 1, ROOM); s.line(36, 8, 72, 6, "#8a6848", 1, ROOM); s.box(72, 4, 3, 5, "#8b98a4", "#c3cad0")          # tendedero
        for x, col, kind in ((5, "#4fb8a3", 0), (17, "#f2c14e", 1), (24, "#d9534a", 1), (34, "#6f62a8", 0), (48, "#f7a8bd", 2), (58, "#f7a8bd", 2)):
            y = 8 if 20 < x < 50 else 7
            s.art([["CC..CC", "CCCCCC", ".CCCC.", ".CCCC.", ".CCCC.", ".CCCC."], ["CC.", "CC.", "CC.", "CCC", "CCC"], ["CCCCC", "CCCCC", "CC.CC", "CC.CC", "CC.CC"]][kind], x, y, {"C": col})
        s.box(73, f - 17, 38, 3, "#c98f5a", "#e9b980"); s.box(76, f - 14, 3, 14, WOOD_D); s.box(105, f - 14, 3, 14, WOOD_D)
        for n, col in enumerate(("#ffffff", "#8fc6dc", "#f7a8bd", "#ffe9a6")):                                      # ropa doblada
            s.box(76, f - 20 - n * 3, 13, 2, col)
        s.box(93, f - 26, 6, 8, "#4d93dc", "#a9d4f7"); s.rect(94, f - 23, 4, 3, "#ffffff", ROOM); s.box(101, f - 24, 5, 6, "#f2c14e", "#ffe9a6"); s.rect(102, f - 26, 2, 2, "#e2574c", ROOM)
        s.box(83, f - 9, 17, 9, "#d3a876", "#e9c79a")
        for x in range(85, 99, 3):
            s.rect(x, f - 7, 1, 6, "#a5814f", ROOM)
        s.art(["..RR...BB..", ".RRRRwBBBB.", "RRRRwwwBBBB"], 86, f - 12, {"R": "#e2574c", "w": "#ffffff", "B": "#6f62a8"}, line=None)
        pane(s, 80, 9, 26, 11, "#ffffff", cols=3)
        strip(r, 10, 60, "#eef8ff", 60, .8); r.light(94, 12, 40, "#fff6d8", .5)


def robots(r):
    """El taller de robots: un tiranosaurio de chapa, a medio montar."""
    f = r.floor
    with r.draw() as s:
        r.paint("#46536a", "#2c3748", "#e2733c", DECK, tiles("#3e4a60", 14), 9)
        s.box(5, 6, 34, 20, "#1d3a66", "#5b7fb8"); s.rect(5, 6, 34, 20, "#1d3a66", ROOM)                            # el plano
        s.art(["......LLLL.", "......L.LLL", "......LLLL.", "L....LLL...", "LL..LLLLL..", ".LLLLLLL...", "..LLLLL....", "...L..L....", "...LL.LL..."], 13, 11, {"L": "#8fd0ff"}, glow="L", line=None)
        for a, b, w in ((8, 9, 4), (30, 13, 6), (30, 16, 4), (8, 22, 9), (30, 22, 6)):
            s.rect(a, b, w, 1, "#5fa0e0", ROOM, True)
        s.box(2, f - 16, 38, 3, "#aeb9c8", "#eef3f7"); s.box(5, f - 13, 3, 13, "#5b6a80"); s.box(34, f - 13, 3, 13, "#5b6a80"); s.box(12, f - 11, 18, 11, "#e2733c", "#f7a87a")
        for y in (f - 8, f - 4):
            s.rect(13, y, 16, 1, "#a84f22", ROOM); s.rect(19, y - 2, 4, 1, "#ffe0cc", ROOM)
        s.box(6, f - 21, 7, 4, "#f2c14e", "#ffe9a6"); s.art(["S.S", "SSS", ".S.", ".S."], 17, f - 20, {"S": "#e3eaee"}); s.art([".GG.", "GkkG", "GkkG", ".GG."], 24, f - 20, {"G": "#8b98a4", "k": "#2c3748"}); s.box(31, f - 22, 6, 5, "#5fd0e0", "#bff2fa")
        s.box(55, f - 5, 46, 5, "#2b2f38", "#5a646e")
        for x in range(56, 100, 8):
            s.rect(x, f - 3, 4, 2, "#f2c14e", ROOM)
        body = ["..............SSSSSSSS..", ".............SSSSSSSSSS.", ".............SSScCSSSSSS", ".............SSSSSSSSSSS", ".............SSSSSSSSSSS", ".............SSSkwkwkwk.", "S............SSSSSS.....", "SS..........SSSrSS......", "SSS........SSSSSSSOO....",
                ".SSSS....SSSSSrSSS..O...", "..SSSSSSSSSSSSSSSS......", "...SSSSSSSSrSSSSS.......", ".....SSSSggggSSS........", "......SSSggggSS.........", ".......SSS.gggg.........", ".......OOO..OOO.........", ".......SS....SS.........", ".......SS....SS.........", ".......SSSS..SSSS......."]
        s.art(body, 66, f - 25, {"S": "#c3cfdb", "c": "#ffffff", "C": "#5fd0e0", "k": "#34383c", "w": "#ffffff", "r": "#5b6a80", "O": "#e2733c", "g": "#f2c14e"}, glow="C")
        s.line(108, f - 1, 108, 14, "#e2733c", 3, ROOM); s.line(108, 14, 97, 8, "#e2733c", 3, ROOM); s.line(97, 8, 93, 17, "#f7a87a", 2, ROOM); disc(s, 108, 14, 2, "#2c3748"); disc(s, 97, 9, 2, "#2c3748"); s.box(104, f - 5, 9, 5, "#2b2f38", "#5a646e")       # brazo que suelda
        for x, y in ((93, 20), (91, 22), (95, 23), (89, 20), (97, 21), (92, 25)):
            s.put(x, y, "#fff3c4" if x % 2 else "#ffb84d", ROOM, True)
        s.line(47, 0, 47, 12, "#2b2f38", 1, ROOM); s.line(47, 12, 66, f - 17, "#5fd0e0", 1, ROOM)
        strip(r, 46, 40, "#dff6ff", 58, .75); r.light(20, 16, 40, "#8fc8ff", .6); r.light(93, 21, 26, "#ffd9a0", .7)


def bowling(r):
    """La bolera, vista de lado."""
    f = r.floor
    with r.draw() as s:
        r.paint("#2f4fa0", "#1f3470", "#f2c14e", ["#d8a866", "#9c6f3c"], stars("#f2d27a", "#8fa6e0"), 7)
        for i in range(113):                                     # banda de rombos
            for j in range(9):
                if abs((i + 5) % 12 - 6) + abs(j - 4) < 4.5:
                    s.put(i, 27 + j, "#d9484a" if (i + 5) // 12 % 2 else "#fff3d4", ROOM)
        s.box(24, f - 6, 89, 7, "#e2b57c", "#ffe0ad"); s.rect(24, f - 3, 89, 1, "#b98250", ROOM)
        for x in (44, 48, 52):
            s.rect(x, f - 5, 2, 1, "#8a4a2a", ROOM)
        s.box(4, f - 15, 17, 3, "#5b3a2a", "#8a5a3a"); s.box(4, f - 5, 17, 3, "#5b3a2a", "#8a5a3a"); s.rect(5, f - 12, 2, 12, "#34383c", ROOM); s.rect(18, f - 12, 2, 12, "#34383c", ROOM)
        for x, y, col in ((8, f - 19, "#d9484a"), (16, f - 19, "#2f8f8a"), (12, f - 9, "#8f6fc0")):
            disc(s, x, y, 4, "#1e1a18"); disc(s, x, y, 3, lambda i, j, c=col: mix(c, "#ffffff", .5) if i + j < -2 else c)
        disc(s, 61, f - 11, 5, "#1e1a18"); disc(s, 61, f - 11, 4, lambda i, j: "#ffb09a" if i + j < -3 else "#1e1a18" if (i, j) in ((1, -1), (2, 1), (0, 1)) else "#e2574c")
        for i, w in enumerate((5, 8, 4)):                        # viene con prisa
            s.rect(54 - w - i, f - 14 + i * 3, w, 1, "#8fa6e0", ROOM)
        for x in (99, 94, 104, 89):
            s.art([".WW.", ".WW.", ".RR.", "WWWW", "WWWW", "WWWW", ".WW."], x, f - 14, {"W": "#fffaf0", "R": "#d9484a"})
        s.box(85, 7, 27, 18, "#c8343c", "#f07a76"); s.rect(87, 9, 23, 14, "#1e1a28", ROOM); s.art(["y.....y", ".y...y.", "..y.y..", "...y...", "..y.y..", ".y...y.", "y.....y"], 95, 12, {"y": "#ffe08a"}, glow="y", line=None)
        s.box(26, 6, 44, 14, "#1e1a28", "#4a5f9c")
        for i in range(5):
            s.rect(28 + i * 8, 8, 7, 10, "#2c3a70", ROOM)
        for i, ch in enumerate("9X7X"):
            write(s, 30 + i * 8, 10, ch, "#ffe08a" if ch == "X" else "#8fe0ff")
        bulbs(s, 0, 113, 0)
        r.light(48, 14, 48, "#cfe0ff", .75); r.light(98, 30, 40, "#ffe6b0", .85); r.light(12, 30, 34, "#ffe0ad", .6)


def golf(r):
    """Minigolf de nueve hoyos; este es el del molino."""
    f = r.floor
    with r.draw() as s:
        r.paint("#bfe3e8", "#8fc070", "#d3ecb8", ["#6fa858", "#4c7a3c"], None, 9)
        for cx, cy, n in ((14, 11, 4), (20, 9, 5), (26, 12, 4), (78, 8, 4), (84, 10, 5), (91, 11, 3)):
            disc(s, cx, cy, n, "#f4fbfb")
        for x in range(113):                                     # lomas
            for y in range(int(34 + 5 * np.sin(x / 13 + 1)), f - 7):
                s.put(x, y, "#9fce84", ROOM)
            for y in range(int(f - 6 - 4 * np.exp(-((x - 88) / 9) ** 2) - 2 * np.exp(-((x - 12) / 12) ** 2)), f + 2):
                s.put(x, y, "#5fa050" if (x // 7) % 2 else "#6bb05a", ROOM)
        for y in range(18, f - 5):                                # el molino, con su tunel
            w = 7 + (y - 18) * .22
            for x in range(int(52 - w), int(52 + w) + 1):
                edge = x == int(52 - w) or x == int(52 + w)
                s.put(x, y, "#1e1a18" if edge else "#fff8e8" if x < 54 else "#e2d6bb", ROOM)
        for i in range(9):
            s.rect(44 + i, 18 - i, 17 - i * 2, 1, "#c8343c" if i < 8 else "#1e1a18", ROOM)
        disc(s, 52, f - 7, 5, "#1e1a18"); s.rect(46, f - 6, 13, 3, "#1e1a18", ROOM); s.box(50, 28, 5, 6, "#7fb0c8", "#bfe3e8")
        for a in (.45, 2.02, 3.59, 5.16):                         # aspas
            c, d = np.cos(a), np.sin(a)
            for n in range(2, 17):
                s.put(52 + n * c, 19 + n * d, "#6b4630", ROOM)
                if n > 4:
                    for m in (1, 2, 3):
                        s.put(52 + n * c - m * d, 19 + n * d + m * c, "#fffaf0" if n % 3 else "#c9b48a", ROOM)
        disc(s, 52, 19, 1, "#c8343c")
        s.rect(97, f - 7, 6, 2, "#23401c", ROOM); s.line(100, f - 6, 100, 22, "#f4f6f4", 1, ROOM); s.art(["RRRRR", "RRRRRR", "RRRR", "RR"], 101, 22, {"R": "#d9484a"})
        disc(s, 27, f - 7, 1, "#ffffff"); s.line(9, 20, 20, f - 8, "#8b98a4", 1, ROOM); s.box(19, f - 9, 6, 3, "#5b656c", "#aeb9c2"); s.line(8, 18, 10, 22, "#c8343c", 2, ROOM)
        s.box(73, f - 13, 10, 7, "#c98f5a", "#e9b980"); s.rect(75, f - 11, 6, 1, "#7d4e30", ROOM); s.rect(77, f - 6, 2, 3, "#7d4e30", ROOM); s.put(76, f - 9, "#7d4e30", ROOM); s.put(79, f - 9, "#7d4e30", ROOM)
        strip(r, 14, 84, "#fffbe6", 62, .8)


ROOMS = {"cinema": cinema, "pool": pool, "karaoke": karaoke, "laundry": laundry, "robots": robots, "bowling": bowling, "golf": golf}
