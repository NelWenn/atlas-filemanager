#!/usr/bin/env python3
"""Make the pictures of the README: the real windows of Atlas on a wallpaper of our own.

Usage: python3 scripts/readme-images.py [--shoot] [name…]
Reads  target/readme/raw/<en|fr>/<theme-slug>/<scene>[-<size>].png, drawn by the app itself
Writes docs/images/readme/<name>[-<en|fr>][-<light|dark>].webp
--shoot takes the captures again first. It needs the image lab:
    cargo build -p atlas-ui --example ui_shots --features ui-lab
Needs Pillow and the `resvg` command.
"""
import colorsys
import functools
import io
import math
import os
import pathlib
import random
import re
import subprocess
import sys
import tempfile

from PIL import Image, ImageFilter, ImageMath

ROOT = pathlib.Path(__file__).resolve().parent.parent
RAW = ROOT / "target/readme/raw"
OUT = ROOT / "docs/images/readme"
ASSETS = ROOT / "crates/atlas-ui/assets"
FONT = ASSETS / "fonts/geist/Geist-Variable.ttf"
THEME = {"light": "atlas-day", "dark": "atlas-night"}


# ---- Pixels. A canvas is three float channels, rounded once at the end with a dither: 8 bits
# ---- in between would leave bands in the soft gradients.

def calc(formula, **images):
    return ImageMath.lambda_eval(formula, **images)


def noise(size, seed):
    return Image.frombytes("L", size, random.Random(seed).randbytes(size[0] * size[1]))


def over(canvas, color, mask, opacity=1.0, at=(0, 0)):
    """Lays a plain colour, or three channels, on the canvas through a mask."""
    for i, channel in enumerate(canvas):
        box = (*at, at[0] + mask.width, at[1] + mask.height)
        part = calc(lambda a: a["c"] + (a["n"] - a["c"]) * a["m"] * (opacity / 255),
                    c=channel.crop(box), n=color[i], m=mask)
        channel.paste(part, at)


def flat(canvas, seed=7):
    """The canvas as an 8-bit picture."""
    size = canvas[0].size
    return Image.merge("RGB", [
        calc(lambda a: a["convert"](a["c"] + a["float"](a["n"] + a["o"]) / 127.5 - 1.5, "L"),
             c=channel, n=noise(size, seed + i), o=noise(size, seed + 9 + i))
        for i, channel in enumerate(canvas)])


def svg(width, height, body, scale=1):
    """Draws SVG code with resvg. Text is in the app's font."""
    code = (f'<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" '
            f'width="{width}" height="{height}" viewBox="0 0 {width / scale} {height / scale}" '
            f'font-family="Geist">{body}</svg>')
    done = subprocess.run(["resvg", "--skip-system-fonts", "--use-font-file", FONT, "-", "-c"],
                          input=code.encode(), capture_output=True, check=True)
    return Image.open(io.BytesIO(done.stdout)).convert("RGBA")


# ---- The wallpaper: veils of light that cross, each crisp on one side and fading on the other.

# For each veil, in shares of the width: height of its edge at the left, slope, bend, swell with
# its length and phase; how soft its edge is at the left and at the right; how far its light
# reaches, and how strong it is; its colour in light then dark mode.
VEILS = [
    (0.10, -0.10, 0.10, 0.050, 4.6, 0.3, 0.050, 0.012, 0.34, 0.60, "#CFE6FF", "#1D6FB4"),
    (0.34, -0.62, 0.22, 0.050, 4.0, 1.2, 0.012, 0.060, 0.26, 0.70, "#DDE0FF", "#2B57C4"),
    (0.52, -0.20, -0.16, 0.060, 3.4, 2.2, 0.050, 0.008, 0.30, 0.62, "#F7EEFF", "#4A4CC6"),
    (0.74, -0.62, 0.20, 0.050, 3.9, 0.6, 0.008, 0.050, 0.24, 0.66, "#FFF6EF", "#3B3AAE"),
    (0.80, -0.12, -0.10, 0.040, 4.4, 3.2, 0.030, 0.010, 0.20, 0.50, "#D8F1F4", "#1C7F98"),
]
SKY = {"light": ("#A9CFF9", "#C9C3F5"), "dark": ("#103A68", "#17133F")}


def rgb(code):
    return [int(code[i:i + 2], 16) for i in (1, 3, 5)]


def smooth(x):
    x = min(max(x, 0.0), 1.0)
    return x * x * (3 - 2 * x)


@functools.lru_cache(None)
def wallpaper(width, height, mode, strength=1.0):
    """Its three channels. Computed on a coarse grid: everything in it is soft."""
    step = 5
    w, h = width // step + 2, height // step + 2
    veils = [(*veil[:10], rgb(veil[10 if mode == "light" else 11])) for veil in VEILS]
    top, bottom = map(rgb, SKY[mode])
    rows = [[], [], []]
    # The same picture whatever the shape: it is centred on a height of two thirds.
    lift = (2 / 3 - height / width) / 2
    for y in range(h):
        v = y * step / width + lift
        for x in range(w):
            u = x * step / width
            t = smooth((u * 0.7 + v) / 1.3)
            c = [a + (b - a) * t for a, b in zip(top, bottom)]
            for start, slope, bend, swell, length, phase, left, right, reach, force, light in veils:
                wave = length * u + phase
                edge = start + slope * u + bend * u * u + swell * math.sin(wave)
                lean = slope + 2 * bend * u + swell * length * math.cos(wave)
                d = (v - edge) / math.sqrt(1 + lean * lean)
                soft = left + (right - left) * smooth(u)
                cover = smooth(d / soft + 0.5)
                if cover:
                    cover *= strength * force * math.exp(-max(d, 0.0) / reach * 2)
                    c = [a + (b - a) * cover for a, b in zip(c, light)]
            for row, value in zip(rows, c):
                row.append(value)
    channels = []
    for row in rows:
        grid = Image.new("F", (w, h))
        grid.putdata(row)
        full = grid.resize((w * step, h * step), Image.BICUBIC)
        channels.append(full.crop((0, 0, width, height)))
    return channels


# ---- Windows

def rounded(width, height, radius, extra='fill="#fff"', inset=0.0):
    return svg(width, height, f'<rect x="{inset}" y="{inset}" width="{width - 2 * inset}" '
               f'height="{height - 2 * inset}" rx="{radius - inset}" {extra}/>').getchannel("A")


def shadow(canvas, mask, at, blur, drop, opacity, mode):
    """The shadow of a shape: its mask, further down and out of focus."""
    pad = blur * 3
    spread = Image.new("L", (mask.width + 2 * pad, mask.height + 2 * pad))
    spread.paste(mask, (pad, pad))
    color = (4, 6, 24) if mode == "dark" else (38, 40, 104)
    over(canvas, color, spread.filter(ImageFilter.GaussianBlur(blur)), opacity,
         (at[0] - pad, at[1] - pad + drop))


def raw(scene, lang, theme, room=None):
    """A capture, in a window of the size `room` instead of that of the scene."""
    return Image.open(RAW / lang / theme / (named(scene, room) + ".png")).convert("RGBA")


def named(scene, room):
    return f"{scene}-{room[0]}x{room[1]}" if room else scene


def window(canvas, wall, picture, at, width, mode):
    """Sets a captured window on the canvas, with its corners, its edge and its shadow."""
    x, y = at
    height = round(picture.height * width / picture.width)
    unit = 2 * width / picture.width  # a pixel of Windows at zoom 1
    mask = rounded(width, height, 8 * unit)
    for blur, drop, opacity in ((44, 30, 0.62), (12, 7, 0.38), (1.5, 1, 0.30)):
        opacity *= 1.0 if mode == "dark" else 0.55
        shadow(canvas, mask, at, max(1, round(blur * unit)), round(drop * unit), opacity, mode)
    # Captures are translucent and premultiplied: the wallpaper, out of focus, is added to them.
    picture = picture.resize((width, height), Image.LANCZOS)
    alpha = picture.getchannel("A")
    small = (max(2, canvas[0].width // 60), max(2, canvas[0].height // 60))
    content = []
    for channel, own in zip(wall, picture.split()):
        behind = channel.resize(small, Image.BOX).resize(channel.size, Image.BICUBIC)
        behind = behind.crop((x, y, x + width, y + height))
        content.append(calc(lambda a: a["float"](a["o"]) + a["b"] * (255 - a["a"]) / 255,
                            o=own, b=behind, a=alpha))
    over(canvas, content, mask, at=at)
    ring = rounded(width, height, 8 * unit, f'fill="none" stroke="#fff" stroke-width="{unit}"', unit / 2)
    over(canvas, *(((255,) * 3, ring, 0.16) if mode == "dark" else ((20, 24, 60), ring, 0.14)), at)


# ---- Pictures

def sheet(width, height, mode, strength=1.0):
    wall = wallpaper(width, height, mode, strength)
    return [channel.copy() for channel in wall], wall


def save(canvas, name, shown=880):
    """Rounds the corners of the picture and writes it, as good as 350 KB allow.
    `shown` is its width on the page: the corners are the same there for all."""
    picture = flat(canvas)
    picture.putalpha(rounded(*picture.size, 10 * picture.width / shown))
    for quality in range(96, 79, -2):
        file = io.BytesIO()
        picture.save(file, "WEBP", quality=quality, method=6)
        if file.tell() < 345_000:
            break
    (OUT / f"{name}.webp").write_bytes(file.getvalue())
    print(f"{name}.webp  {picture.width}x{picture.height}  q{quality}  {file.tell() // 1000} KB")


# Name: scene, size of its window, points of it left out at the left.
# The cards are shown small, two side by side. Their windows are small too, and cut where
# something ends: at the edge of the sidebar, or between two rows.
HOME, ROOM, SIDEBAR = (1200, 800), (908, 640), 236
CARDS = {
    "photos": ("readme-photos", (1036, 620), SIDEBAR),
    "quick-look": ("readme-quick-look", (814, 628), 0),
    "split": ("readme-split", (1254, 720), SIDEBAR),
    "columns": ("readme-columns", (1074, 640), SIDEBAR),
    "search": ("readme-search", (772, 760), 0),
    "convert": ("readme-convert", (814, 606), 0),
    "space": ("readme-space", ROOM, 0),
    "details": ("readme-details", ROOM, 0),
}


def card(name, lang, mode):
    scene, room, hidden = CARDS[name]
    canvas, wall = sheet(1600, 1000, mode)
    left, right = 24 if hidden else 80, 1520
    zoom = (right - left) / (room[0] - hidden)
    width = round(room[0] * zoom)
    window(canvas, wall, raw(scene, lang, THEME[mode], room), (right - width, 80), width, mode)
    save(canvas, f"{name}-{lang}-{mode}", 420)


def hero(lang, mode):
    canvas, wall = sheet(2400, 1680, mode)
    window(canvas, wall, raw("readme-home", lang, THEME[mode], HOME), (160, 144), 2080, mode)
    save(canvas, f"hero-{lang}-{mode}")


# From day to night, in rows of three. A theme shows in what is selected: a picture, then a row.
THEMES = ["Atlas Day", "Atlas Rosé", "Atlas Nord", "Atlas Dracula", "Atlas Rosé Pine", "Atlas Ember"]
WORN = ["readme-photos", "readme-details"]


def slug(theme):
    return theme.lower().replace(" ", "-")


def themes(lang, mode):
    """The same window in several themes."""
    margin, gap, top = 110, 52, 122
    width = (2400 - 2 * margin - 2 * gap) // 3
    height = round(width * ROOM[1] / ROOM[0])
    canvas, wall = sheet(2400, 2 * (top + height) + gap, mode)
    for i, theme in enumerate(THEMES):
        at = (margin + i % 3 * (width + gap), top + i // 3 * (height + gap))
        window(canvas, wall, raw(WORN[i % 2], lang, slug(theme), ROOM), at, width, mode)
    save(canvas, f"themes-{lang}-{mode}")


# app_icon.rs: the shades of a folder in the drawings, and the colours offered (personalize.rs).
SHADES = ["#F2A520", "#D88210", "#FFE08C", "#FFC234", "#FFF1C6"]
HUES = [None, "#0A84FF", "#AF52DE", "#FF2D55", "#FF3B30", "#FF9500", "#34C759", "#30B0C7", "#8E8E93"]


def app_icon(name, edge, color=None):
    if name == "atlas":
        art = Image.open(ASSETS / "icons/atlas-app-icon.png").convert("RGBA")
        return art.resize((edge, edge), Image.LANCZOS)
    code = (ASSETS / f"icons/app/{name}.svg").read_text()
    if color:
        hue, light, vivid = colorsys.rgb_to_hls(*(c / 255 for c in rgb(color)))
        light = min(max(light, 0.26), 0.74)
        lit = [light * 0.86, light * 0.68, *(light + (1 - light) * k for k in (0.34, 0.06, 0.72))]
        for old, new in zip(SHADES, lit):
            parts = (round(c * 255) for c in colorsys.hls_to_rgb(hue, new, vivid))
            code = code.replace(old, "#%02X%02X%02X" % tuple(parts))
    return svg(edge, edge, code.replace("<svg ", '<svg width="100%" height="100%" ', 1))


def stand(canvas, art, x, ground, mode, foot=None):
    """Stands a drawing on the ground, centred on `x`. `foot`: where its base is, in 256ths."""
    left, _, right, bottom = art.getbbox()
    k = art.width / 256
    at = (round(x - (left + right) / 2), ground - (round(foot * k) if foot else bottom))
    alpha, deep = art.getchannel("A"), 1.0 if mode == "dark" else 0.6
    shadow(canvas, alpha, at, round(24 * k), round(20 * k), 0.42 * deep, mode)
    # What touches the ground: the lowest tenth.
    base = round(foot * k) if foot else bottom
    left, _, right, _ = art.crop((0, base - art.height // 26, art.width, base)).getbbox()
    wide, high = round((right - left) * 0.96), round(12 * k)
    base = svg(wide, high, f'<ellipse cx="{wide / 2}" cy="{high / 2}" rx="{wide / 2}" ry="{high / 2}"/>')
    place = (round(x - wide / 2), ground - high // 2)
    for blur, drop, opacity in ((9, 6, 0.75), (3, 1, 0.70)):
        shadow(canvas, base.getchannel("A"), place, max(1, round(blur * k)), round(drop * k), opacity * deep, mode)
    over(canvas, art.split()[:3], alpha, at=at)


def icon_names(lang):
    text = (ROOT / f"crates/atlas-ui/locales/{lang}.yml").read_text()
    return re.findall(r'^"?app_icon_(\w+)"?: "(.*)"$', text, re.M)


def icons(lang, mode):
    canvas, _ = sheet(2000, 1240, mode, 0.5)
    order = ["atlas", "folder", "open", "tabs", "compass", "globe", "drawer", "map"]
    names, labels = dict(icon_names(lang)), ""
    for i, name in enumerate(order):
        x, ground = 313 + 458 * (i % 4), 392 + 420 * (i // 4)
        # The original is a tile and fills its square, the others are wider than high.
        art = app_icon(name, 264 if name == "atlas" else 328)
        stand(canvas, art, x, ground, mode, 216 if name == "compass" else None)
        labels += f'<text x="{x}" y="{ground + 84}">{names[name]}</text>'
    for i, color in enumerate(HUES):
        x = 1000 + 146 * (i - (len(HUES) - 1) / 2)
        stand(canvas, app_icon("folder", 108, color), x, 1106, mode)
    text = svg(2000, 1240, f'<g font-size="34" font-weight="500" text-anchor="middle">{labels}</g>')
    over(canvas, (245, 245, 247) if mode == "dark" else (29, 29, 31), text.getchannel("A"))
    save(canvas, f"icons-{lang}-{mode}")


# From the back to the front.
PAGES = {"profile": ((798, 90), 1122), "theme": ((80, 90), 1122), "icon": ((420, 680), 1160)}


def installer(lang, mode):
    canvas, wall = sheet(2000, 1569, mode)
    for page, (at, width) in PAGES.items():
        window(canvas, wall, raw(f"setup-{page}", lang, THEME[mode]), at, width, mode)
    save(canvas, f"installer-{lang}-{mode}")


DOWNLOAD = {"en": "Download for Windows", "fr": "Télécharger pour Windows"}


def download(lang):
    """Shown a third of this size, on white as on dark."""
    text = f'<text x="150" y="98" font-size="54" font-weight="600" letter-spacing="-0.6" fill="#fff">{DOWNLOAD[lang]}</text>'
    width = svg(1200, 156, text).getbbox()[2] + 66
    panes = "".join(f'<rect x="{x}" y="{y}" width="26" height="26" rx="3"/>' for x in (66, 96) for y in (50, 80))
    picture = svg(width, 156, f'<rect width="{width}" height="156" rx="78" fill="#0A84FF"/>'
                  f'<g fill="#fff">{panes}</g>{text}')
    picture.save(OUT / f"download-{lang}.webp", "WEBP", lossless=True, method=6)
    print(f"download-{lang}.webp  {picture.width}x{picture.height}")


def shoot():
    """Has the app draw every scene again."""
    rooms = {HOME: ["readme-home"], None: [f"setup-{page}" for page in PAGES]}
    for scene, room, _ in [*CARDS.values(), *((scene, ROOM, 0) for scene in WORN)]:
        if scene not in rooms.setdefault(room, []):
            rooms[room].append(scene)
    (ROOT / "target/readme").mkdir(parents=True, exist_ok=True)
    for lang in DOWNLOAD:
        # The app writes its sample files there once: a new folder never shows old ones.
        work = pathlib.Path(tempfile.mkdtemp(prefix=f"shots-{lang}-", dir=ROOT / "target/readme"))
        for theme in [*THEMES, "Atlas Night"]:
            whole = slug(theme) in THEME.values()
            for room, scenes in (rooms if whole else {ROOM: WORN}).items():
                photograph(work, lang, theme, room, scenes)


def photograph(work, lang, theme, room, scenes):
    env = {**os.environ, "ATLAS_SHOTS_LANGUAGE": lang, "ATLAS_SHOTS_THEMES": theme}
    if room:
        env["ATLAS_SHOTS_SIZE"] = "%dx%d" % room
    kept = RAW / lang / slug(theme)
    subprocess.run([ROOT / "target/debug/examples/ui_shots", work, *scenes], env=env, check=True)
    kept.mkdir(parents=True, exist_ok=True)
    for scene in scenes:
        (work / f"{scene}-{slug(theme)}.png").replace(kept / f"{named(scene, room)}.png")


def main(names):
    if "--shoot" in names:
        names.remove("--shoot")
        shoot()
    OUT.mkdir(parents=True, exist_ok=True)
    drawn = {"hero": hero, "themes": themes, "icons": icons, "installer": installer}
    for name in names or [*drawn, *CARDS, "download"]:
        for lang in DOWNLOAD:
            if name == "download":
                download(lang)
                continue
            for mode in THEME:
                drawn[name](lang, mode) if name in drawn else card(name, lang, mode)


if __name__ == "__main__":
    main(sys.argv[1:])
