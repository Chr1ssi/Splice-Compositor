"""An X11 window with an input shape (a click-through overlay), for overlay_smoke.py.

Prints whether its frame carries the same input shape (before the map and after a change) and whether it got the
whole screen. Xlib and XShape through ctypes: the smoke shell has libX11 and libXext but no Python X bindings.
"""
import ctypes, time
from ctypes import POINTER, Structure, Union, byref, c_char_p, c_int, c_long, c_short, c_uint, c_ulong, c_ushort, c_void_p

CONFIGURE_NOTIFY, STRUCTURE_NOTIFY_MASK, SHAPE_INPUT, SHAPE_SET, UNSORTED = 22, 1 << 17, 2, 0, 0


class XClassHint(Structure):
    _fields_ = [("res_name", c_char_p), ("res_class", c_char_p)]


class XRectangle(Structure):
    _fields_ = [("x", c_short), ("y", c_short), ("width", c_ushort), ("height", c_ushort)]


class XConfigureEvent(Structure):
    _fields_ = [("type", c_int), ("serial", c_ulong), ("send_event", c_int), ("display", c_void_p), ("event", c_ulong),
                ("window", c_ulong), ("x", c_int), ("y", c_int), ("width", c_int), ("height", c_int)]


class XEvent(Union):
    _fields_ = [("type", c_int), ("configure", XConfigureEvent), ("pad", c_long * 24)]


x = ctypes.CDLL("libX11.so.6")
xext = ctypes.CDLL("libXext.so.6")
x.XOpenDisplay.argtypes = [c_char_p]
x.XOpenDisplay.restype = c_void_p
x.XDefaultRootWindow.argtypes = [c_void_p]
x.XDefaultRootWindow.restype = c_ulong
x.XDisplayWidth.argtypes = x.XDisplayHeight.argtypes = [c_void_p, c_int]
x.XCreateSimpleWindow.argtypes = [c_void_p, c_ulong, c_int, c_int, c_uint, c_uint, c_uint, c_ulong, c_ulong]
x.XCreateSimpleWindow.restype = c_ulong
x.XSetClassHint.argtypes = [c_void_p, c_ulong, POINTER(XClassHint)]
x.XSelectInput.argtypes = [c_void_p, c_ulong, c_long]
x.XMapWindow.argtypes = [c_void_p, c_ulong]
x.XPending.argtypes = [c_void_p]
x.XNextEvent.argtypes = [c_void_p, POINTER(XEvent)]
x.XSync.argtypes = [c_void_p, c_int]
x.XQueryTree.argtypes = [c_void_p, c_ulong, POINTER(c_ulong), POINTER(c_ulong), POINTER(POINTER(c_ulong)), POINTER(c_uint)]
x.XFree.argtypes = [c_void_p]
xext.XShapeCombineRectangles.argtypes = [c_void_p, c_ulong, c_int, c_int, c_int, POINTER(XRectangle), c_int, c_int, c_int]
xext.XShapeGetRectangles.argtypes = [c_void_p, c_ulong, c_int, POINTER(c_int), POINTER(c_int)]
xext.XShapeGetRectangles.restype = POINTER(XRectangle)

display = x.XOpenDisplay(None)
assert display, "no X display"
screen = (x.XDisplayWidth(display, 0), x.XDisplayHeight(display, 0))
window = x.XCreateSimpleWindow(display, x.XDefaultRootWindow(display), 0, 0, 200, 100, 0, 0, 0)
x.XSetClassHint(display, window, byref(XClassHint(b"shapedoverlay", b"ShapedOverlay")))


def shape(rect):
    xext.XShapeCombineRectangles(display, window, SHAPE_INPUT, 0, 0, byref(XRectangle(*rect)), 1, SHAPE_SET, UNSORTED)
    x.XSync(display, 0)


def frame_shape():
    root, parent, children, count = c_ulong(), c_ulong(), POINTER(c_ulong)(), c_uint()
    x.XQueryTree(display, window, byref(root), byref(parent), byref(children), byref(count))
    if children:
        x.XFree(children)
    n, ordering = c_int(), c_int()
    rects = xext.XShapeGetRectangles(display, parent.value, SHAPE_INPUT, byref(n), byref(ordering))
    found = [(rects[i].x, rects[i].y, rects[i].width, rects[i].height) for i in range(n.value)]
    if rects:
        x.XFree(rects)
    return parent.value != root.value, found


def events(seconds):
    sizes, event, end = [], XEvent(), time.time() + seconds
    while time.time() < end:
        if not x.XPending(display):
            time.sleep(0.01)
            continue
        x.XNextEvent(display, byref(event))
        if event.type & 0x7F == CONFIGURE_NOTIFY:
            sizes.append((event.configure.width, event.configure.height))
    return sizes


# Shaped before the map, like the overlay that sets its shape first.
shape((10, 10, 20, 20))
x.XSelectInput(display, window, STRUCTURE_NOTIFY_MASK)
x.XMapWindow(display, window)
sizes = events(2)
before = frame_shape()
shape((30, 40, 5, 6))
events(1)
after = frame_shape()
ok = (before == (True, [(10, 10, 20, 20)]) and after == (True, [(30, 40, 5, 6)]) and sizes and sizes[-1] == screen)
print(f"x11-overlay {'OK' if ok else 'FAILED'}: screen {screen}, sizes {sizes}, frame {before} then {after}", flush=True)
time.sleep(60)
