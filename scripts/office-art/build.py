"""Genera los dibujos de la oficina de Trex: `src/office/art/*.webp` y su indice `src/office/art/atlas.json`.

Uso: python scripts/office-art/build.py [--preview carpeta]
Necesita Pillow y numpy. La app no lo ejecuta: usa los archivos ya generados.
"""
import io
import json
import os
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image

import campus
import font
import leisure
import nooks
import offices
import outside
import rooms
import things
from canvas import CITY, FAR, FRAMES, H, MID, NEAR, ROOM, SKY, TILE, W, Stage, mix, rgb
from dinos import BABY, STATES, WHO
from furniture import Room

ART = Path(__file__).resolve().parents[2] / "src/office/art"
WIDTH = 1024

# amb: exterior; on y off: sala encendida y apagada; dim: un sprite en una sala apagada
TIMES = {
    "morning": dict(sky=["#7698bd", "#a3b1cc", "#d9bcc6", "#f4ccb1", "#fbe6bd"], amb=(1.0, .92, .91), haze="#ecc9b8", far=.58, mid=.42, city=.24, cone=(1.0, 1.0, 1.0),
                    on=(.94, .89, .86), off=(.58, .58, .66), light=.32, lit="#ffe9b8", unlit="#a49cae", disc=(14, "#fff6d2", "#ffdca2"), actor=(1.0, .95, .92), dim=.74),
    "day": dict(sky=["#6fa9b4", "#93c0bd", "#b9d3bf", "#dadcbd", "#ebe3c4"], amb=(1.04, 1.0, .94), haze="#d7dfca", far=.6, mid=.34, city=.16, cone=(1.0, 1.0, 1.0),
                on=(.96, .95, .92), off=(.66, .70, .74), light=.22, lit="#dff0ee", unlit="#a9c3c6", disc=(12, "#fff6cf", "#ffe9a0"), actor=(1.0, .99, .96), dim=.8),
    "evening": dict(sky=["#33506a", "#5f6c74", "#9c7d6e", "#d58f5e", "#f2bd78"], amb=(1.0, .80, .66), haze="#d9976a", far=.55, mid=.4, city=.26, cone=(1.0, 1.0, 1.0),
                    on=(.88, .78, .68), off=(.50, .43, .43), light=.55, lit="#ffd98c", unlit="#7a5f58", disc=(15, "#ffe9b4", "#ffcb78"), actor=(1.0, .90, .80), dim=.64),
    "night": dict(sky=["#0a141b", "#0f1e27", "#152b34", "#1d3a41", "#2a4c4c"], amb=(.36, .45, .56), haze="#1c3841", far=.66, mid=.55, city=.35, cone=(1.7, 1.2, 1.05),
                  on=(.58, .56, .56), off=(.20, .25, .33), light=.95, lit="#ffd27a", unlit="#22363f", disc=(13, "#f3ecd4", "#cfcab4"), actor=(.92, .90, .89), dim=.5),
}


def shine(s, t, dark=False, box=(0, 0, W, H)):
    """Ilumina el recuadro `box` y lo devuelve en RGBA: donde no se ha dibujado nada queda transparente."""
    x0, y0, x1, y1 = box
    cut = np.s_[y0:y1, x0:x1]
    c, layer, win, tile = s.c[cut], s.layer[cut], s.win[cut], TILE[cut]
    out = np.zeros(c.shape)
    ys, xs = np.mgrid[y0:y1, x0:x1]
    amb, haze = np.array(t["amb"]), np.array(rgb(t["haze"]), float)
    for which, k in ((FAR, t["far"]), (MID, t["mid"]), (CITY, t["city"])):
        m = layer == which
        out[m] = (c * amb)[m] * (1 - k) + haze * k
        out[m & (win == 2)] = rgb(t["unlit"])
        out[m & (win == 1)] = mix(t["lit"], t["haze"], .3 if which == MID else 0)
    lit = np.zeros(c.shape)
    for *where, x, y, rad, col, power in ([] if dark else s.lights):
        # Una lampara solo alumbra su cuarto: el de su recuadro o el que lleva su nombre.
        a, b, a1, b1 = (rooms.ROOMS[where[0]] if isinstance(where[0], str) else where[0]) if where else box
        a, b, a1, b1 = max(a, x0) - x0, max(b, y0) - y0, min(a1, x1) - x0, min(b1, y1) - y0
        if a >= a1 or b >= b1:
            continue
        here = np.s_[b:b1, a:a1]
        f = np.clip(1 - np.hypot(xs[here] - x, (ys[here] - y) * 1.08) / rad, 0, 1) ** 1.1
        f = np.floor(f * 6 + tile[here] * .8) / 6
        lit[here] += f[..., None] * np.array(rgb(col)) / 255 * power * t["light"] * (1 if where else 1.25)
    m = layer == NEAR
    out[m] = (c * (amb + lit))[m]
    m = layer == ROOM
    out[m] = (c * (np.array(t["off" if dark else "on"]) + lit))[m]
    if not dark:
        out[s.glow[cut]] = c[s.glow[cut]]
    return np.dstack([out, (layer != SKY) * s.alpha[cut] * 255]).clip(0, 255).astype(np.uint8)


def drawn(draw, *args):
    s = Stage()
    draw(s, *args)
    return s


def tight(a):
    """Recorta lo transparente y dice donde empieza lo que queda."""
    ys, xs = np.nonzero(a[..., 3])
    x0, y0, x1, y1 = xs.min(), ys.min(), xs.max() + 1, ys.max() + 1
    return a[y0:y1, x0:x1], int(x0), int(y0)


def changed(a, b, t, box):
    """Lo que la escena `b` anade a la `a`, para pintarlo encima sin repetir el resto."""
    cut = np.s_[box[1]:box[3], box[0]:box[2]]
    same = ((a.c == b.c).all(axis=2) & (a.layer == b.layer) & (a.glow == b.glow))[cut]
    out = shine(b, t, box=box)
    out[same] = 0
    return tight(out)


def room(draw, w, h, *args):
    s = Stage()
    draw(Room(s, 0, 0, w, h), *args)
    return s


PLANTS = {"palm-a": (outside.palm, 36, 4), "palm-b": (outside.palm, 30, -4), "palm-c": (outside.palm, 25, -3), "fern-a": (outside.fern, 7), "fern-b": (outside.fern, 5)}
PARKED = 104                                                  # donde aparca la furgoneta dentro del garaje


def whole(name, draw, box, *args, at=(0, 0), dark=False):
    """Una pieza que se recorta por su recuadro; con `dark`, tambien con la luz apagada."""
    s = drawn(draw, *args)
    return lambda t: {name: (shine(s, t, box=box), *at)} | ({f"{name}-dark": (shine(s, t, True, box), *at)} if dark else {})


def trimmed(name, draw, x, y, *args):
    """Una pieza sin lo transparente, colocada respecto al punto (x, y) de su escena."""
    s = drawn(draw, *args)

    def lit(t):
        part, dx, dy = tight(shine(s, t))
        return {name: (part, dx - x, dy - y)}
    return lit


def offices_of(style, who):
    out, h = [], 64 if style == "general" else 54
    for look in range(offices.LOOKS[who]):
        w = offices.OFFICE + offices.OFFICE_EXTRA
        s = room(offices.office, w, h, who, look, style)
        out.append((f"{who}{look}-{style}", s, (0, 0, w, h)))
    return lambda t: {n + end: (shine(s, t, bool(end), box), 0, 0) for n, s, box in out for end in ("", "-dark")}


def shared_of(style):
    """Lo que cada estilo tiene ademas de los despachos: el libre, la sala de reuniones y los tabiques."""
    h = 64 if style == "general" else 54
    free, meet = room(offices.free, offices.FREE + offices.FREE_EXTRA, h, style), room(offices.meeting, offices.MEETING, h, style)
    side = drawn(campus.wall, 0, 0, h, offices.THEMES[style]["wall"])
    return lambda t: {n + end: (shine(s, t, bool(end), (0, 0, w, h)), 0, 0) for n, s, w in ((f"free-{style}", free, offices.FREE + offices.FREE_EXTRA), (f"meeting-{style}", meet, offices.MEETING)) for end in ("", "-dark")} \
        | {f"wall-{style}": (shine(side, t, box=(0, 0, 3, h)), 0, 0)}


def nook(name, draw, w):
    s = room(draw, w, 54)
    return lambda t: {name + end: (shine(s, t, bool(end), (0, 0, w, 54)), 0, 0) for end in ("", "-dark")}


def alone(name, draw, w):
    """Una sala de la planta baja que siempre esta encendida."""
    s = room(draw, w, 64)
    return lambda t: {name: (shine(s, t, box=(0, 0, w, 64)), 0, 0)}


def ground_floor():
    box, steps = rooms.ROOMS["vestibulo"], [drawn(rooms.lobby, n) for n in range(9)]
    empty, full = room(campus.garage, campus.GARAGE_W, 54), room(campus.garage, campus.GARAGE_W, 54)
    rooms.van(full, PARKED, 52)
    return lambda t: {"lobby": (shine(steps[0], t, box=box), 0, 0), "van": changed(empty, full, t, (0, 0, campus.GARAGE_W, 54))} | {f"bone{n}": changed(steps[n - 1], steps[n], t, box) for n in range(1, 9)}


def volcano():
    box, steps = (212, 140, 332, 276), [drawn(outside.volcano, level) for level in range(5)]
    base = [s.c.copy() for s in steps]

    def lit(t):
        for s, c in zip(steps, base):
            s.c = np.where(s.glow[..., None], c, (c * np.array(t["cone"])).clip(0, 255))
        return {"volcano": (shine(steps[0], t, box=box), 0, 0)} | {f"lava{n}": changed(steps[0], steps[n], t, box) for n in range(1, 5)}
    return lit


def halo(t):
    """Luz de la farola sobre lo que tiene debajo."""
    out = np.zeros((80, 88, 4))
    yy, xx = np.mgrid[0:80, 0:88]
    f = np.floor(np.clip(1 - np.hypot(xx - 43.5, (yy - 40) * 1.08) / 42, 0, 1) * 6 + TILE[:80, :88] * .8) / 6
    out[..., :3], out[..., 3] = rgb("#ffdc94"), f * 255 * t["light"] * .42
    return {"halo": (out.astype(np.uint8), 0, 0)}


def disc(t):
    """El sol o la luna."""
    rad, col, edge = t["disc"]
    size = 43
    yy, xx = np.mgrid[0:size, 0:size]
    d = np.hypot(xx - size // 2, yy - size // 2)
    out = np.zeros((size, size, 4))
    out[(d < rad + 6) & (TILE[:size, :size] < .4 - (d - rad) / 16)] = (*rgb(edge), 102)
    out[d < rad] = (*rgb(col), 255)
    out[(d < rad) & (np.hypot(xx - size // 2 + 3, yy - size // 2 + 3) > rad - .5)] = (*rgb(edge), 255)
    if t["light"] > .9:                                        # tres zarpazos en la luna
        for n in range(3):
            for j in range(11):
                x, y = size // 2 - 4 + n * 5 - j // 3, size // 2 - 5 + j
                out[y, x] = (*rgb("#8f9087"), 255)
                if 1 < j < 9:
                    out[y, x + 1] = (*rgb("#b3b09e"), 255)
    return {"disc": (out.astype(np.uint8), 0, 0)}


# Cada encargo dibuja una vez y se ilumina con todas las luces.
JOBS = [(offices_of, style, who) for style in offices.THEMES for who in offices.LOOKS] + [(shared_of, style) for style in offices.THEMES] + [(nook, name, draw, w + offices.EXTRA) for name, (draw, w) in offices.NOOKS.items()] + [(nook, name, draw, leisure.WIDTH) for name, draw in leisure.ROOMS.items()] + [
    (whole, "arcade", rooms.arcade, rooms.ROOMS["juegos"], "dark"), (whole, "greenhouse", rooms.greenhouse, rooms.ROOMS["jardin"], "dark"), (whole, "servers", rooms.servers, rooms.ROOMS["servidores"], "dark"),
    (whole, "shaft", rooms.shaft, rooms.ROOMS["hueco"], "hueco"), (whole, "shaft-low", rooms.shaft, rooms.ROOMS["hueco-bajo"], "hueco-bajo"),
    (whole, "slab", rooms.slab, (0, 100, 22, 108), 0, 22, 100), (whole, "facade", campus.facade, (0, 100, 10, 102)), (whole, "exit", campus.exit_, (0, 100, 5, 136)), (whole, "tunnel", campus.tunnel, (0, 28, 40, 78)),
    (whole, "hills", outside.far, (0, 100, W, 187), 175), (whole, "city", outside.city, (0, outside.STREET - 182, W, outside.STREET)), (whole, "ground", outside.ground, (0, outside.STREET, W, H)),
    (trimmed, "house", campus.house, campus.OX, campus.OY), (trimmed, "cave", campus.cave, campus.OX, 20 - campus.FLOOR[-1]), (trimmed, "bridge", campus.bridge, campus.OX, campus.OY), (trimmed, "porch", campus.porch, 40, 200),
    (trimmed, "basement", campus.basement, -campus.UNDER, 20 - campus.FLOOR[-1]), (trimmed, "roof", campus.roof, 10, campus.TOP), (trimmed, "garden", campus.garden, 10, campus.TOP), (trimmed, "terrace", campus.terrace, 10, campus.TOP),
    (trimmed, "lamp", outside.lamp_post, 100, 200, 100, 200), (trimmed, "bench", outside.bench, 100, outside.STREET, 100), (alone, "mail", offices.mail, offices.MAIL), (alone, "lounge", nooks.lounge, offices.FREE + offices.FREE_EXTRA), (ground_floor,), (volcano,), (halo,), (disc,)] + [
    (trimmed, name, draw, 100, 200, 100, 200, *size) for name, (draw, *size) in PLANTS.items()]


def make(job):
    """Hace un encargo y devuelve sus piezas con cada luz."""
    kind, *args = job
    if kind in (halo, disc):
        lit = kind
    elif args[-1:] == ["dark"]:
        lit = kind(*args[:-1], dark=True)
    else:
        lit = kind(*args)
    return {name: lit(t) for name, t in TIMES.items()}


def sleepy():
    """Ventanas de la ciudad que se van apagando de madrugada, en el orden en que lo hacen."""
    win = drawn(outside.city).win[outside.STREET - 182:outside.STREET] == 1
    whole = win[:-1, :-1] & win[:-1, 1:] & win[1:, :-1] & win[1:, 1:]
    ys, xs = np.nonzero(whole)
    order = np.random.default_rng(4).permutation(len(xs))[:len(xs) * 7 // 10]
    return [[int(xs[n]), int(ys[n])] for n in order]


def sprites(t):
    """Animaciones: seis fotogramas seguidos, recortados al mismo recuadro."""
    rows = {f"{who}-{state}": (lambda k, d=draw, s=state: d(s, k), 1) for who, draw in WHO.items() for state in STATES}
    rows |= {f"{who}-nap": (lambda k, d=draw: d("sleep", k), t["dim"]) for who, draw in WHO.items()}
    rows |= {f"baby-{who}{'' if load else '-back'}": (lambda k, d=draw, b=load: d(b, k), 1) for who, draw in BABY.items() for load in (True, False)}
    rows |= {name: (draw, t["dim"] if name == "desk-off" else 1) for name, draw in things.ROWS.items()}
    out = {}
    for name, (draw, dim) in rows.items():
        cels = [draw(k) for k in range(FRAMES)]
        frames = []
        for c in cels:
            col = c.c.copy()
            col[~c.e] *= np.array(t["actor"]) * dim
            frames.append(np.dstack([col.clip(0, 255), c.a * 255]).astype(np.uint8))
        ys, xs = np.nonzero(np.any([f[..., 3] for f in frames], axis=0))
        x0, y0, x1, y1 = int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1
        out[name] = (np.concatenate([f[y0:y1, x0:x1] for f in frames], axis=1), x0, y0)
    return out


def letters():
    """Las letras de los rotulos, del mismo color a cualquier hora."""
    glyphs, x = {}, 0
    strip = np.zeros((font.ROWS, 1000, 4), np.uint8)
    for ch in font.GLYPHS:
        rows = font.rows(ch)
        for j, row in enumerate(rows):
            for i, v in enumerate(row):
                if v == "#":
                    strip[j, x + i] = (*rgb("#f6f0de"), 255)
        glyphs[ch] = [x, len(rows[0])]
        x += len(rows[0]) + 1
    return strip[:, :x], glyphs


def pack(parts):
    """Estanterias: de mas alta a mas baja, sin mezclar ni girar nada."""
    order = sorted(parts, key=lambda n: (-parts[n][0].shape[0], -parts[n][0].shape[1], n))
    shelves, spots, bottom = [], {}, 0
    for name in order:
        h, w = parts[name][0].shape[:2]
        shelf = next((s for s in shelves if s[1] + w <= WIDTH and h <= s[2]), None)
        if not shelf:
            shelf = [bottom, 0, h]
            shelves.append(shelf)
            bottom += h
        spots[name] = (shelf[1], shelf[0])
        shelf[1] += w
    return spots, bottom


def sheet(name, parts, spots, height):
    """Compone y guarda la hoja de una luz."""
    image = np.zeros((height, WIDTH, 4), np.uint8)
    for part, (x, y) in spots.items():
        a = parts[part][0]
        image[y:y + a.shape[0], x:x + a.shape[1]] = a
    out = io.BytesIO()
    Image.fromarray(image).save(out, "WEBP", lossless=True, quality=100, method=6, exact=False)
    (ART / f"{name}.webp").write_bytes(out.getvalue())
    return f"{name}.webp {WIDTH}x{height} {len(out.getvalue()) / 1024:.0f} KiB"


def main():
    ART.mkdir(parents=True, exist_ok=True)
    with ProcessPoolExecutor(min(8, os.cpu_count() or 1)) as pool:
        moving = pool.map(sprites, TIMES.values())
        still = {name: {} for name in TIMES}
        for lights in pool.map(make, JOBS):
            for name, parts in lights.items():
                still[name] |= parts
        done = {name: (still[name] | {"font": (letters()[0], 0, 0)}, rows) for name, rows in zip(TIMES, moving)}
        placed = [pack({**still, **moving}) for still, moving in done.values()]
        assert all(one == placed[0] for one in placed), "todas las luces comparten indice: ninguna pieza puede cambiar de tamano"
        spots, height = placed[0]
        for line in pool.map(sheet, done, [{**still, **moving} for still, moving in done.values()], [spots] * len(done), [height] * len(done)):
            print(line)
    still, moving = done["day"]
    index = {"frames": FRAMES,
             "pieces": {n: [*spots[n], a.shape[1], a.shape[0], x, y] for n, (a, x, y) in still.items() if n != "font"},
             "sprites": {n: [*spots[n], a.shape[1] // FRAMES, a.shape[0], x, y] for n, (a, x, y) in moving.items()},
             "font": {"at": spots["font"], "rows": font.ROWS, "glyphs": letters()[1]},
             "sleepy": sleepy(), "unlit": TIMES["night"]["unlit"],
             "skies": {n: t["sky"] for n, t in TIMES.items()},
             "deep": {n: "#%02x%02x%02x" % tuple(int(v) for v in still["ground"][0][-3:, :, :3].reshape(-1, 3).mean(axis=0)) for n, (still, _) in done.items()}}
    lines = [f'  {json.dumps(k)}: ' + ("{\n" + ",\n".join(f"    {json.dumps(n)}: {json.dumps(v)}" for n, v in part.items()) + "\n  }" if k in ("pieces", "sprites") else json.dumps(part, ensure_ascii=False))
             for k, part in index.items()]
    (ART / "atlas.json").write_text("{\n" + ",\n".join(lines) + "\n}\n", encoding="utf8", newline="\n")
    if "--preview" in sys.argv:
        for name in TIMES:
            Image.open(ART / f"{name}.webp").save(Path(sys.argv[sys.argv.index("--preview") + 1]) / f"{name}.png")


if __name__ == "__main__":
    main()
