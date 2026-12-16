"""Animated wallpaper ([wallpaper_effects]): particles move over a still picture, a rule turns them off for one
wallpaper, the command center's wallpaper page switches them for the wallpaper (rain, then off, snow kept for the
next session), and glitches, off in the config and switched on there, tear the picture for a moment and leave it as
it was.

Needs grim and ImageMagick. Run from the repository root with $DISPLAY set:
    PYTHONPATH=tests python3 tests/wallpaper_effects_smoke.py
"""
import os, subprocess, tempfile, time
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

# The command center chooses the particles of this wallpaper; the choice outlasts the session.
# Where its targets are on 1280x800 (with the bar's gear left of the bell, the volume showing "—", no Bluetooth).
CONTROL_BUTTON = (1134, 22)
WALLPAPER_ROW = (1072, 284)  # on the main page, below the night light, the only way to another page here
# On the wallpaper page:
OFF_BUTTON = (935, 185)
RAIN_BUTTON = (1117, 185)
SNOW_BUTTON = (1209, 185)
OFTEN_BUTTON = (1209, 251)  # glitches
state = tempfile.mkdtemp()
shell_env = {"LANG": "de_DE.UTF-8", "PIPEWIRE_RUNTIME_DIR": "/nonexistent", "DBUS_SESSION_BUS_ADDRESS": "unix:path=/nonexistent",
             "DBUS_SYSTEM_BUS_ADDRESS": "unix:path=/nonexistent", "XDG_STATE_HOME": state}


def desktop(env):
    """Left of the command center, below the bar: only wallpaper and particles."""
    png = subprocess.run(["grim", "-g", "0,60 800x700", "-"], env=env, check=True, timeout=15, capture_output=True).stdout
    rgb = subprocess.run(["convert", "png:-", "-depth", "8", "rgb:-"], input=png, check=True, capture_output=True).stdout
    return 800, 700, rgb


def click(x, y):
    subprocess.run(["xdotool", "mousemove", str(x), str(y), "click", "1"], check=True)
    time.sleep(0.4)


def chosen():
    path = f"{state}/splice/wallpaper-particles"
    return open(path).read() if os.path.exists(path) else ""


def shell():
    return Compositor(config='[wallpaper_effects]\nrain = 2.0\nsnow = 2.0\n',
                      top=f'builtin_shell = true\nwallpaper_directory = "{images}"\n', extra_env=shell_env)


comp = shell()
env = comp.env()
time.sleep(3)
assert bright(desktop(env)) == 0, "particles before any were chosen"
click(*CONTROL_BUTTON)
time.sleep(1)
click(*WALLPAPER_ROW)
click(*RAIN_BUTTON)
assert wait(lambda: bright(desktop(env)) > 50, 10), "no rain after the click"
assert chosen() == "rain night.png\n", chosen()
first = desktop(env)
time.sleep(0.5)
assert desktop(env)[2] != first[2], "the rain does not fall"
# Off: the last particles leave the screen too (the timer stops without drawing).
click(*OFF_BUTTON)
assert wait(lambda: bright(desktop(env)) == 0, 10), "particles stay after switching them off"
assert chosen() == "none night.png\n", chosen()
click(*SNOW_BUTTON)
assert wait(lambda: bright(desktop(env)) > 50, 10), "no snow after the click"
assert comp.stop()
# The next session starts with snow for this wallpaper, without a click.
comp = shell()
env = comp.env()
assert wait(lambda: bright(desktop(env)) > 50, 15), "the choice was not kept"
assert comp.stop()
print("command center OK")

# Glitches over vertical stripes, off in the config: none until the wallpaper page sets them to often, then now and
# then a screenshot is not the plain picture, and the plain picture comes back. A glitch tears the picture for
# 120-450 ms every 3.4-13.6 s at "often".
stripes_dir = tempfile.mkdtemp()
# At the nested output's size (1280x800), so scaling leaves the edges sharp.
subprocess.run(["convert", "-size", "160x800", *(["xc:red", "xc:blue"] * 4), "+append", f"{stripes_dir}/stripes.png"], check=True)
shell_env["XDG_STATE_HOME"] = state = tempfile.mkdtemp()
comp = Compositor(config="[wallpaper_effects]\nglitch_strength = 2.0\n",
                  top=f'builtin_shell = true\nwallpaper_directory = "{stripes_dir}"\n', extra_env=shell_env)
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
# Off in the config: a while without a glitch (the samples are some 100-300 ms apart).
end = time.time() + 6
while time.time() < end:
    assert plain(shot(env)), "a glitch although they are off"
click(*CONTROL_BUTTON)
time.sleep(1)
click(*WALLPAPER_ROW)
click(*OFTEN_BUTTON)
assert wait(lambda: os.path.exists(f"{state}/splice/wallpaper-glitch"), 5), "the glitch level was not kept"
assert open(f"{state}/splice/wallpaper-glitch").read() == "often\n"
# A click on the desktop closes the panel, which covers the stripes.
click(400, 600)
assert wait(lambda: plain(shot(env)), 15), "the stripes do not show plain again"
states = []
assert wait(lambda: states.append(plain(shot(env))) or (False in states and states[-1]), 40), states
print("glitch samples", len(states), "glitched", states.count(False))
assert "wallpaper effect shaders failed" not in open(comp.dir + "/log").read()
assert comp.stop()
