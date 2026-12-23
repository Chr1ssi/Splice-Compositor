"""Another workspace slides in beside the one that slides out: the higher number from the right, each cut off at its own
edge, fullscreen windows as well. Sticky windows and other monitors stay as they are, windows kept out of captures
stay out of them, and out of the overview nothing slides.

Needs grim. Run from the repository root with $DISPLAY set:
    PYTHONPATH=tests python3 tests/workspace_slide_smoke.py
"""
import subprocess, time
from smoke_support import Bar, Compositor, wait

CONFIG = "[effects]\nanimation_ms = 100\nanimation_open_ms = 1\nanimation_close_ms = 1\nanimation_move_ms = 1\nanimation_workspace_ms = 1000\n"
BACKGROUND = bytes.fromhex("1E1E2E")
WHITE = bytes([255] * 3)
BLACK = bytes(3)
GREEN = bytes([0, 255, 0])
SECRET = "\n[[rules]]\napp_id = 'splice.test.simple'\nblock_from_capture = true\n"


def client(comp, *args):
    known = open(comp.dir + "/log").read().count("new window")
    process = subprocess.Popen(["./target/debug/splice-test-client", *args], env=comp.env(), stdout=subprocess.DEVNULL)
    assert wait(lambda: open(comp.dir + "/log").read().count("new window") > known, 10), "the window did not appear"
    time.sleep(0.5)
    return process


def row(comp, output=None):
    """The pixels of the middle row."""
    area = ["-o", output] if output else ["-g", "0,0 1280x800"]
    ppm = subprocess.run(["grim", *area, "-t", "ppm", "-"], env=comp.env(), capture_output=True, check=True, timeout=15).stdout
    width, height = map(int, ppm.split(b"\n", 2)[1].split())
    start = len(ppm) - width * 3 * (height - height // 2)
    return [ppm[i:i + 3] for i in range(start, start + width * 3, 3)]


def span(pixels, wanted):
    """First and last pixel that is `wanted`."""
    found = [x for x, pixel in enumerate(pixels) if wanted(pixel)]
    return (found[0], found[-1]) if found else None


# The simple client's green is 0x40 everywhere, the subsurface client is white.
simple = lambda pixels: span(pixels, lambda pixel: pixel[1] == 0x40)
white = lambda pixels: span(pixels, lambda pixel: pixel == WHITE)


def watch(comp, seconds, output=None):
    end = time.time() + seconds
    seen = []
    while time.time() < end:
        seen.append(row(comp, output))
    return seen


def go(bar, number):
    assert bar.send(f"workspace 1 {number}") == "v1 ok"


for radius in (12, 0):
    comp = Compositor(config=CONFIG + f"corner_radius = {radius}\n")
    bar = Bar(comp.sock)
    client(comp, "subsurface", "3600")
    first = white(row(comp))
    assert first[0] < 20 and first[1] > 1260, first

    # To an empty workspace: the window moves out to the left.
    assert bar.send("new-workspace 1") == "v1 ok"
    seen = [white(r) for r in watch(comp, 1.4)]
    edges = [s[1] for s in seen if s]
    print("moves out", edges)
    assert len(set(edges)) >= 3 and edges == sorted(edges, reverse=True), seen
    assert seen[-1] is None, "the old workspace is still there"

    # Both ways: always side by side, the higher number on the right.
    client(comp, "simple", "3600")
    second = simple(row(comp))
    for number, moves in ((1, 1), (2, -1)):
        go(bar, number)
        seen = [(white(r), simple(r)) for r in watch(comp, 1.4)]
        both = [(w, s) for w, s in seen if w and s]
        print(f"to {number}: white ends, the other begins", [(w[1], s[0]) for w, s in both])
        assert len(both) >= 3, seen
        assert all(8 <= s[0] - w[1] <= 24 for w, s in both), both
        assert all((b[0][1] - a[0][1]) * moves >= 0 for a, b in zip(both, both[1:])), both
        assert seen[-1] == ((first, None) if number == 1 else (None, second)), seen[-1]

    # Back on the way: it returns from where it is, and ends as before.
    go(bar, 1)
    time.sleep(0.1)
    go(bar, 2)
    seen = [simple(r) for r in watch(comp, 1.4)]
    lefts = [s[0] for s in seen if s]
    print("turned back", lefts)
    assert len(lefts) == len(seen) and lefts == sorted(lefts, reverse=True) and seen[-1] == second, seen
    assert comp.stop()

# What a scrolled workspace has beyond its edge does not reach into the one beside it: the gap between them stays.
comp = Compositor(config=CONFIG)
bar = Bar(comp.sock)
for _ in range(3):
    last = client(comp, "subsurface", "3600")
# Three columns of half the width; the first is made narrower, so that the third shows in part.
comp.key("alt+h")
comp.key("alt+h")
comp.key("alt+minus")
comp.key("alt+minus")
time.sleep(0.5)
pixels = row(comp)
columns = [x for x in range(1, 1280) if pixels[x] == WHITE != pixels[x - 1]]
assert columns[-1] in range(900, 1260), f"{columns}: the third column does not show in part"
assert bar.send("new-workspace 1") == "v1 ok"
time.sleep(1.2)
client(comp, "simple", "3600")
for number in (1, 2):
    go(bar, number)
    gaps = []
    for pixels in watch(comp, 1.2):
        if white(pixels) and (other := simple(pixels)) and other[0] > 20:
            gaps.append(sum(pixel == BACKGROUND for pixel in pixels[other[0] - 10:other[0]]))
    print(f"gaps on the way to {number}", gaps)
    assert len(gaps) >= 3 and min(gaps) >= 3, gaps
# A window closed while it moves out is gone; one that opens meanwhile is there in the end.
go(bar, 1)
time.sleep(1.2)
go(bar, 2)
opened = subprocess.Popen(["./target/debug/splice-test-client", "simple", "3600"], env=comp.env())
last.kill()
time.sleep(1.5)
assert white(row(comp)) is None and simple(row(comp))[1] > 1260
assert comp.stop()

# A fullscreen window moves out as well; a sticky one stays where it is.
comp = Compositor(config=CONFIG + "\n[[rules]]\napp_id = 'splice.test.sticky'\nsticky = true\n")
bar = Bar(comp.sock)
fullscreen = client(comp, "fullscreen", "00FF00", "60")
assert span(row(comp), lambda pixel: pixel == GREEN) == (0, 1279)
assert bar.send("new-workspace 1") == "v1 ok"
edges = [s[1] for s in (span(r, lambda pixel: pixel == GREEN) for r in watch(comp, 1.4)) if s]
print("fullscreen moves out", edges)
assert len([edge for edge in edges if edge < 1279]) >= 3 and edges == sorted(edges, reverse=True), edges
client(comp, "simple", "3600")
assert bar.send("new-workspace 1") == "v1 ok"
time.sleep(1.2)
client(comp, "named", "3600", "splice.test.sticky", "-")
place = span(row(comp), lambda pixel: pixel == BLACK)
assert place, "the sticky window is not there"
go(bar, 2)
stays = {span(r, lambda pixel: pixel == BLACK) for r in watch(comp, 1.2)}
assert stays == {place}, (place, stays)
assert comp.stop()
# This client does not notice that the compositor is gone.
fullscreen.kill()

# A window kept out of captures is black in them on its way out and in.
comp = Compositor(config=CONFIG + SECRET)
bar = Bar(comp.sock)
client(comp, "simple", "3600")
assert span(row(comp), lambda pixel: pixel == BLACK), "the window is not blanked"
assert bar.send("new-workspace 1") == "v1 ok"
seen = watch(comp, 1.2)
client(comp, "subsurface", "3600")
go(bar, 1)
seen += watch(comp, 1.2)
blanked = {span(r, lambda pixel: pixel == BLACK) for r in seen}
print("blanked in", len(blanked), "places")
assert len(blanked) >= 5 and not any(simple(r) for r in seen), "the window shows in captures"
assert comp.stop()

# A window whose client has not drawn yet does not slide in as an empty frame.
comp = Compositor(config=CONFIG)
bar = Bar(comp.sock)
client(comp, "simple", "3600", "5000")
assert bar.send("new-workspace 1") == "v1 ok"
time.sleep(1.2)
go(bar, 1)
assert all(set(r) == {BACKGROUND} for r in watch(comp, 1.2)), "a frame without a picture"
assert wait(lambda: (simple(row(comp)) or (0, 0))[1] > 1260, 10), "the window does not appear"
assert comp.stop()

# The other monitor does not move.
comp = Compositor(config=CONFIG + "\n[[rules]]\napp_id = 'splice.test.simple'\noutput = 'virtual-1'\n", extra_env={"SPLICE_VIRTUAL_OUTPUTS": "1"})
bar = Bar(comp.sock)
client(comp, "subsurface", "3600")
client(comp, "simple", "3600")
there = simple(row(comp, "virtual-1"))
assert there, "the window is not on the other monitor"
assert bar.send("new-workspace 1") == "v1 ok"
assert {simple(r) for r in watch(comp, 0.8, "virtual-1")} == {there}, "the other monitor moves"
assert comp.stop()

# The overview zooms into the workspace picked in it (within animation_ms): nothing slides after that.
comp = Compositor(config=CONFIG)
bar = Bar(comp.sock)
client(comp, "subsurface", "3600")
full = white(row(comp))
assert bar.send("new-workspace 1") == "v1 ok"
time.sleep(1.2)
client(comp, "simple", "3600")
comp.key("alt+Tab")
time.sleep(0.4)
comp.key("1")
bar.until(lambda s: s[0]["active"] == 1)
time.sleep(0.3)
assert white(row(comp)) == full, "the workspace slides after the overview"
assert comp.stop()
print("OK")
