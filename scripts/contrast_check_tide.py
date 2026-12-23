#!/usr/bin/env python3
"""Contrast checks for the v4 'Tide' palette (WCAG AA)."""

def lum(hex_color):
    h = hex_color.lstrip("#")
    r, g, b = (int(h[i:i+2], 16) / 255 for i in (0, 2, 4))
    def f(c):
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
    return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)

def ratio(a, b):
    la, lb = lum(a), lum(b)
    hi, lo = max(la, lb), min(la, lb)
    return (hi + 0.05) / (lo + 0.05)

def mix(c1, c2, t):
    c1 = c1.lstrip("#"); c2 = c2.lstrip("#")
    out = ""
    for i in (0, 2, 4):
        a, b = int(c1[i:i+2], 16), int(c2[i:i+2], 16)
        out += f"{round(a + (b - a) * t):02X}"
    return "#" + out

GROUND   = "#071B2B"   # dark ground
SURFACE  = mix(GROUND, "#FFFFFF", 0.05)   # dark surface
SURFACE2 = mix(GROUND, "#FFFFFF", 0.08)   # dark surface-2
RAISED   = mix(GROUND, "#FFFFFF", 0.11)   # dark raised
INSET    = mix("#020B13", GROUND, 0.55)   # dark inset (darker than ground)
TEAL     = "#167D8D"
TEAL_STRONG = mix(TEAL, "#7FD4E1", 0.55)  # brighter teal for text/glows
PALE     = "#B9E4E8"
PAPER    = "#EEEEEE"   # light ground
WHITE    = "#FFFFFF"
INK      = "#071B2B"   # dark navy ink (both themes)

TEXT     = "#EDF4F6"   # primary text on dark
TEXT_2   = mix(TEXT, "#5B8494", 0.45)
TEXT_3   = mix(TEXT, "#5B8494", 0.62)
L_INK2   = mix(INK, "#4A6A7A", 0.42)      # secondary ink on light
L_INK3   = mix(INK, "#4A6A7A", 0.60)      # tertiary ink on light
L_TEAL_TEXT = mix(TEAL, "#07222B", 0.42)  # teal readable on light
DANGER   = "#EC7578"
DANGER_DEEP = mix(DANGER, "#3A0A0D", 0.45)
L_DANGER_TEXT = mix("#C03A3A", INK, 0.25)

checks = [
    # (label, fg, bg, required)
    ("dark text / ground",        TEXT, GROUND, 4.5),
    ("dark text / surface",       TEXT, SURFACE, 4.5),
    ("dark text / surface-2",     TEXT, SURFACE2, 4.5),
    ("dark text / raised",        TEXT, RAISED, 4.5),
    ("dark text-2 / ground",      TEXT_2, GROUND, 4.5),
    ("dark text-2 / surface",     TEXT_2, SURFACE, 4.5),
    ("dark text-2 / raised",      TEXT_2, RAISED, 4.5),
    ("dark text-3 / ground",      TEXT_3, GROUND, 4.5),
    ("dark text-3 / surface",     TEXT_3, SURFACE, 4.5),
    ("dark pale / surface",       PALE, SURFACE, 4.5),
    ("dark teal-strong / ground", TEAL_STRONG, GROUND, 4.5),
    ("dark teal-strong / surface", TEAL_STRONG, SURFACE, 4.5),
    ("white / teal fill",         "#FFFFFF", TEAL, 4.5),
    ("dark danger / surface",     DANGER, SURFACE, 4.5),
    ("dark danger / ground",      DANGER, GROUND, 4.5),
    ("light ink / paper",         INK, PAPER, 4.5),
    ("light ink / white",         INK, WHITE, 4.5),
    ("light ink / aqua-soft",     INK, mix(PALE, "#FFFFFF", 0.35), 4.5),
    ("light ink-2 / paper",       L_INK2, PAPER, 4.5),
    ("light ink-2 / white",       L_INK2, WHITE, 4.5),
    ("light ink-3 / paper",       L_INK3, PAPER, 4.5),
    ("light ink-3 / white",       L_INK3, WHITE, 4.5),
    ("light teal-text / paper",   L_TEAL_TEXT, PAPER, 4.5),
    ("light teal-text / white",   L_TEAL_TEXT, WHITE, 4.5),
    ("white / teal fill (light)", "#FFFFFF", TEAL, 4.5),
    ("light danger-text / paper", L_DANGER_TEXT, PAPER, 4.5),
    ("light danger-text / white", L_DANGER_TEXT, WHITE, 4.5),
]

fails = 0
for label, fg, bg, req in checks:
    r = ratio(fg, bg)
    ok = r >= req
    if not ok:
        fails += 1
    print(f"{'PASS' if ok else 'FAIL'}  {r:5.2f}:1  (need {req})  {label:28s} {fg} on {bg}")

print()
print("derived surface tokens:", SURFACE, SURFACE2, RAISED, INSET)
print("derived text tokens:   ", TEXT_2, TEXT_3, "| light:", L_INK2, L_INK3)
print("derived teal text:     ", TEAL_STRONG, "| light:", L_TEAL_TEXT)
print("danger:                ", DANGER, DANGER_DEEP, L_DANGER_TEXT)
print("FAILS:", fails)
