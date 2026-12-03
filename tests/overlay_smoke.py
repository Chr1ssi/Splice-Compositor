"""Overlays (`overlay` rule): a see-through X11 window that covers its monitor and lets clicks through.

Needs Xwayland and libXext. Run from the repository root with $DISPLAY set:
    PYTHONPATH=tests python3 tests/overlay_smoke.py
"""
import time
from smoke_support import Bar, Compositor, wait

CONFIG = """
[[rules]]
app_id = "ShapedOverlay"
overlay = true
"""


def log(comp):
    return open(comp.dir + "/log").read()


comp = Compositor(config=CONFIG, windows=1, extra_args="python3 tests/x11_overlay.py & ")
bar = Bar(comp.sock)
assert wait(lambda: "x11-overlay " in log(comp), 20), "the client reported nothing\n" + log(comp)[-1500:]
assert "x11-overlay OK" in log(comp), [line for line in log(comp).splitlines() if "x11-overlay" in line]
print("the frame carries the client's input shape, and the overlay covers the screen OK")
# The overlay takes no column: the ordinary window alone fills the workspace, nothing to scroll to.
time.sleep(0.5)
bar.poll()
assert not bar.state[0]["left"] and not bar.state[0]["right"], bar.state
print("the overlay takes no column OK")
assert comp.process.poll() is None, "the compositor died"
assert comp.stop()
print("OK")
