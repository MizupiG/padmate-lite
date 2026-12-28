"""Render the Xbox-style controller illustration used by the Keys page.

The output is plain 24-bit BMP (580x400, logical pixels) which is embedded in
the executable with include_bytes!.  Every clickable control on the picture is
drawn here at a fixed position; keep these coordinates in sync with the hit
test in src/controller_view.rs.

Run:  python tools/make_controller.py
"""
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

W, H = 580, 400
S = 3  # supersampling factor
BG = (240, 240, 240)
FONT_BOLD = "C:/Windows/Fonts/segoeuib.ttf"

# Shared geometry (logical coordinates) -------------------------------------
FACE = {
    "south": ((410, 187), 16),
    "east": ((445, 152), 16),
    "west": ((375, 152), 16),
    "north": ((410, 117), 16),
}
FACE_COLORS = {
    "south": ((47, 163, 104), (30, 126, 79)),
    "east": ((217, 87, 87), (177, 62, 62)),
    "west": ((63, 126, 219), (42, 95, 180)),
    "north": ((224, 165, 38), (186, 129, 16)),
}
TRIGGERS = {"lt": (94, 16, 176, 68), "rt": (404, 16, 486, 68)}
BUMPERS = {"leftshoulder": (106, 58, 232, 98), "rightshoulder": (348, 58, 474, 98)}
PILLS = {"back": (236, 158, 270, 178), "start": (312, 158, 348, 178)}
STICKS = {"leftstick": (192, 146), "rightstick": (358, 230)}
ARROW_R_BASE = 35
ARROW_R_TIP = 46
ARROW_HALF = 5.5
DPAD = {"cx": 176, "cy": 228, "half": 30, "thick": 18}
GUIDE = (290, 124)

ACCENT = (47, 111, 237)
ACCENT_DARK = (32, 83, 190)
PEN = (126, 140, 158)
PEN_DARK = (86, 99, 118)
BORDER = (166, 178, 194)
OUTLINE = (150, 164, 183)

fonts = {}


def font(size, bold=True):
    key = (size, bold)
    if key not in fonts:
        fonts[key] = ImageFont.truetype(FONT_BOLD if bold else "C:/Windows/Fonts/segoeui.ttf", int(round(size * S)))
    return fonts[key]


def sc(v):
    return int(round(v * S))


def box(b):
    return tuple(sc(v) for v in b)


img = Image.new("RGBA", (W * S, H * S), BG + (255,))
d = ImageDraw.Draw(img)


def rr(b, radius, fill=None, outline=None, width=0):
    d.rounded_rectangle(box(b), radius=sc(radius), fill=fill, outline=outline, width=max(1, sc(width)) if width else 0)


def ellipse(cx, cy, r, fill=None, outline=None, width=0):
    d.ellipse(box((cx - r, cy - r, cx + r, cy + r)), fill=fill, outline=outline, width=max(1, sc(width)) if width else 0)


def poly(points, fill):
    d.polygon([(sc(x), sc(y)) for x, y in points], fill=fill)


def text(cx, cy, s, size, color, bold=True):
    d.text((sc(cx), sc(cy)), s, font=font(size, bold), fill=color, anchor="mm")


# --- silhouettes ------------------------------------------------------------
sil = Image.new("L", img.size, 0)
sd = ImageDraw.Draw(sil)
sd.rounded_rectangle(box((118, 78, 462, 252)), radius=sc(84), fill=255)
for a, b in [((194, 238), (146, 326)), ((386, 238), (434, 326))]:
    sd.line([(sc(a[0]), sc(a[1])), (sc(b[0]), sc(b[1]))], fill=255, width=sc(78))
    for p in (a, b):
        sd.ellipse(box((p[0] - 39, p[1] - 39, p[0] + 39, p[1] + 39)), fill=255)

# soft drop shadow
shadow = ImageChops.offset(sil.filter(ImageFilter.GaussianBlur(sc(6))), 0, sc(8))
shade = Image.new("RGBA", img.size, (113, 128, 151, 0))
shade.putalpha(shadow.point(lambda v: int(v * 0.38)))
img.alpha_composite(shade)
d = ImageDraw.Draw(img)

# outline halo
halo = sil.filter(ImageFilter.MaxFilter(2 * sc(2) + 1))
halo_img = Image.new("RGBA", img.size, BORDER + (255,))
img.paste(halo_img, (0, 0), halo)

# vertical gradient inside the body
top, bottom = 78, 368
c_top, c_bot = (252, 253, 255), (224, 230, 240)
grad = Image.new("RGB", img.size)
gd = ImageDraw.Draw(grad)
for yy in range(img.size[1]):
    t = min(1.0, max(0.0, (yy / S - top) / (bottom - top)))
    col = tuple(int(round(c_top[i] + (c_bot[i] - c_top[i]) * t)) for i in range(3))
    gd.line([(0, yy), (img.size[0], yy)], fill=col)
img.paste(grad, (0, 0), sil)
d = ImageDraw.Draw(img)

# subtle inset line to make the shell look less flat
rr((130, 92, 450, 242), 74, outline=(205, 214, 226), width=1.2)

# --- triggers and bumpers ---------------------------------------------------
for name, b in TRIGGERS.items():
    rr(b, 18, fill=(218, 226, 237), outline=OUTLINE, width=2.0)
    text((b[0] + b[2]) / 2, (b[1] + b[3]) / 2 + 2, name.upper(), 14, (65, 80, 103))
for name, b in BUMPERS.items():
    rr(b, 16, fill=(238, 242, 248), outline=OUTLINE, width=2.0)
    text((b[0] + b[2]) / 2, (b[1] + b[3]) / 2 + 1, "LB" if name == "leftshoulder" else "RB", 15, (65, 80, 103))

# --- D-pad ------------------------------------------------------------------
cx, cy, half, thick = DPAD["cx"], DPAD["cy"], DPAD["half"], DPAD["thick"]
ht = thick // 2
# border bars then fill bars
for grow, col in [(2.2, (74, 87, 107)), (0, (106, 118, 136))]:
    rr((cx - half - grow, cy - ht - grow, cx + half + grow, cy + ht + grow), 6 + grow, fill=col)
    rr((cx - ht - grow, cy - half - grow, cx + ht + grow, cy + half + grow), 6 + grow, fill=col)
# small directional arrows
poly([(cx, cy - half + 4), (cx - 5, cy - half + 11), (cx + 5, cy - half + 11)], (234, 239, 246))
poly([(cx, cy + half - 4), (cx - 5, cy + half - 11), (cx + 5, cy + half - 11)], (234, 239, 246))
poly([(cx - half + 4, cy), (cx - half + 11, cy - 5), (cx - half + 11, cy + 5)], (234, 239, 246))
poly([(cx + half - 4, cy), (cx + half - 11, cy - 5), (cx + half - 11, cy + 5)], (234, 239, 246))

# --- sticks -----------------------------------------------------------------
import math

for name, (sx, sy) in STICKS.items():
    # base plate
    ellipse(sx, sy, 35, fill=(214, 222, 233), outline=(160, 173, 191), width=2)
    ellipse(sx, sy, 27, fill=(244, 247, 251), outline=(190, 201, 214), width=1.2)
    # direction arrows (8)
    for k in range(8):
        ang = k * math.pi / 4
        dx, dy = math.sin(ang), -math.cos(ang)
        px, py = math.cos(ang), math.sin(ang)
        p1 = (sx + dx * ARROW_R_TIP, sy + dy * ARROW_R_TIP)
        p2 = (sx + dx * ARROW_R_BASE + px * ARROW_HALF, sy + dy * ARROW_R_BASE + py * ARROW_HALF)
        p3 = (sx + dx * ARROW_R_BASE - px * ARROW_HALF, sy + dy * ARROW_R_BASE - py * ARROW_HALF)
        poly([p1, p2, p3], PEN)
    # thumb cap
    ellipse(sx, sy, 22, fill=(110, 124, 144))
    ellipse(sx, sy, 21, fill=(135, 149, 168), outline=(82, 96, 117), width=2)
    ellipse(sx - 5, sy - 6, 13, fill=(148, 161, 179))
    ellipse(sx - 9, sy - 11, 5, fill=(190, 199, 213))
    text(sx, sy + 1.5, "L" if name == "leftstick" else "R", 12, (250, 251, 253))

# --- guide, view, menu ------------------------------------------------------
gx, gy = GUIDE
ellipse(gx, gy, 15, fill=(244, 247, 251), outline=(160, 173, 191), width=1.8)
# little stylised X logo
d.line([(sc(gx - 6), sc(gy - 6)), (sc(gx + 6), sc(gy + 6))], fill=(126, 141, 162), width=sc(2.4))
d.line([(sc(gx + 6), sc(gy - 6)), (sc(gx - 6), sc(gy + 6))], fill=(126, 141, 162), width=sc(2.4))
# circle cut around the X would be more authentic but the plain mark already reads as "guide"

# View pill (two overlapping rectangles) and Menu pill (three lines)
vb = PILLS["back"]
rr(vb, 10, fill=(236, 240, 247), outline=OUTLINE, width=1.6)
rr((245, 162, 254, 170), 2, outline=(82, 97, 118), width=1.6)
rr((249, 166, 258, 174), 2, fill=(236, 240, 247), outline=(82, 97, 118), width=1.6)
mb = PILLS["start"]
rr(mb, 10, fill=(236, 240, 247), outline=OUTLINE, width=1.6)
for yy in (164.5, 168.0, 171.5):
    d.line([(sc(321), sc(yy)), (sc(339), sc(yy))], fill=(82, 97, 118), width=sc(1.7))

# --- face buttons -----------------------------------------------------------
for name, ((bx, by), rad) in FACE.items():
    fill, edge = FACE_COLORS[name]
    ellipse(bx, by, rad + 1, fill=(60, 75, 95, 40))
    ellipse(bx, by, rad, fill=fill, outline=edge, width=2)
    ellipse(bx - 5, by - 6, 5, fill=tuple(min(255, c + 28) for c in fill))
    text(bx, by + 0.5, {"south": "A", "east": "B", "west": "X", "north": "Y"}[name], 17, (255, 255, 255))

# --- output -----------------------------------------------------------------
out = img.convert("RGB").resize((W, H), Image.LANCZOS)
here = Path(__file__).resolve().parent.parent
assets = here / "assets"
assets.mkdir(exist_ok=True)
out.save(assets / "controller.bmp", format="BMP")
out.save(assets / "controller_preview.png", format="PNG")
print("wrote", assets / "controller.bmp", (assets / "controller.bmp").stat().st_size, "bytes")
