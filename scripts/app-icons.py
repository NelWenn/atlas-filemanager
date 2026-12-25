#!/usr/bin/env python3
"""Draw the icons Atlas can wear (original artwork, Windows style: a real object, no plate behind).

Usage: python3 scripts/app-icons.py
Writes crates/atlas-ui/assets/icons/app/<name>.svg, a <name>-small.svg for 32 px and less with
its edges on the pixel grid, and packaging/windows/setup.ico (needs the `resvg` CLI and Pillow).
The app draws them itself (app_icon.rs), after swapping the five folder shades for another colour.
"""
import io
import pathlib
import subprocess

from PIL import Image

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/atlas-ui/assets/icons/app"
SETUP = ROOT / "packaging/windows/setup.ico"

# The five shades of the folder: the app swaps exactly these for another colour.
B1, B2, F1, F2, HI = "#F2A520", "#D88210", "#FFE08C", "#FFC234", "#FFF1C6"

def grad(i, a, b, x2=0, y2=1):
    return f'<linearGradient id="{i}" x1="0" y1="0" x2="{x2}" y2="{y2}"><stop offset="0" stop-color="{a}"/><stop offset="1" stop-color="{b}"/></linearGradient>'
DEFS = {"back": grad("back", B1, B2), "front": grad("front", F1, F2, .25), "paper": grad("paper", "#FFFFFF", "#E3E9F1"),
        "blue": grad("blue", "#4CC2FF", "#0067C0", .3), "deep": grad("deep", "#2B88D8", "#004E9A", .3),
        "steel": grad("steel", "#F4F7FB", "#C3CEDB", .2), "steel2": grad("steel2", "#AEBBCB", "#8796AA", .1)}
def svg(body, defs=""):
    used = "".join(g for n, g in DEFS.items() if f"url(#{n})" in body)
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><defs>{used}{defs}</defs>{body}</svg>\n'

# Large: 8..248. Small: edges on the 16 px grid, so that 16 and 32 px stay sharp.
def back(s):
    return ('<path d="M16 64 a16 16 0 0 1 16-16 h56 c7 0 12 2 16 7 l9 9 h111 a16 16 0 0 1 16 16 v112 a16 16 0 0 1-16 16 H32 a16 16 0 0 1-16-16 z" fill="url(#back)"/>' if s else
            '<path d="M8 58 a14 14 0 0 1 14-14 h64 c6 0 10 2 14 6 l14 14 c3 3 7 5 11 5 h109 a14 14 0 0 1 14 14 v119 a14 14 0 0 1-14 14 H22 a14 14 0 0 1-14-14 z" fill="url(#back)"/>')
def front(s, y=None):
    if s:
        y = y or 96
        return f'<rect x="16" y="{y}" width="224" height="{208-y}" rx="14" fill="url(#front)"/>'
    y = y or 91
    return (f'<rect x="8" y="{y}" width="240" height="{216-y}" rx="14" fill="url(#front)"/>'
            f'<path d="M9.500 {y+14} a12.500 12.500 0 0 1 12.500-12.500 h212 a12.500 12.500 0 0 1 12.500 12.500" fill="none" stroke="{HI}" stroke-width="3"/>')
def paper(s):
    return '<rect x="32" y="80" width="192" height="40" fill="#fff"/>' if s else '<rect x="24" y="71" width="208" height="60" rx="8" fill="url(#paper)"/>'

def folder(s): return svg(back(s)+paper(s)+front(s))
def open_(s):
    if s:
        return svg(back(s)+'<rect x="48" y="64" width="128" height="80" fill="#fff"/><rect x="64" y="80" width="64" height="16" fill="#2B88D8"/>'
            '<path d="M52 112 h188 a12 12 0 0 1 11.600 15 l-18 70 a15 15 0 0 1-14.500 11 H18 a12 12 0 0 1-11.600-15 l18-70 a15 15 0 0 1 14.500-11 z" fill="url(#front)"/>')
    return svg(back(s)
        + '<g transform="rotate(-4 120 150)"><rect x="42" y="54" width="156" height="120" rx="8" fill="url(#paper)"/><rect x="58" y="71" width="72" height="8" rx="4" fill="#0078D4"/><rect x="58" y="87" width="118" height="8" rx="4" fill="#B9C6D6"/></g>'
        + '<path d="M51 104 h185 a13 13 0 0 1 12.600 16.300 l-23 84 a16 16 0 0 1-15.500 11.700 H21 a13 13 0 0 1-12.600-16.300 l24-84 a16 16 0 0 1 15.600-11.700 z" fill="url(#front)"/>'
        + f'<path d="M34.500 116 a14 14 0 0 1 14-10.500 h187 a11.500 11.500 0 0 1 11 9" fill="none" stroke="{HI}" stroke-width="3" stroke-linecap="round"/>')
def compass(s):
    if s:
        return svg(back(s)+paper(s)+front(s)+'<circle cx="172" cy="172" r="76" fill="#0B5CAD"/><circle cx="172" cy="172" r="54" fill="#fff"/>'
            '<g transform="translate(172 172) rotate(40)"><path d="M0-50 L20 0 H-20 z" fill="#E8372C"/><path d="M0 50 L20 0 H-20 z" fill="#4A5A6E"/></g>')
    return svg(back(s)+paper(s)+front(s)+
        '<g transform="translate(186 174)"><circle r="60" fill="url(#deep)"/><circle r="47" fill="url(#paper)"/><g fill="#9AA9BB"><rect x="-2.500" y="-43" width="5" height="9" rx="2"/><rect x="-2.500" y="34" width="5" height="9" rx="2"/><rect x="-43" y="-2.500" width="9" height="5" rx="2"/><rect x="34" y="-2.500" width="9" height="5" rx="2"/></g>'
        '<g transform="rotate(40)"><path d="M0-37 L11.500 0 H-11.500 z" fill="#E8372C"/><path d="M0 37 L11.500 0 H-11.500 z" fill="#5B6B7F"/></g><circle r="5" fill="#fff"/></g>')
LAND = ('<path d="M-76-14 c8-34 40-54 66-52 c12 1 8 14-4 19 c-11 5-6 14 5 14 c13 0 11 17-2 21 c-14 4-21 12-23 23 c-3 13-15 9-21-2 c-6-11-17-11-21-23 z" fill="#6CCB5F"/>'
        '<path d="M22-46 c14-10 34-2 45 12 c12 17 13 44 4 54 c-9 9-21 2-23-9 c-2-10-12-8-20-14 c-11-9-18-32-6-43 z" fill="#6CCB5F"/>')
def globe(s):
    if s:
        return svg(back(s)+'<circle cx="136" cy="96" r="80" fill="#1A86DD"/><path d="M72 88 c4-32 28-50 56-48 v24 h-16 v24 h-16 v24 H72 z M152 48 c30 6 50 24 56 48 v16 h-40 V88 h-16 z" fill="#6CCB5F"/>'+front(s, 112))
    return svg(back(s)+f'<g transform="translate(128 96)"><circle r="76" fill="url(#blue)"/><clipPath id="g"><circle r="76"/></clipPath><g clip-path="url(#g)">{LAND}</g></g>'+front(s, 112))
def tabs(s):
    if s:
        return svg('<path d="M16 48 h64 v32 H16 z" fill="#E8372C"/><path d="M96 48 h64 v32 H96 z" fill="#2B88D8"/><path d="M176 48 h64 v32 h-64 z" fill="#3FA34D"/><rect x="16" y="64" width="224" height="48" rx="8" fill="url(#back)"/><rect x="32" y="80" width="192" height="40" fill="#fff"/>'+front(s))
    def t(x, i):
        return f'<path d="M{x} 52 a10 10 0 0 1 10-10 h46 a10 10 0 0 1 10 10 v60 h-66 z" fill="url(#t{i})"/>'
    d = grad("t0","#FF7A6B","#D9281C")+grad("t1","#4CC2FF","#0F6CBD")+grad("t2","#7BD36B","#2E8B3D")
    return svg(t(18, 0) + t(95, 1) + t(172, 2)+'<rect x="8" y="66" width="240" height="150" rx="14" fill="url(#back)"/>'+
        '<rect x="24" y="78" width="208" height="50" rx="8" fill="url(#paper)"/>'+front(s, 96), d)
def drawer(s):
    if s:
        return svg('<path d="M48 32 h72 l16 16 h72 v80 H48 z" fill="url(#back)"/><path d="M48 80 h160 v48 H48 z" fill="url(#front)"/><rect x="16" y="112" width="224" height="112" rx="14" fill="#C3CEDB"/><rect x="16" y="112" width="224" height="16" fill="#8796AA"/><rect x="96" y="160" width="64" height="32" rx="6" fill="#0F6CBD"/>')
    return svg('<path d="M44 40 a12 12 0 0 1 12-12 h48 c5 0 9 2 12 5 l11 11 c3 3 6 4 10 4 h63 a12 12 0 0 1 12 12 v90 H44 z" fill="url(#back)"/>'
        '<rect x="56" y="58" width="144" height="60" rx="7" fill="url(#paper)"/>'
        f'<path d="M44 90 a12 12 0 0 1 12-12 h144 a12 12 0 0 1 12 12 v50 H44 z" fill="url(#front)"/><path d="M45.500 91 a11.500 11.500 0 0 1 11.500-11.500 h142 a11.500 11.500 0 0 1 11.500 11.500" fill="none" stroke="{HI}" stroke-width="3"/>'
        '<path d="M24 118 h208 l16 20 H8 z" fill="url(#steel2)"/><rect x="8" y="128" width="240" height="100" rx="14" fill="url(#steel)"/>'
        '<path d="M9.500 142 a12.500 12.500 0 0 1 12.500-12.500 h212 a12.500 12.500 0 0 1 12.500 12.500" fill="none" stroke="#fff" stroke-width="3"/>'
        '<rect x="88" y="158" width="80" height="34" rx="9" fill="url(#deep)"/><rect x="100" y="172" width="56" height="7" rx="3.500" fill="#fff" fill-opacity=".9"/>')
def map_(s):
    if s:
        return svg('<path d="M16 64 L80 48 V192 L16 208 z" fill="#4DB35B"/><path d="M80 48 L160 64 V208 L80 192 z" fill="#2B95E6"/><path d="M160 64 L240 48 V192 L160 208 z" fill="#F7B733"/>'
            '<path d="M160 160 C148 132 112 116 112 72 a48 48 0 0 1 96 0 C208 116 172 132 160 160 z" fill="#E8372C"/><circle cx="160" cy="72" r="18" fill="#fff"/>')
    p = [("M20 70 L88 46 V194 L20 218 z", "#7BD36B", "#3FA34D"), ("M88 46 L168 70 V218 L88 194 z", "#4CC2FF", "#1586DB"), ("M168 70 L236 46 V194 L168 218 z", "#FFD85F", "#F0A41E")]
    defs = "".join(grad(f"m{i}", a, b, .2) for i,(_,a,b) in enumerate(p))
    body = "".join(f'<path d="{d}" fill="url(#m{i})" stroke="url(#m{i})" stroke-width="14" stroke-linejoin="round"/>' for i,(d,_,_) in enumerate(p))
    body += '<path d="M46 178 C66 134 94 156 112 138 S146 128 160 120" fill="none" stroke="#fff" stroke-width="9" stroke-linecap="round" stroke-dasharray="1 17"/>'
    return svg(body+'<ellipse cx="176" cy="133" rx="16" ry="5" fill="#0A2A4A" opacity=".22"/><g transform="translate(176 72)"><path d="M0 60 C-10 42-37 26-37-4 a37 37 0 0 1 74 0 C37 26 10 42 0 60 z" fill="url(#pin)"/><circle cy="-4" r="14" fill="#fff"/></g>', defs+grad("pin","#FF6A5C","#D4261A",.3))

ICONS = {"folder": folder, "open": open_, "tabs": tabs, "compass": compass, "globe": globe, "drawer": drawer, "map": map_}


def setup(small):
    """The installer: the folder, and an arrow going down into it."""
    arrow = ('<circle cx="172" cy="172" r="76" fill="#0B5CAD"/><path d="M172 124 V204 M136 172 L172 208 L208 172" '
             'fill="none" stroke="#fff" stroke-width="26"/>' if small else
             '<g transform="translate(186 174)"><circle r="60" fill="url(#blue)"/><path d="M0-30 V26 M-25 3 L0 28 L25 3" '
             'fill="none" stroke="#fff" stroke-width="13" stroke-linecap="round" stroke-linejoin="round"/></g>')
    return svg(back(small) + paper(small) + front(small) + arrow)


def picture(text, edge):
    png = subprocess.run(["resvg", "-w", str(edge), "-h", str(edge), "-", "-c"], input=text.encode(),
                         stdout=subprocess.PIPE, check=True).stdout
    return Image.open(io.BytesIO(png))


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for name, draw in ICONS.items():
        (OUT / f"{name}.svg").write_text(draw(False))
        (OUT / f"{name}-small.svg").write_text(draw(True))
    sizes = (256, 128, 64, 48, 40, 32, 24, 20, 16)
    frames = [picture(setup(edge <= 32), edge) for edge in sizes]
    frames[0].save(SETUP, sizes=[(edge, edge) for edge in sizes], append_images=frames[1:])
    print(f"{len(ICONS)} icons in {OUT.relative_to(ROOT)}, and {SETUP.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
