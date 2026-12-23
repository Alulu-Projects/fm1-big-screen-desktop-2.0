# make.py: draws the 13 guitar pictures (our own drawings: no brand logos, no copied headstocks) as SVG, then
# rasterizes each to 64x128 RGBA (guitar_NN.rgba, included in the app) and a contact sheet to check them.
# Run: python assets/guitars/make.py   (needs cairosvg + Pillow)
import io, os
import cairosvg
from PIL import Image
D = os.path.dirname(os.path.abspath(__file__))

BODY = {
 "offset": "M 40,108 C 38,100 33,90 26,89 C 18,88 15,97 18,108 C 21,120 14,128 12,142 C 8,169 25,196 50,196 C 76,196 92,170 88,146 C 86,132 80,124 82,114 C 84,104 80,97 74,98 C 67,99 63,106 60,110 Z",
 "tele":   "M 42,104 C 30,101 19,104 17,116 C 15,130 21,137 17,151 C 11,177 27,196 50,196 C 74,196 90,177 86,153 C 84,141 85,132 80,125 C 75,119 68,123 62,116 L 59,104 Z",
 "single": "M 43,104 C 29,100 18,108 18,122 C 18,134 24,139 20,151 C 14,175 28,196 50,196 C 74,196 88,178 84,154 C 82,142 80,134 84,124 C 86,115 82,107 76,109 C 70,111 66,118 60,116 L 57,104 Z",
 "semi":   "M 42,108 C 38,100 30,96 24,98 C 14,100 11,112 15,122 C 19,132 9,139 9,155 C 9,181 28,197 50,197 C 72,197 91,181 91,155 C 91,139 81,132 85,122 C 89,112 86,100 76,98 C 70,96 62,100 58,108 Z",
 "hollow": "M 42,103 C 26,99 12,108 12,123 C 12,135 19,140 14,152 C 7,177 24,197 50,197 C 76,197 93,178 89,154 C 87,142 85,134 89,124 C 91,114 86,106 79,108 C 72,110 67,117 60,115 L 58,103 Z",
 "rick":   "M 42,108 C 38,98 30,90 19,85 C 22,96 18,104 16,112 C 14,124 12,134 12,150 C 12,178 28,196 50,196 C 74,196 90,178 88,150 C 88,134 85,120 83,108 C 81,98 85,92 90,87 C 75,90 64,98 58,108 Z",
 "explorer": "M 44,101 L 27,111 L 9,186 L 40,177 L 55,197 L 95,171 L 75,139 L 93,104 L 58,99 Z",
 "horns": "M 42,108 C 38,100 31,92 22,90 C 24,98 19,106 17,116 C 15,126 21,132 17,146 C 12,170 26,196 50,196 C 74,196 88,170 83,146 C 79,132 85,126 83,116 C 81,106 76,98 78,90 C 69,92 62,100 58,108 Z",
 "classical": "M 50,96 C 31,96 23,104 23,118 C 23,130 31,133 31,140 C 31,146 14,152 14,170 C 14,188 30,198 50,198 C 70,198 86,188 86,170 C 86,152 69,146 69,140 C 69,133 77,130 77,118 C 77,104 69,96 50,96 Z",
}
GUARD = {  # a pickguard over part of the body (offset and tele)
 "offset": "M 40,112 C 30,112 24,122 26,136 C 28,150 22,160 30,172 C 38,182 52,176 58,170 L 66,150 C 72,140 70,124 62,114 Z",
 "tele":   "M 44,110 C 34,110 28,118 30,130 C 32,140 28,150 34,158 L 56,158 L 60,118 C 58,112 50,110 44,110 Z",
}
# (name, shape, body fill (colour or gradient id), guard colour or None, neck colour, left-handed, extras)
G = [
 ("Jimmy",   "offset",   "#f2efe6", "#f9f9f6", "#5a3a22", True,  ""),
 ("Carlos",  "single",   "url(#amber)", None,  "#4a2e1c", False, "humb"),
 ("Jeff",    "offset",   "#b9d4c2", "#f4f4ef", "#d9b87c", False, ""),
 ("George",  "rick",     "url(#fireglo)", "#f4f4ef", "#4a2e1c", False, "slash twelve"),
 ("Keith",   "tele",     "#e3b453", "#151515", "#d9b87c", False, "tele"),
 ("Page",    "single",   "url(#cherry)", "#f1e3c3", "#4a2e1c", False, "humb"),
 ("Edge",    "explorer", "#e2c48c", None,      "#4a2e1c", False, "humb"),
 ("Buddy",   "offset",   "url(#sunburst)", "#f4f4ef", "#d9b87c", False, ""),
 ("Chuck",   "hollow",   "url(#natural)", None, "#4a2e1c", False, "fholes humb"),
 ("Eric",    "offset",   "#1b1b1d", "#f4f4ef", "#d9b87c", False, ""),
 ("Stevie",  "offset",   "url(#darkburst)", "#141414", "#5a3a22", False, "worn"),
 ("Segovia", "classical", "url(#spruce)", None, "#3a2416", False, "hole"),
 ("B.B.",    "semi",     "#141416", None,      "#3a2416", False, "fholes humb gold"),
 ("Pete",    "horns",    "#9b1b14", "#141414", "#3a2416", False, "humb"),
]
DEFS = """<defs>
<radialGradient id="sunburst" cx="50%" cy="60%" r="60%"><stop offset="0" stop-color="#f2c14e"/><stop offset=".55" stop-color="#b8611d"/><stop offset="1" stop-color="#2a140a"/></radialGradient>
<radialGradient id="darkburst" cx="50%" cy="60%" r="60%"><stop offset="0" stop-color="#d79a3a"/><stop offset=".45" stop-color="#7a3512"/><stop offset="1" stop-color="#120804"/></radialGradient>
<radialGradient id="cherry" cx="50%" cy="60%" r="60%"><stop offset="0" stop-color="#f3c25a"/><stop offset=".6" stop-color="#c2401f"/><stop offset="1" stop-color="#5a0f0a"/></radialGradient>
<radialGradient id="fireglo" cx="50%" cy="60%" r="60%"><stop offset="0" stop-color="#f6d27a"/><stop offset=".5" stop-color="#d23a1c"/><stop offset="1" stop-color="#6a0d08"/></radialGradient>
<radialGradient id="amber" cx="50%" cy="60%" r="60%"><stop offset="0" stop-color="#f6c66a"/><stop offset="1" stop-color="#a8621c"/></radialGradient>
<radialGradient id="natural" cx="50%" cy="60%" r="60%"><stop offset="0" stop-color="#f0c98a"/><stop offset=".7" stop-color="#b56a28"/><stop offset="1" stop-color="#4c2410"/></radialGradient>
<radialGradient id="spruce" cx="50%" cy="60%" r="65%"><stop offset="0" stop-color="#f1d49b"/><stop offset="1" stop-color="#c89550"/></radialGradient>
</defs>"""

def svg(name, shape, fill, guard, neck, lefty, extra):
    gold = "gold" in extra
    hw = "#d6b04a" if gold else "#c9ccd1"
    s = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 200" width="100" height="200">{DEFS}']
    s.append('<g transform="translate(100,0) scale(-1,1)">' if lefty else '<g>')
    # the headstock: our own simple shapes (a paddle; slotted and wide on the classical)
    if shape == "classical":
        s.append(f'<path d="M 41,4 L 59,4 L 58,30 L 42,30 Z" fill="{neck}" stroke="#111" stroke-width="1"/>')
        s.append('<rect x="45" y="8" width="3" height="18" fill="#111"/><rect x="52" y="8" width="3" height="18" fill="#111"/>')
        for y in (10, 16, 22):
            s.append(f'<circle cx="39" cy="{y}" r="2" fill="{hw}"/><circle cx="61" cy="{y}" r="2" fill="{hw}"/>')
    elif shape in ("offset", "tele"):
        s.append(f'<path d="M 45,30 L 45,6 C 46,2 52,1 56,4 C 60,7 58,12 57,18 L 55,30 Z" fill="{neck}" stroke="#111" stroke-width="1"/>')
        for i in range(6):
            s.append(f'<circle cx="{56.5 - i * 0.4}" cy="{7 + i * 3.6}" r="1.5" fill="{hw}"/>')
    else:
        s.append(f'<path d="M 44,30 L 41,8 C 44,3 56,3 59,8 L 56,30 Z" fill="{"#1a1a1a" if shape != "explorer" else neck}" stroke="#111" stroke-width="1"/>')
        for y in (11, 18, 25):
            s.append(f'<circle cx="40" cy="{y}" r="1.7" fill="{hw}"/><circle cx="60" cy="{y}" r="1.7" fill="{hw}"/>')
    # the neck and its frets
    w = 6 if shape == "classical" else 5
    s.append(f'<rect x="{50 - w}" y="28" width="{2 * w}" height="{92 if shape != "classical" else 70}" fill="{neck}" stroke="#111" stroke-width=".8"/>')
    for i in range(12):
        y = 31 + i * 6.2
        if y < (118 if shape != "classical" else 96):
            s.append(f'<line x1="{50 - w}" y1="{y:.1f}" x2="{50 + w}" y2="{y:.1f}" stroke="#d8d8d8" stroke-width=".6"/>')
    # the body
    s.append(f'<path d="{BODY[shape]}" fill="{fill}" stroke="#0b0b0b" stroke-width="1.6"/>')
    if shape == "classical":
        s.append('<path d="M 43,96 L 57,96 L 57,118 L 43,118 Z" fill="#3a2416"/>')
    else:
        s.append(f'<rect x="{50 - w}" y="96" width="{2 * w}" height="24" fill="{neck}"/>')
    if "worn" in extra:
        s.append('<ellipse cx="62" cy="160" rx="11" ry="8" fill="#c6a06a" opacity=".55"/>')
    if guard and shape in GUARD:
        s.append(f'<path d="{GUARD[shape]}" fill="{guard}" stroke="#222" stroke-width=".6"/>')
    elif guard and shape in ("rick", "single", "horns"):
        s.append(f'<path d="M 58,120 C 70,124 72,150 62,168 L 58,150 Z" fill="{guard}" stroke="#222" stroke-width=".5"/>')
    if "fholes" in extra:
        for x, m in ((27, 1), (73, -1)):
            s.append(f'<path d="M {x},130 C {x + 4 * m},140 {x - 4 * m},158 {x},170" fill="none" stroke="#0b0b0b" stroke-width="2.4"/>')
            s.append(f'<circle cx="{x}" cy="130" r="1.8" fill="#0b0b0b"/><circle cx="{x}" cy="170" r="1.8" fill="#0b0b0b"/>')
    if "hole" in extra:
        s.append('<circle cx="50" cy="140" r="11" fill="none" stroke="#5a3418" stroke-width="3"/><circle cx="50" cy="140" r="8" fill="#140a04"/>')
    if "slash" in extra:
        s.append('<path d="M 28,124 C 34,130 30,142 26,146" fill="none" stroke="#111" stroke-width="2.5"/>')
    # pickups
    if "humb" in extra:
        for y in (128, 152):
            s.append(f'<rect x="40" y="{y}" width="20" height="10" rx="2" fill="{hw if gold else "#1a1a1a"}" stroke="#555" stroke-width=".6"/>')
    elif "tele" in extra:
        s.append(f'<rect x="43" y="124" width="14" height="7" rx="3" fill="{hw}"/><rect x="40" y="160" width="20" height="12" fill="{hw}"/><rect x="44" y="163" width="12" height="5" fill="#111"/>')
    elif shape == "offset":
        for y, sl in ((126, 0), (140, 0), (156, 4)):
            s.append(f'<rect x="43" y="{y}" width="14" height="6" rx="3" fill="#f6f6f2" stroke="#444" stroke-width=".5" transform="rotate({-sl} 50 {y + 3})"/>')
    elif shape == "rick":
        for y in (130, 154):
            s.append(f'<rect x="42" y="{y}" width="16" height="7" fill="#e4e4e4" stroke="#444" stroke-width=".5"/>')
    elif shape == "explorer":
        pass
    # bridge and strings
    by = 182 if shape == "classical" else 172
    s.append(f'<rect x="40" y="{by}" width="20" height="{6 if shape == "classical" else 5}" fill="{"#3a2416" if shape == "classical" else hw}"/>')
    n = 12 if "twelve" in extra else 6
    for i in range(n):
        x = 50 - w + 1 + i * (2 * w - 2) / (n - 1)
        s.append(f'<line x1="{x:.2f}" y1="28" x2="{40 + 1 + i * 18 / (n - 1):.2f}" y2="{by + 2}" stroke="#eeeeee" stroke-width="{.35 if n == 12 else .5}"/>')
    # knobs
    if shape != "classical":
        for x, y in ((66, 166), (72, 176), (60, 182)):
            s.append(f'<circle cx="{x}" cy="{y}" r="2.6" fill="{hw}" stroke="#333" stroke-width=".4"/>')
    s.append('</g></svg>')
    return "".join(s)

sheet = Image.new("RGBA", (len(G) * 110, 230), (28, 28, 28, 255))
for i, g in enumerate(G):
    t = svg(*g)
    open(f"{D}/guitar_{i:02d}.svg", "w").write(t)
    big = Image.open(io.BytesIO(cairosvg.svg2png(bytestring=t.encode(), output_width=100, output_height=200))).convert("RGBA")
    sheet.alpha_composite(big, (i * 110 + 5, 15))
    small = Image.open(io.BytesIO(cairosvg.svg2png(bytestring=t.encode(), output_width=64, output_height=128))).convert("RGBA")
    open(f"{D}/guitar_{i:02d}.rgba", "wb").write(small.tobytes())
sheet.save(f"{D}/sheet.png")
print("ok")
