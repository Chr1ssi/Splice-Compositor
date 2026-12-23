"""Window animations: a new window grows in once its client has drawn (not around an empty frame before), shows at full
size at once when its workspace is shown again, and springs a little past its new place when moved, but follows the
pointer directly when dragged; a closed one shrinks and fades out however its client went; with a duration of 0 all of
it happens at once.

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


def pixel(comp, x, y):
    ppm = subprocess.run(["grim", "-g", f"{x},{y} 1x1", "-t", "ppm", "-"], env=comp.env(), capture_output=True, check=True, timeout=15)
    return ppm.stdout[-3:]


def window(comp, slow=0, seconds=3600):
    """Start a window that takes `slow` milliseconds to draw, and wait until the compositor knows it."""
    known = open(comp.dir + "/log").read().count("new window")
    process = subprocess.Popen(["./target/debug/splice-test-client", "simple", str(seconds), str(slow)], env=comp.env())
    assert wait(lambda: open(comp.dir + "/log").read().count("new window") > known, 10), "the window did not appear"
    return process


# Long animations, so that several screenshots fall into each; rounded and square windows are drawn differently.
for radius in (12, 0):
    comp = Compositor(config=f"[effects]\ncorner_radius = {radius}\nanimation_ms = 600\nanimation_open_ms = 1000\nanimation_move_ms = 1000\nanimation_workspace_ms = 0\n")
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

    # Shown again with its workspace, which does not slide, it fades in at its full size.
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

CLOSING = "[effects]\nanimation_ms = 100\nanimation_open_ms = 1\nanimation_move_ms = 1\nanimation_close_ms = 1000\n"


def shrinks(comp, full, what):
    """The only window, just closed, shrinks around its middle and is gone in the end."""
    seen = watch(comp, 1.6)
    left = [e for e in seen if e]
    print(f"{what}: shrinks from", left[:1], "to", left[-1:], "in", len(set(left)), "sizes")
    # Fainter than one step of a color, single pixels of it look like the background: look at the first half.
    left = left[:len(left) // 2]
    assert left and left[-1][0] > full[0] + 15 and left[-1][1] < full[1] - 15, seen
    assert all(abs((a - full[0]) - (full[1] - b)) <= 1 for a, b in left), left
    assert all(a[0] <= b[0] for a, b in zip(left, left[1:])), left
    assert seen[-1] is None, seen


for radius in (12, 0):
    comp = Compositor(config=CLOSING + f"corner_radius = {radius}\n")
    bar = Bar(comp.sock)
    # The client is gone with everything it had.
    killed = window(comp)
    time.sleep(1)
    full = extent(comp)
    assert full[0] < 20 and full[1] > 1260, full
    killed.kill()
    shrinks(comp, full, "killed")
    # The client takes its content away first.
    window(comp, seconds=2)
    assert wait(lambda: extent(comp) == full), "the window is not there"
    assert wait(lambda: extent(comp) != full, 5), "the window does not close"
    shrinks(comp, full, "closed")

    # Closed on a workspace that is not shown, or hidden with its workspace while it closes, it does not show.
    hidden = window(comp)
    time.sleep(1)
    assert bar.send("new-workspace 1") == "v1 ok"
    assert wait(lambda: extent(comp) is None), "the window stays on another workspace"
    hidden.kill()
    assert set(watch(comp, 0.5)) == {None}, "a window closed on another workspace shows"
    shown = window(comp)
    time.sleep(1)
    assert extent(comp) == full
    shown.kill()
    assert wait(lambda: (extent(comp) or full) != full), "the window does not close"
    assert bar.send("workspace 1 1") == "v1 ok"
    time.sleep(0.05)
    assert set(watch(comp, 0.3)) == {None}, "a closed window shows over another workspace"

    # Its neighbor takes the room, and nothing is left of it.
    neighbor = window(comp)
    time.sleep(0.5)
    # White, drawn in a subsurface; the neighbor's green is 0x40 everywhere.
    white = subprocess.Popen(["./target/debug/splice-test-client", "subsurface", "3600"], env=comp.env())
    assert wait(lambda: pixel(comp, 960, 400)[1] == 0xFF), "the white window is not there"
    time.sleep(0.5)
    white.kill()
    greens = [pixel(comp, 960, 400)[1] for _ in range(30)]
    print("tile fades", greens)
    assert sum(0x44 < green < 0xFF for green in greens) >= 3, greens
    time.sleep(1)
    assert extent(comp) == full and pixel(comp, 960, 400)[1] == 0x40, "the neighbor does not fill the screen"
    neighbor.kill()
    assert comp.stop()

# An X11 window shrinks as well.
comp = Compositor(config=CLOSING)
assert wait(number, 15), "no Xwayland"
xterm = subprocess.Popen(["xterm", "-e", "sleep 30"], env=dict(os.environ, DISPLAY=f":{number().group(1)}"))
assert wait(lambda: (extent(comp) or (640, 640))[0] < 20, 15), "the X11 window does not reach its size"
time.sleep(0.5)
full = extent(comp)
xterm.kill()
assert wait(lambda: extent(comp) != full, 5), "the X11 window does not close"
shrinks(comp, full, "X11")
assert comp.stop()

# A floating window stays in front of the tile behind it: black, it lightens until only the tile is left.
comp = Compositor(config=CLOSING + "[[rules]]\napp_id = 'splice.test.float'\nfloating = true\n")
tile = window(comp)
time.sleep(0.5)
floating = subprocess.Popen(["./target/debug/splice-test-client", "named", "60", "splice.test.float", "-"], env=comp.env(), stdout=subprocess.DEVNULL)
assert wait(lambda: pixel(comp, 640, 400) == bytes(3)), "the floating window is not there"
time.sleep(0.5)
floating.kill()
# The tile's green is 0x40 everywhere.
greens = [pixel(comp, 640, 400)[1] for _ in range(30)]
print("floating window fades", greens)
assert sum(0 < green < 0x3E for green in greens) >= 3, greens
assert wait(lambda: pixel(comp, 640, 400)[1] == 0x40), "something is left of the floating window"
assert comp.stop()

# A closed tile stays behind the floating windows and overlays in front of it, whatever other monitors show.
RULES = """
[[rules]]
app_id = 'splice.test.float'
floating = true
[[rules]]
app_id = 'splice.test.over'
overlay = true
[[rules]]
app_id = 'splice.test.frames'
output = 'virtual-1'
"""
for app_id, others in (("splice.test.float", "1"), ("splice.test.over", "0")):
    comp = Compositor(config=CLOSING + RULES, extra_env={"SPLICE_VIRTUAL_OUTPUTS": others})
    tile = window(comp)
    time.sleep(0.5)
    subprocess.Popen(["./target/debug/splice-test-client", "named", "60", app_id, "-"], env=comp.env(), stdout=subprocess.DEVNULL)
    # An overlay's small picture is in the corner of the output.
    spot = (640, 400) if others == "1" else (40, 40)
    assert wait(lambda: pixel(comp, *spot) == bytes(3)), f"{app_id} is not there"
    if others == "1":
        # Last, as new windows open where the focus is.
        subprocess.Popen(["./target/debug/splice-test-client", "frames", "60"], env=comp.env(), stdout=subprocess.DEVNULL)
    time.sleep(1)
    tile.kill()
    colors = {pixel(comp, *spot) for _ in range(20)}
    assert colors == {bytes(3)}, f"a closed tile in front of {app_id}: {colors}"
    assert comp.stop()

# A window kept out of captures leaves nothing in them that its rule does not blank.
comp = Compositor(config=CLOSING + "[[rules]]\napp_id = 'splice.test.simple'\nblock_from_capture = true\n")
secret = window(comp)
time.sleep(1)
assert pixel(comp, 640, 400) == bytes(3), "the window is not blanked"
secret.kill()
colors = {pixel(comp, 640, 400) for _ in range(20)}
assert colors <= {bytes(3), BACKGROUND}, colors
assert comp.stop()

# Every duration at 0: there at once, at full size.
comp = Compositor(config="[effects]\ncorner_radius = 12\nanimation_ms = 600\nanimation_open_ms = 0\nanimation_close_ms = 0\nanimation_move_ms = 0\n")
clients = [window(comp)]
grown = [e for e in watch(comp, 1.5) if e]
assert grown and set(grown) == {grown[-1]} and grown[-1][0] < 20, grown
clients.append(window(comp))
time.sleep(1)
comp.key("alt+shift+Left")
assert set(watch(comp, 1)) == {grown[-1]}, "a window left its place"
clients.pop().kill()
time.sleep(1)
clients.pop().kill()
assert set(watch(comp, 1)) <= {grown[-1], None}, "a closed window shrinks"
assert comp.stop()
print("OK")
