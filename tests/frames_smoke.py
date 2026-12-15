"""The cyberdeck style's window frames: the top left and bottom right corners are cut instead of rounded, brackets
stand outside the top right and bottom left corners of the focused window, and the shadow becomes a glow in the
border's color around it (other windows get neither). The default style keeps its rounded corners and black shadows.
Checked with grim against the nested compositor.

Run from the repository root with $DISPLAY set: PYTHONPATH=tests python3 tests/frames_smoke.py
"""
import subprocess, time
from smoke_support import Compositor

BACKGROUND = (0x1E, 0x1E, 0x2E)
# One window with 24 pixels around it: its frame runs from (24, 24) to (1256, 776).
GAPS = "gaps_outer = 24\ngaps_inner = 24\n"


def pixels(comp, points):
    shot = subprocess.run(["grim", "-t", "ppm", "-"], env=comp.env(), capture_output=True, check=True, timeout=15).stdout
    header, rest = shot.split(b"\n255\n", 1)
    width = int(header.split()[1])
    return [tuple(rest[(y * width + x) * 3:(y * width + x) * 3 + 3]) for x, y in points]


def look(style, effects):
    config = (f'[appearance]\nstyle = "{style}"\n' + GAPS + "[effects]\n" + effects)
    comp = Compositor(config=config, windows=1)
    time.sleep(3)
    names = ["top left", "bottom right", "top right", "bottom left", "bracket", "past the bracket", "side", "far"]
    points = [(26, 26), (1253, 773), (1253, 26), (26, 773), (1259, 30), (1259, 100), (18, 400), (4, 400)]
    return comp, dict(zip(names, pixels(comp, points)))


# Cyberdeck, no shadow: cut corners show the background, the others the window; a bracket stands where the
# round style has nothing.
comp, deck = look("cyberdeck", "corner_radius = 20\n")
assert comp.stop()
print(deck)
assert deck["top left"] == BACKGROUND and deck["bottom right"] == BACKGROUND, deck
assert deck["top right"] != BACKGROUND and deck["bottom left"] != BACKGROUND, deck
assert deck["bracket"] != BACKGROUND, deck
assert deck["past the bracket"] == BACKGROUND, deck

# A client that draws into a subsurface (Firefox does) gets the same cut corner.
comp = Compositor(config='[appearance]\nstyle = "cyberdeck"\n' + GAPS + "[effects]\ncorner_radius = 20\n",
                  extra_args="./target/debug/splice-test-client subsurface 3600 & sleep 1; ")
try:
    time.sleep(3)
    sub = dict(zip(["top left", "top right"], pixels(comp, [(26, 26), (1253, 26)])))
finally:
    comp.stop()
print(sub)
assert sub["top left"] == BACKGROUND, sub
assert sub["top right"] != BACKGROUND, sub

comp, round_ = look("default", "corner_radius = 20\n")
assert comp.stop()
assert round_["bracket"] == BACKGROUND, round_
# A rounded corner of 20 pixels shows the background in the corner of the frame, and at the other corners too.
assert all(round_[corner] == BACKGROUND for corner in ("top left", "bottom right", "top right", "bottom left")), round_

# The glow takes the border's color (blue for the focused window); the plain shadow only darkens.
comp, glow = look("cyberdeck", "corner_radius = 20\nshadow = 24\n")
assert comp.stop()
print(glow)
assert glow["side"][2] - glow["side"][0] > BACKGROUND[2] - BACKGROUND[0] + 6, glow
comp, shadow = look("default", "corner_radius = 20\nshadow = 24\n")
assert comp.stop()
assert sum(shadow["side"]) < sum(BACKGROUND), shadow

# Two windows side by side (24 to 628 and 652 to 1256); the newer, on the right, has the focus: it alone has the
# brackets and the glow.
comp = Compositor(config='[appearance]\nstyle = "cyberdeck"\n' + GAPS + "[effects]\ncorner_radius = 20\nshadow = 24\n", windows=2)
try:
    time.sleep(3)
    names = ["other bracket", "focused bracket", "beside the other", "beside the focused"]
    two = dict(zip(names, pixels(comp, [(631, 30), (1259, 30), (18, 400), (1262, 400)])))
finally:
    comp.stop()
print(two)
assert two["other bracket"] == BACKGROUND and two["beside the other"] == BACKGROUND, two
assert two["focused bracket"] != BACKGROUND, two
assert two["beside the focused"][2] - two["beside the focused"][0] > BACKGROUND[2] - BACKGROUND[0] + 6, two
print("frames OK")
