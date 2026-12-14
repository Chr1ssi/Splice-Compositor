"""The cyberdeck's toasts show the time they have left: a thin bar along the bottom of the toast that shrinks as the
time runs out (the compositor draws it and redraws it every frame while a toast runs out).

Needs dbus-daemon, busctl, grim and `cargo build --workspace`. Run from the repository root with $DISPLAY set:
    PYTHONPATH=tests python3 tests/toast_bar_smoke.py
"""
import os, shutil, subprocess, sys, tempfile, time
from smoke_support import Compositor, private_bus, wait

for tool in ("dbus-daemon", "busctl", "grim"):
    if not shutil.which(tool):
        print(f"SKIP: {tool} is not installed")
        sys.exit(0)

WIDTH = 1280
# The toast column: 390 wide at the right, below the bar; a toast with a title alone is well within 120 rows.
COLUMN = (WIDTH - 8 - 390, 46, 390, 120)

work = tempfile.mkdtemp()
os.makedirs(f"{work}/session")
bus_command, address = private_bus(f"{work}/session")
processes = [subprocess.Popen(bus_command)]
assert wait(lambda: os.path.exists(f"{work}/session/bus")), "no bus"
env = dict(os.environ, DBUS_SESSION_BUS_ADDRESS=address)


def notify(summary, timeout):
    result = subprocess.run(["busctl", f"--address={address}", "call", "org.freedesktop.Notifications",
                             "/org/freedesktop/Notifications", "org.freedesktop.Notifications", "Notify", "susssasa{sv}i",
                             "", "0", "", summary, "", "0", "0", str(timeout)], env=env, capture_output=True, text=True, timeout=10)
    assert result.returncode == 0, result.stderr


def column(comp):
    x, y, w, h = COLUMN
    shot = subprocess.run(["grim", "-g", f"{x},{y} {w}x{h}", "-t", "ppm", "-"], env=comp.env(), capture_output=True,
                          check=True, timeout=15).stdout
    data = shot[-w * h * 3:]
    return [[data[(row * w + col) * 3:(row * w + col) * 3 + 3] for col in range(w)] for row in range(h)]


try:
    extra = {"DBUS_SESSION_BUS_ADDRESS": address, "DBUS_SYSTEM_BUS_ADDRESS": "unix:path=/nonexistent",
             "PIPEWIRE_RUNTIME_DIR": "/nonexistent"}
    comp = Compositor(top="builtin_shell = true\n", config='[appearance]\nstyle = "cyberdeck"\n', extra_env=extra)
    assert wait(lambda: subprocess.run(["busctl", f"--address={address}", "status", "org.freedesktop.Notifications"],
                                       capture_output=True).returncode == 0, 15), "the notification service did not come"
    subprocess.run(["xdotool", "mousemove", "300", "500"], check=True)
    time.sleep(2)

    empty = column(comp)
    notify("Zeitbalken", 6000)
    # Under load the toast may take a while to show: start from its first picture.
    assert wait(lambda: column(comp) != empty, 5), "no toast"
    time.sleep(0.5)
    early = column(comp)
    time.sleep(2)
    late = column(comp)
    # What changed between the two pictures is the bar's end: a strip at most two rows high, which was longer before.
    changed = [(row, col) for row in range(COLUMN[3]) for col in range(COLUMN[2]) if early[row][col] != late[row][col]]
    assert changed, "nothing of the toast changed while its time ran"
    rows = sorted({row for row, _ in changed})
    assert rows[-1] - rows[0] <= 2, f"more than the bar changed: rows {rows}"
    bar_row = rows[0]
    # The card's own color in that row, short of the cut corner at the right (and the bar's end, short of it too).
    background = late[bar_row][COLUMN[2] - 20]
    lit = lambda picture: max([col for col in range(COLUMN[2] - 20) if picture[bar_row][col] != background], default=-1)
    assert lit(early) > lit(late) > 0, (lit(early), lit(late))
    # About a third of the time went between the pictures (more if grim was slow): the bar lost about as much.
    lost = (lit(early) - lit(late)) / (COLUMN[2] - 6)
    assert 0.2 < lost < 0.6, lost
    print(f"the bar shrinks with the time (row {bar_row}, {lit(early)} -> {lit(late)} pixels) OK")
    assert comp.stop()
    print("OK")
finally:
    for process in processes:
        process.terminate()
