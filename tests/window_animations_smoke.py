"""Window animations: a new window grows in once its client has drawn (not around an empty frame before), shows at full
size at once when its workspace is shown again, and springs a little past its new place when moved, but follows the
pointer directly when dragged; with a duration of 0 it is there at once.

Needs grim, xdotool, Xwayland and xterm. Run from the repository root with $DISPLAY set:
    PYTHONPATH=tests python3 tests/window_animations_smoke.py
"""
import os, re, subprocess, time
from smoke_support import Bar, Compositor, wait

BACKGROUND = bytes.fromhex("1E1E2E")


def extent(comp):
    """First and last pixel of the output's middle row that is not background; None when all of it is."""
    ppm = subprocess.run(["grim", "-g", "0,400 1280x1", "-t", "ppm", "-"], env=comp.env(), capture_output=True, check=True, timeout=15)
    row = ppm.stdout[-1280 * 3:]
    drawn = [x for x in range(1280) if row[x * 3:x * 3 + 3] != BACKGROUND]
    return (drawn[0], drawn[-1]) if drawn else None


def watch(comp, seconds):
    """The extents seen over the next `seconds`."""
    end = time.time() + seconds
    seen = []
    while time.time() < end:
        seen.append(extent(comp))
    return seen


def window(comp, slow=0):
    """Start a window that takes `slow` milliseconds to draw, and wait until the compositor knows it."""
    known = open(comp.dir + "/log").read().count("new window")
    process = subprocess.Popen(["./target/debug/splice-test-client", "simple", "3600", str(slow)], env=comp.env())
    assert wait(lambda: open(comp.dir + "/log").read().count("new window") > known, 10), "the window did not appear"
    return process


# Long animations, so that several screenshots fall into each; rounded and square windows are drawn differently.
for radius in (12, 0):
    comp = Compositor(config=f"[effects]\ncorner_radius = {radius}\nanimation_ms = 600\nanimation_open_ms = 1000\nanimation_move_ms = 1000\n")
    bar = Bar(comp.sock)
    first = window(comp, slow=1000)
    # The client has not drawn: no frame around nothing.
    assert extent(comp) is None, "a frame without a picture"
    grown = [e for e in watch(comp, 2.8) if e]
    full = grown[-1]
    print("grows", grown[0], "to", full, "in", len(set(grown)), "sizes")
    assert full[0] < 20 and full[1] > 1260, full
    # Seen while clearly smaller, around its middle, and never shrinking again.
    assert grown[0][0] > full[0] + 15 and grown[0][1] < full[1] - 15, grown
    assert all(abs((left - full[0]) - (full[1] - right)) <= 1 for left, right in grown), grown
    assert all(a[0] >= b[0] for a, b in zip(grown, grown[1:])), grown

    # Shown again with its workspace it fades in at its full size.
    assert bar.send("new-workspace 1") == "v1 ok"
    assert wait(lambda: extent(comp) is None), "the window stays on another workspace"
    assert bar.send("workspace 1 1") == "v1 ok"
    shown = [e for e in watch(comp, 1) if e]
    assert shown and set(shown) == {full}, shown

    # Two windows trade places: each runs a little past its new one, into the gap at the edge, and comes back.
    second = window(comp)
    assert wait(lambda: (time.sleep(1.2), extent(comp))[1] == full), "the windows do not fill the screen"
    comp.key("alt+shift+Left")
    moved = watch(comp, 1.6)
    print("springs", min(e[0] for e in moved), max(e[1] for e in moved))
    assert min(e[0] for e in moved) < full[0] or max(e[1] for e in moved) > full[1], moved
    assert moved[-1] == full, moved
    assert comp.stop()
    for client in (first, second):
        client.wait(10)

LONG = "[effects]\nanimation_ms = 600\nanimation_open_ms = 1000\nanimation_move_ms = 1000\n"

# An X11 window that draws once and never again shows as well: its picture may be there before its surface is known.
comp = Compositor(config=LONG)
number = lambda: re.search(r"Xwayland.*?:(\d+)", open(comp.dir + "/log").read())
assert wait(number, 15), "no Xwayland"
xterm = subprocess.Popen(["xterm", "-e", "sleep 30"], env=dict(os.environ, DISPLAY=f":{number().group(1)}"))
assert wait(lambda: (extent(comp) or (640, 640))[0] < 20, 15), "the X11 window does not reach its size"
xterm.kill()
assert comp.stop()

# Dragged with the pointer, a floating window is where the pointer is, not on a spring behind it.
comp = Compositor(config=LONG + "[[rules]]\napp_id = 'splice.test.simple'\nfloating = true\n")
floating = window(comp)
time.sleep(1.5)
left, right = extent(comp)
nested = subprocess.check_output(["xdotool", "search", "--onlyvisible", "--name", "Smithay"]).split()[0].decode()


def xdotool(*args):
    subprocess.run(["xdotool", *args], check=True)
    time.sleep(0.1)


xdotool("windowfocus", nested)
xdotool("mousemove", "--window", nested, str((left + right) // 2), "400")
xdotool("keydown", "alt")
xdotool("mousedown", "1")
xdotool("mousemove", "--window", nested, str((left + right) // 2 + 200), "400")
dragged = extent(comp)
xdotool("mouseup", "1")
xdotool("keyup", "alt")
print("dragged from", (left, right), "to", dragged)
assert abs(dragged[0] - left - 200) <= 2, dragged
assert comp.stop()

# Both durations at 0: there at once, at full size.
comp = Compositor(config="[effects]\ncorner_radius = 12\nanimation_ms = 600\nanimation_open_ms = 0\nanimation_move_ms = 0\n")
clients = [window(comp)]
grown = [e for e in watch(comp, 1.5) if e]
assert grown and set(grown) == {grown[-1]} and grown[-1][0] < 20, grown
clients.append(window(comp))
time.sleep(1)
comp.key("alt+shift+Left")
assert set(watch(comp, 1)) == {grown[-1]}, "a window left its place"
assert comp.stop()
print("OK")
