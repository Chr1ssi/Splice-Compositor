"""Animated wallpaper ([wallpaper_effects]): particles move over a still picture, a rule turns them off for one
wallpaper, and glitches tear the picture for a moment and leave it as it was.

Needs grim and ImageMagick. Run from the repository root with $DISPLAY set:
    PYTHONPATH=tests python3 tests/wallpaper_effects_smoke.py
"""
import subprocess, tempfile, time
from smoke_support import Compositor, wait


def shot(env):
    """The winit output as (width, height, RGB bytes)."""
    png = subprocess.run(["grim", "-o", "winit", "-"], env=env, check=True, timeout=15, capture_output=True).stdout
    size = subprocess.run(["identify", "-format", "%w %h", "png:-"], input=png, check=True, capture_output=True).stdout
    width, height = map(int, size.split())
    rgb = subprocess.run(["convert", "png:-", "-depth", "8", "rgb:-"], input=png, check=True, capture_output=True).stdout
    return width, height, rgb


def bright(image):
    """Pixels clearly above black."""
    _, _, rgb = image
    return sum(1 for i in range(0, len(rgb), 3) if max(rgb[i:i + 3]) > 40)


images = tempfile.mkdtemp()
night = f"{images}/night.png"
subprocess.run(["convert", "-size", "64x32", "xc:black", night], check=True)

# Dust over a black wallpaper: bright specks that move between two screenshots.
comp = Compositor(config='[wallpaper_effects]\nparticles = "dust"\ndust = 2.0\n', top=f'wallpaper_directory = "{images}"\n')
env = comp.env()
assert wait(lambda: bright(shot(env)) > 50, 15), "no particles"
first = shot(env)
time.sleep(0.5)
assert shot(env)[2] != first[2], "the particles do not move"
assert "wallpaper effect shaders failed" not in open(comp.dir + "/log").read()
assert comp.stop()

# A rule for this file turns them off: the picture stays black and still.
comp = Compositor(
    config='[wallpaper_effects]\nparticles = "dust"\ndust = 2.0\n[[wallpaper_rules]]\nfile = "night*"\nparticles = "none"\n',
    top=f'wallpaper_directory = "{images}"\n',
)
env = comp.env()
time.sleep(2)
first = shot(env)
time.sleep(0.5)
assert bright(first) == 0 and shot(env)[2] == first[2], "particles despite the rule"
assert comp.stop()

# Glitches over vertical stripes: now and then a screenshot is not the plain picture, and the plain picture
# comes back. A glitch tears the picture for 120-450 ms every 1.2-4.8 s here.
stripes_dir = tempfile.mkdtemp()
# At the nested output's size (1280x800), so scaling leaves the edges sharp.
subprocess.run(["convert", "-size", "160x800", *(["xc:red", "xc:blue"] * 4), "+append", f"{stripes_dir}/stripes.png"], check=True)
comp = Compositor(config="[wallpaper_effects]\nglitch = 1.0\nglitch_strength = 2.0\n", top=f'wallpaper_directory = "{stripes_dir}"\n')
env = comp.env()


def plain(image):
    """Every stripe exactly red or blue near its edges along a few rows (a glitch splits colors there)."""
    width, height, rgb = image
    assert (width, height) == (1280, 800), (width, height)
    for y in (height // 4, height // 2, 3 * height // 4):
        for k in range(8):
            for x in (k * 160 + 6, (k + 1) * 160 - 6):
                r, g, b = rgb[(y * width + x) * 3:(y * width + x) * 3 + 3]
                red, blue = (r, b) if k % 2 == 0 else (b, r)
                if red < 230 or blue > 25 or g > 25:
                    return False
    return True


assert wait(lambda: plain(shot(env)), 15), "the stripes never show plain"
states = []
assert wait(lambda: states.append(plain(shot(env))) or (False in states and states[-1]), 40), states
print("glitch samples", len(states), "glitched", states.count(False))
assert "wallpaper effect shaders failed" not in open(comp.dir + "/log").read()
assert comp.stop()
print("OK")
