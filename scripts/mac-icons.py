#!/usr/bin/env python3
"""Draw the macOS-style file icons (original artwork) as SVG, then PNG via `resvg`.

Usage: python3 scripts/mac-icons.py
Needs the `resvg` CLI (`cargo install resvg`). Two drawings per type: a detailed one
for grid sizes and a simplified one for 16-32 px rows.
"""
import pathlib
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/atlas-ui/assets/icons/filetypes/mac"
FONTS = ROOT / "crates/atlas-ui/assets/fonts/geist"

DEFS = """
<linearGradient id="back" x1="0" y1="0" x2="0" y2="1">
  <stop offset="0" stop-color="#3E9BEA"/><stop offset="1" stop-color="#1B6FC9"/></linearGradient>
<linearGradient id="front" x1="0" y1="0" x2="0" y2="1">
  <stop offset="0" stop-color="#8AD2FF"/><stop offset=".45" stop-color="#4FB0FA"/>
  <stop offset="1" stop-color="#2388EE"/></linearGradient>
<linearGradient id="gloss" x1="0" y1="0" x2="0" y2="1">
  <stop offset="0" stop-color="#fff" stop-opacity=".38"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></linearGradient>
<linearGradient id="paper" x1="0" y1="0" x2="0" y2="1">
  <stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="#EEF2F7"/></linearGradient>
<linearGradient id="fold" x1="0" y1="1" x2="1" y2="0">
  <stop offset="0" stop-color="#FFFFFF"/><stop offset="1" stop-color="#D5DCE6"/></linearGradient>
<filter id="s1" x="-20%" y="-20%" width="140%" height="150%"><feGaussianBlur stdDeviation="9"/></filter>
<filter id="s2" x="-20%" y="-20%" width="140%" height="150%"><feGaussianBlur stdDeviation="5"/></filter>
"""


def grad(name, top, bottom):
    return (f'<linearGradient id="{name}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" '
            f'stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient>')


def svg(body, defs=""):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><defs>{DEFS}{defs}</defs>'
            f'{body}</svg>')


# ── Folder ───────────────────────────────────────────────────────────────────
BACK = ("M38 128 a38 38 0 0 1 38-38 h104 c14 0 24 5 33 15 l17 19 c6 7 13 10 23 10 h183 "
        "a38 38 0 0 1 38 38 v218 a38 38 0 0 1 -38 38 h-360 a38 38 0 0 1 -38-38 z")


def sheet(x, y, w, h, angle, lines):
    cx, cy = x + w / 2, y + h
    rows = "".join(
        f'<rect x="{x + 26}" y="{y + 28 + i * 24}" width="{lw}" height="9" rx="4.5" fill="#C9D3E0"/>'
        for i, lw in enumerate(lines))
    return (f'<g transform="rotate({angle} {cx} {cy})">'
            f'<rect x="{x}" y="{y + 5}" width="{w}" height="{h}" rx="18" fill="#0B3E77" opacity=".28" filter="url(#s2)"/>'
            f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="18" fill="url(#paper)"/>{rows}</g>')


def folder(papers):
    sheets = (sheet(92, 62, 232, 250, -5, (120, 168, 92)) + sheet(196, 78, 226, 240, 4, (150, 96))
              ) if papers else ""
    return svg(
        '<rect x="46" y="196" width="420" height="250" rx="40" fill="#0A3D7A" opacity=".30" filter="url(#s1)"/>'
        f'<path d="{BACK}" fill="url(#back)"/>'
        f'{sheets}'
        # Contact shadow the front flap casts on the sheets.
        '<rect x="30" y="172" width="452" height="60" rx="30" fill="#06315F" opacity=".28" filter="url(#s2)"/>'
        '<rect x="26" y="180" width="460" height="252" rx="42" fill="url(#front)"/>'
        '<rect x="26" y="180" width="460" height="120" rx="42" fill="url(#gloss)"/>'
        '<path d="M30 220 a38 38 0 0 1 38-38 h376 a38 38 0 0 1 38 38" fill="none" stroke="#fff" '
        'stroke-opacity=".75" stroke-width="4" stroke-linecap="round"/>'
        '<path d="M30 392 a38 38 0 0 0 38 38 h376 a38 38 0 0 0 38-38" fill="none" stroke="#0F5DB8" '
        'stroke-opacity=".35" stroke-width="4" stroke-linecap="round"/>')


def folder_small():
    back = ("M24 128 a48 48 0 0 1 48-48 h104 c18 0 30 7 41 19 l14 16 c7 8 15 11 27 11 h182 "
            "a48 48 0 0 1 48 48 v210 a48 48 0 0 1 -48 48 h-368 a48 48 0 0 1 -48-48 z")
    return svg(
        f'<path d="{back}" fill="url(#back)"/>'
        '<rect x="24" y="176" width="464" height="256" rx="46" fill="url(#front)"/>'
        '<path d="M34 214 a38 38 0 0 1 38-28 h368 a38 38 0 0 1 38 28" fill="none" stroke="#fff" '
        'stroke-opacity=".6" stroke-width="12" stroke-linecap="round"/>')


# ── Pages ────────────────────────────────────────────────────────────────────
def page(glyph, defs="", small=False):
    x0, y0, x1, y1, r, f = (84, 14, 428, 498, 40, 118) if small else (92, 26, 420, 480, 32, 96)
    outline = (f"M{x0} {y0 + r} a{r} {r} 0 0 1 {r}-{r} H{x1 - f} L{x1} {y0 + f} V{y1 - r} "
               f"a{r} {r} 0 0 1 -{r} {r} H{x0 + r} a{r} {r} 0 0 1 -{r}-{r} z")
    fold = (f"M{x1 - f} {y0} L{x1} {y0 + f} H{x1 - f + r * .7} a{r * .7} {r * .7} 0 0 1 -{r * .7}-{r * .7} z")
    edge, width = ("#6F7E93", 14) if small else ("#9FB0C6", 3)
    opacity = ".62" if small else ".55"
    shadow = "" if small else (
        f'<path d="{outline}" transform="translate(0 10)" fill="#12233B" opacity=".26" filter="url(#s1)"/>')
    return svg(
        f'{shadow}<path d="{outline}" fill="url(#paper)"/>{glyph}'
        f'<path d="{outline}" fill="none" stroke="{edge}" stroke-opacity="{opacity}" stroke-width="{width}" stroke-linejoin="round"/>'
        f'<path d="{fold}" fill="url(#fold)" stroke="{edge}" stroke-opacity="{opacity}" stroke-width="{width}" stroke-linejoin="round"/>',
        defs)


def lines(color="#C5CFDC", lead="#4C9BF5", x=140, y=168, step=40, count=6, h=14, w=232):
    out = [f'<rect x="{x}" y="{y}" width="{w * .55}" height="{h}" rx="{h / 2}" fill="{lead}"/>']
    for i in range(1, count):
        width = w * (.62 if i == count - 1 else 1)
        out.append(f'<rect x="{x}" y="{y + i * step}" width="{width}" height="{h}" rx="{h / 2}" fill="{color}"/>')
    return "".join(out)


NOTE = ('<path transform="translate({x} {y}) scale({s})" fill="url(#g)" d="M150 0 L60 20 a14 14 0 0 0 -11 14 V126 '
        'a40 34 -18 1 0 20 30 V66 l70-15 v56 a40 34 -18 1 0 20 30 V12 a12 12 0 0 0 -9-12 z"/>')


def types(small):
    s = small
    chart = ("".join(f'<rect x="{x}" y="{380 - h}" width="{w}" height="{h}" rx="{r}" fill="url(#g)" opacity="{o}"/>'
                     for x, h, w, r, o in (((146, 90, 58, 12, .55), (227, 150, 58, 12, .8), (308, 210, 58, 12, 1)) if s else
                                           ((156, 80, 48, 10, .5), (232, 134, 48, 10, .78), (308, 190, 48, 10, 1)))))
    grid_x, grid_y, gw, gh = (140, 190, 232, 220) if s else (148, 170, 216, 190)
    grid = (f'<rect x="{grid_x}" y="{grid_y}" width="{gw}" height="{gh}" rx="18" fill="url(#g)"/>'
            f'<rect x="{grid_x}" y="{grid_y}" width="{gw}" height="{gh / 4}" rx="18" fill="#0B6B35" opacity=".35"/>'
            + "".join(f'<rect x="{grid_x}" y="{grid_y + gh * i / 4 - 4}" width="{gw}" height="8" fill="#fff" opacity=".9"/>' for i in (1, 2, 3))
            + "".join(f'<rect x="{grid_x + gw * i / 3 - 4}" y="{grid_y}" width="8" height="{gh}" fill="#fff" opacity=".9"/>' for i in (1, 2)))
    px, py, pw, ph = (124, 176, 264, 216) if s else (128, 158, 256, 200)
    picture = (
        f'<clipPath id="c"><rect x="{px}" y="{py}" width="{pw}" height="{ph}" rx="20"/></clipPath>'
        f'<g clip-path="url(#c)"><rect x="{px}" y="{py}" width="{pw}" height="{ph}" fill="url(#sky)"/>'
        f'<circle cx="{px + pw * .74}" cy="{py + ph * .3}" r="{ph * .13}" fill="#FFE27A"/>'
        f'<path d="M{px - 10} {py + ph} L{px + pw * .34} {py + ph * .38} L{px + pw * .72} {py + ph} z" fill="#2E9B63"/>'
        f'<path d="M{px + pw * .38} {py + ph} L{px + pw * .7} {py + ph * .54} L{px + pw + 20} {py + ph} z" fill="#5CC98A"/></g>')
    play = (f'<rect x="{px}" y="{py + 6}" width="{pw}" height="{ph - 12}" rx="26" fill="url(#g)"/>'
            f'<path d="M{px + pw * .41} {py + ph * .3} v{ph * .4} a8 8 0 0 0 12 7 l{ph * .33} -{ph * .2} a8 8 0 0 0 0-14 '
            f'l-{ph * .33} -{ph * .2} a8 8 0 0 0 -12 7 z" fill="#fff"/>')
    stroke = 34 if s else 24
    cy = 296 if s else 262
    code = (f'<g fill="none" stroke="url(#g)" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round">'
            f'<path d="M204 {cy - 56} L144 {cy} L204 {cy + 56}"/><path d="M308 {cy - 56} L368 {cy} L308 {cy + 56}"/>'
            f'<path d="M278 {cy - 82} L234 {cy + 82}"/></g>')
    teeth = "".join(
        f'<rect x="{230 if i % 2 else 258}" y="{(26 if not s else 14) + i * 27}" width="24" height="16" rx="4" fill="#8D99AB"/>'
        for i in range(9))
    zipper = (f'<g>{teeth}<rect x="224" y="{272 if not s else 262}" width="64" height="104" rx="20" fill="url(#g)"/>'
              f'<rect x="242" y="{322 if not s else 312}" width="28" height="34" rx="9" fill="#fff" opacity=".92"/></g>')
    snake = (f'<text x="256" y="{350 if s else 312}" text-anchor="middle" font-family="Geist" font-weight="800" '
             f'font-size="{188 if s else 150}" fill="url(#g)">py</text>')
    band_x, band_w, band_y, band_h = (84, 344, 292, 122) if s else (92, 328, 300, 96)
    pdf = (lines(x=136, y=150, step=46, count=3, h=22, w=240, lead="#C5CFDC") if s else
           lines(y=150, step=36, count=4, lead="#C5CFDC")) + (
        f'<rect x="{band_x}" y="{band_y}" width="{band_w}" height="{band_h}" fill="url(#g)"/>'
        f'<text x="256" y="{band_y + band_h * .74}" text-anchor="middle" font-family="Geist" font-weight="800" '
        f'font-size="{96 if s else 72}" letter-spacing="4" fill="#fff">PDF</text>')

    def big(art, middle=262, scale=1.14):
        """On the large page the drawing sits a little lower than the page's own middle."""
        return art if s else (f'<g transform="translate(256 294) scale({scale}) '
                              f'translate(-256 -{middle})">{art}</g>')

    text = lines(x=136, y=186, step=52, count=5, h=24, w=240) if s else lines()
    return {
        "file": page("", small=s),
        "document": page(text, small=s),
        "pdf": page(pdf, grad("g", "#FF6B5E", "#D9281C"), s),
        "image": page(big(picture, 258, 1.03), grad("sky", "#9BDCFF", "#4AA8F5"), s),
        "audio": page(big(NOTE.format(x=142 if s else 164, y=176 if s else 164, s=1.32 if s else 1.08)),
                      grad("g", "#FF6AA0", "#F4245E"), s),
        "video": page(big(play, 258, 1.03), grad("g", "#A98BFF", "#6A45E8"), s),
        "code": page(big(code), grad("g", "#46B8FF", "#0A74E6"), s),
        "python": page(big(snake), grad("g", "#3E7FC1", "#F2C230"), s),
        "archive": page(zipper, grad("g", "#8E9BB0", "#5D6B82"), s),
        "presentation": page(big(chart, 285), grad("g", "#FFB255", "#F47A1C"), s),
        "spreadsheet": page(big(grid), grad("g", "#4CD07D", "#1E9C4E"), s),
    }


def main():
    art = {"folder": folder(True), "folder-small": folder_small(), "folder-empty": folder(False)}
    art.update(types(False))
    art.update({f"{name}-small": body for name, body in types(True).items()})
    (OUT / "src").mkdir(parents=True, exist_ok=True)
    for name, body in art.items():
        source = OUT / "src" / f"{name}.svg"
        source.write_text(body)
        edge = 128 if name.endswith("-small") else 512
        subprocess.run(["resvg", "-w", str(edge), "-h", str(edge), "--use-fonts-dir", str(FONTS),
                        str(source), str(OUT / f"{name}.png")], check=True)
    print(f"{len(art)} icons in {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
