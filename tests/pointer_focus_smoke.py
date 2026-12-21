"""A pointer locked by a window (a game's mouse look) is released when its workspace is no
longer shown, against the nested compositor. A locked pointer produces no motion, so pointer
focus has to follow the layout, not only the mouse.
Needs xdotool. Run from the repository root with $DISPLAY set:
    PYTHONPATH=tests python3 tests/pointer_focus_smoke.py
"""
import subprocess, time
from smoke_support import Bar, Compositor, wait

CLIENT = "./target/debug/splice-test-client"


def log(comp):
    return open(comp.dir + "/log").read()


def hover(x, y):
    """Move the pointer over the nested window (two steps, so motion arrives)."""
    window = subprocess.check_output(["xdotool", "search", "--onlyvisible", "--name", "Smithay"]).split()[0].decode()
    for dx in (0, 5):
        subprocess.run(["xdotool", "mousemove", "--window", window, str(x + dx), str(y + dx)], check=True)
        time.sleep(0.2)


# --- A locked pointer is released when another workspace is shown.
comp = Compositor(extra_args=f"{CLIENT} pointer 60 lock & ")
bar = Bar(comp.sock)
assert wait(lambda: "pointer client ready" in log(comp), 15), "the client did not start"
bar.until(lambda s: s[0]["workspaces"].get(1))
time.sleep(1)
hover(60, 60)
assert wait(lambda: "pointer locked" in log(comp), 5), "the pointer was not locked"
assert bar.send("new-workspace 1") == "v1 ok"
assert wait(lambda: "pointer unlocked" in log(comp) and "pointer leave" in log(comp), 5), \
    "the hidden window kept the pointer and its lock"
assert comp.stop()
print("locked pointer OK")


# --- Another button clicked during a window drag does not leave the pointer with the client.
def xdotool(*args):
    subprocess.run(["xdotool", *args], check=True)
    time.sleep(0.2)


def pointer_events(comp):
    return [line for line in log(comp).splitlines() if line in ("pointer enter", "pointer leave")]


comp = Compositor(extra_args=f"{CLIENT} pointer 60 & sleep 1; {CLIENT} simple 60 & ")
assert wait(lambda: "pointer client ready" in log(comp) and log(comp).count("new window") == 2, 15), "the clients did not start"
time.sleep(1)
window = subprocess.check_output(["xdotool", "search", "--onlyvisible", "--name", "Smithay"]).split()[0].decode()
xdotool("windowfocus", window)
hover(60, 60)
assert wait(lambda: pointer_events(comp)[-1:] == ["pointer enter"], 5), "the pointer did not enter the window"
xdotool("keydown", "alt")
xdotool("mousedown", "3")
hover(50, 60)
xdotool("click", "2")
xdotool("mouseup", "3")
xdotool("keyup", "alt")
hover(700, 60)
assert wait(lambda: pointer_events(comp)[-1] == "pointer leave", 5), "the client kept the pointer after the drag"
# A click and its release still arrive: the pointer stays with the client while the button is down, not longer.
hover(60, 60)
assert wait(lambda: pointer_events(comp)[-1] == "pointer enter", 5), "the pointer did not come back"
xdotool("mousedown", "1")
hover(700, 60)
assert pointer_events(comp)[-1] == "pointer enter", "a held button did not keep the pointer with the client"
xdotool("mouseup", "1")
hover(710, 70)
assert wait(lambda: pointer_events(comp)[-1] == "pointer leave", 5), "the client kept the pointer after the click"
assert comp.stop()
print("button during a drag OK")
print("OK")
