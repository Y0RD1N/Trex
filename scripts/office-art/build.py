"""Genera los dibujos de la oficina de Trex: `src/office/art/*.webp` y su indice `src/office/art/atlas.json`.

Uso: python scripts/office-art/build.py [--preview carpeta]
Necesita Pillow y numpy. La app no lo ejecuta: usa los archivos ya generados.
"""
import io
import json
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image

import font
import outside
import rooms
import things
from canvas import CH, CITY, CW, FAR, FRAMES, H, MID, NEAR, ROOM, SKY, TILE, W, Cel, Stage, mix, rgb
from dinos import BABY, STATES, WHO

ART = Path(__file__).resolve().parents[2] / "src/office/art"
WIDTH = 1024

# amb: exterior; on y off: sala encendida y apagada; dim: un sprite en una sala apagada
TIMES = {
    "day": dict(sky=["#6fa9b4", "#93c0bd", "#b9d3bf", "#dadcbd", "#ebe3c4"], amb=(1.04, 1.0, .94), haze="#d7dfca", far=.6, mid=.34, city=.16, cone=(1.0, 1.0, 1.0),
                on=(.96, .95, .92), off=(.66, .70, .74), light=.22, lit="#dff0ee", unlit="#a9c3c6", disc=(12, "#fff6cf", "#ffe9a0"), actor=(1.0, .99, .96), dim=.8),
    "evening": dict(sky=["#33506a", "#5f6c74", "#9c7d6e", "#d58f5e", "#f2bd78"], amb=(1.0, .80, .66), haze="#d9976a", far=.55, mid=.4, city=.26, cone=(1.0, 1.0, 1.0),
                    on=(.88, .78, .68), off=(.50, .43, .43), light=.55, lit="#ffd98c", unlit="#7a5f58", disc=(15, "#ffe9b4", "#ffcb78"), actor=(1.0, .90, .80), dim=.64),
    "night": dict(sky=["#0a141b", "#0f1e27", "#152b34", "#1d3a41", "#2a4c4c"], amb=(.36, .45, .56), haze="#1c3841", far=.66, mid=.55, city=.35, cone=(1.7, 1.2, 1.05),
                  on=(.58, .56, .56), off=(.20, .25, .33), light=.95, lit="#ffd27a", unlit="#22363f", disc=(13, "#f3ecd4", "#cfcab4"), actor=(.92, .90, .89), dim=.5),
}


def shine(s, t, dark=False):
    """Ilumina una escena y la devuelve en RGBA: donde no se ha dibujado nada queda transparente."""
    out = np.zeros((H, W, 3))
    ys, xs = np.mgrid[0:H, 0:W]
    amb, haze = np.array(t["amb"]), np.array(rgb(t["haze"]), float)
    for layer, k in ((FAR, t["far"]), (MID, t["mid"]), (CITY, t["city"])):
        m = s.layer == layer
        out[m] = (s.c * amb)[m] * (1 - k) + haze * k
        out[m & (s.win == 2)] = rgb(t["unlit"])
        out[m & (s.win == 1)] = mix(t["lit"], t["haze"], .3 if layer == MID else 0)
    lit = np.zeros((H, W, 3))
    for *where, x, y, rad, col, power in ([] if dark else s.lights):
        f = np.clip(1 - np.hypot(xs - x, (ys - y) * 1.08) / rad, 0, 1) ** 1.1
        f = np.floor(f * 6 + TILE * .8) / 6
        lit += f[..., None] * np.array(rgb(col)) / 255 * power * t["light"] * (1 if where else 1.25)
    m = s.layer == NEAR
    out[m] = (s.c * (amb + lit))[m]
    m = s.layer == ROOM
    out[m] = (s.c * (np.array(t["off" if dark else "on"]) + lit))[m]
    if not dark:
        out[s.glow] = s.c[s.glow]
    return np.dstack([out, (s.layer != SKY) * s.alpha * 255]).clip(0, 255).astype(np.uint8)


def drawn(draw, *args):
    s = Stage()
    draw(s, *args)
    return s


def crop(a, box):
    x0, y0, x1, y1 = box
    return a[y0:y1, x0:x1]


def tight(a):
    """Recorta lo transparente y dice donde empieza lo que queda."""
    ys, xs = np.nonzero(a[..., 3])
    x0, y0, x1, y1 = xs.min(), ys.min(), xs.max() + 1, ys.max() + 1
    return a[y0:y1, x0:x1], int(x0), int(y0)


def changed(a, b, t, box):
    """Lo que la escena `b` anade a la `a`, para pintarlo encima sin repetir el resto."""
    same = (a.c == b.c).all(axis=2) & (a.layer == b.layer) & (a.glow == b.glow)
    out = shine(b, t)
    out[same] = 0
    return tight(crop(out, box))


OFFICES = {"claude": (rooms.office_claude, "claude", 3), "codex": (rooms.office_codex, "codex", 2), "trex": (rooms.office_trex, "trex", 1), "agy": (rooms.office_agy, "agy", 1),
           "meeting": (rooms.meeting, "sala", 1), "cafe": (rooms.cafe, "cafe", 1), "servers": (rooms.servers, "servidores", 1)}
EMPTY = {"free": (rooms.office_free, "libre"), "arcade": (rooms.arcade, "juegos"), "archive": (rooms.archive, "archivo"), "greenhouse": (rooms.greenhouse, "jardin")}
PLANTS = {"palm-a": (outside.palm, 36, 4), "palm-b": (outside.palm, 30, -4), "palm-c": (outside.palm, 25, -3), "fern-a": (outside.fern, 7), "fern-b": (outside.fern, 5)}


def rooms_of(t):
    out = {}
    for name, (draw, box, looks) in OFFICES.items():
        for look in range(looks):
            s = drawn(draw, *([look] if looks > 1 else []))
            for dark in (False, True):
                out[f"{name}{look or ''}{'-dark' if dark else ''}"] = (crop(shine(s, t, dark), rooms.ROOMS[box]), 0, 0)
    for name, (draw, box) in EMPTY.items():
        s = drawn(draw)
        for dark in (False, True):
            out[f"{name}{'-dark' if dark else ''}"] = (crop(shine(s, t, dark), rooms.ROOMS[box]), 0, 0)
    for look in range(3):
        out[f"corridor{look}"] = (crop(shine(drawn(rooms.corridor, look), t), rooms.ROOMS["pasillo"]), 0, 0)
    out["shaft"] = (crop(shine(drawn(rooms.shaft, "hueco"), t), rooms.ROOMS["hueco"]), 0, 0)
    out["shaft-low"] = (crop(shine(drawn(rooms.shaft, "hueco-bajo"), t), rooms.ROOMS["hueco-bajo"]), 0, 0)
    out["glass"] = (crop(shine(drawn(rooms.glass), {**t, "on": np.minimum(np.array(t["on"]) + .25, 1)}), (140, 84, 152, 138)), 0, 0)
    return out


def ground_floor(t):
    out, box = {}, rooms.ROOMS["vestibulo"]
    last = drawn(rooms.lobby, 0)
    out["lobby"] = (crop(shine(last, t), box), 0, 0)
    for n in range(1, 9):
        now = drawn(rooms.lobby, n)
        out[f"bone{n}"] = changed(last, now, t, box)
        last = now
    empty, full = drawn(rooms.garage), drawn(rooms.garage)
    rooms.van(full, 466, 270)
    out["garage"] = (crop(shine(empty, t), rooms.ROOMS["garaje"]), 0, 0)
    out["van"] = changed(empty, full, t, rooms.ROOMS["garaje"])
    return out


def open_air(t):
    out = {}
    s = drawn(outside.far, 175)
    out["hills"] = (crop(shine(s, t), (0, 100, W, 187)), 0, 0)
    s = drawn(outside.city)
    out["city"] = (crop(shine(s, t), (0, outside.STREET - 182, W, outside.STREET)), 0, 0)
    s = drawn(outside.ground)
    out["ground"] = (crop(shine(s, t), (0, outside.STREET, W, H)), 0, 0)
    box, steps = (212, 140, 332, 276), []
    for level in range(5):
        s = drawn(outside.volcano, level)
        s.c[~s.glow] = (s.c[~s.glow] * np.array(t["cone"])).clip(0, 255)
        steps.append(s)
    out["volcano"] = (crop(shine(steps[0], t), box), 0, 0)
    for level in range(1, 5):
        out[f"lava{level}"] = changed(steps[0], steps[level], t, box)
    s = drawn(outside.roof)
    out["roof"] = (crop(shine(s, t), (outside.ROOF_X - 2, 50, outside.ROOF_X + outside.ROOF_W + 2, 76)), 0, 0)
    out["facade"] = (crop(shine(drawn(outside.facade), t), (0, 100, outside.ROOF_W, 102)), 0, 0)
    part, x, y = tight(shine(drawn(outside.door), t))
    out["door"] = (part, x - 20, y - 106)
    s = drawn(rooms.slab, 0, 22, 100)
    out["slab"] = (crop(shine(s, t), (0, 100, 22, 108)), 0, 0)
    s = drawn(rooms.pipe, 100, 100, 108, NEAR)
    out["pipe"] = (crop(shine(s, t), (98, 100, 103, 108)), 0, 0)
    for name, (draw, *size) in PLANTS.items():
        part, x, y = tight(shine(drawn(draw, 100, 200, *size), t))
        out[name] = (part, x - 100, y - 200)
    for name, draw, args in (("lamp", outside.lamp_post, (100, 200)), ("bench", outside.bench, (100,))):
        part, x, y = tight(shine(drawn(draw, *args), t))
        out[name] = (part, x - 100, y - (200 if name == "lamp" else outside.STREET))
    halo = np.zeros((80, 88, 4))                               # luz de la farola sobre lo que tiene debajo
    yy, xx = np.mgrid[0:80, 0:88]
    f = np.floor(np.clip(1 - np.hypot(xx - 43.5, (yy - 40) * 1.08) / 42, 0, 1) * 6 + TILE[:80, :88] * .8) / 6
    halo[..., :3], halo[..., 3] = rgb("#ffdc94"), f * 255 * t["light"] * .42
    out["halo"] = (halo.astype(np.uint8), 0, 0)
    rad, col, edge = t["disc"]
    size = 43
    yy, xx = np.mgrid[0:size, 0:size]
    d = np.hypot(xx - size // 2, yy - size // 2)
    disc = np.zeros((size, size, 4))
    disc[(d < rad + 6) & (TILE[:size, :size] < .4 - (d - rad) / 16)] = (*rgb(edge), 102)
    disc[d < rad] = (*rgb(col), 255)
    disc[(d < rad) & (np.hypot(xx - size // 2 + 3, yy - size // 2 + 3) > rad - .5)] = (*rgb(edge), 255)
    if t["light"] > .9:                                        # tres zarpazos en la luna
        for n in range(3):
            for j in range(11):
                x, y = size // 2 - 4 + n * 5 - j // 3, size // 2 - 5 + j
                disc[y, x] = (*rgb("#8f9087"), 255)
                if 1 < j < 9:
                    disc[y, x + 1] = (*rgb("#b3b09e"), 255)
    out["disc"] = (disc.astype(np.uint8), 0, 0)
    return out


def sprites(t):
    """Animaciones: seis fotogramas seguidos, recortados al mismo recuadro."""
    rows = {f"{who}-{state}": (lambda k, d=draw, s=state: d(s, k), 1) for who, draw in WHO.items() for state in STATES}
    rows |= {f"{who}-nap": (lambda k, d=draw: d("sleep", k), t["dim"]) for who, draw in WHO.items()}
    rows |= {f"baby-{who}{'' if load else '-back'}": (lambda k, d=draw, b=load: d(b, k), 1) for who, draw in BABY.items() for load in (True, False)}
    rows |= {name: (draw, t["dim"] if name in ("desk-off", "plant-dark", "bits-dark") else 1) for name, draw in things.ROWS.items()}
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


def render(name):
    t = TIMES[name]
    still = {**rooms_of(t), **ground_floor(t), **open_air(t), "font": (letters()[0], 0, 0)}
    return name, still, sprites(t)


def main():
    with ProcessPoolExecutor(3) as pool:
        done = {name: (still, moving) for name, still, moving in pool.map(render, TIMES)}
    spots = height = None
    ART.mkdir(parents=True, exist_ok=True)
    for name, (still, moving) in done.items():
        parts = {**still, **moving}
        placed, tall = pack(parts)
        assert spots in (None, placed), "las tres luces comparten indice: ninguna pieza puede cambiar de tamano"
        spots, height = placed, tall
        sheet = np.zeros((height, WIDTH, 4), np.uint8)
        for part, (x, y) in spots.items():
            a = parts[part][0]
            sheet[y:y + a.shape[0], x:x + a.shape[1]] = a
        out = io.BytesIO()
        Image.fromarray(sheet).save(out, "WEBP", lossless=True, quality=100, method=6, exact=False)
        (ART / f"{name}.webp").write_bytes(out.getvalue())
        print(f"{name}.webp {WIDTH}x{height} {len(out.getvalue()) / 1024:.0f} KiB")
    still, moving = done["day"]
    index = {"frames": FRAMES,
             "pieces": {n: [*spots[n], a.shape[1], a.shape[0], x, y] for n, (a, x, y) in still.items() if n != "font"},
             "sprites": {n: [*spots[n], a.shape[1] // FRAMES, a.shape[0], x, y] for n, (a, x, y) in moving.items()},
             "font": {"at": spots["font"], "rows": font.ROWS, "glyphs": letters()[1]},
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
