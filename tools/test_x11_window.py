#!/usr/bin/env python3
"""A bare X11 window without a title bar from GNOME, like those of Steam and Electron apps. Prints
its place and size as the X server has them (GEOMETRY x y width height) whenever they change.

Usage: test_x11_window.py TITLE
"""
import ctypes
import sys
import time

X = ctypes.CDLL("libX11.so.6")
X.XOpenDisplay.restype = ctypes.c_void_p
X.XDefaultRootWindow.restype = X.XCreateSimpleWindow.restype = X.XInternAtom.restype = ctypes.c_ulong
display = ctypes.c_void_p(X.XOpenDisplay(None))
root = ctypes.c_ulong(X.XDefaultRootWindow(display))
window = ctypes.c_ulong(X.XCreateSimpleWindow(display, root, 0, 0, 600, 400, 0, ctypes.c_ulong(0), ctypes.c_ulong(0x806040)))
X.XStoreName(display, window, sys.argv[1].encode())
hints = ctypes.c_ulong(X.XInternAtom(display, b"_MOTIF_WM_HINTS", 0))
X.XChangeProperty(display, window, hints, hints, 32, 0, (ctypes.c_long * 5)(2, 0, 0, 0, 0), 5)  # no decorations
X.XMapWindow(display, window)

last = None
while True:
    x, y, w, h, border, depth = (ctypes.c_int() for _ in range(6))
    child = ctypes.c_ulong()
    X.XGetGeometry(display, window, ctypes.byref(child), ctypes.byref(x), ctypes.byref(y), ctypes.byref(w), ctypes.byref(h),
                   ctypes.byref(border), ctypes.byref(depth))
    X.XTranslateCoordinates(display, window, root, 0, 0, ctypes.byref(x), ctypes.byref(y), ctypes.byref(child))
    now = (x.value, y.value, w.value, h.value)
    if now != last:
        print("GEOMETRY", *now, flush=True)
        last = now
    time.sleep(0.05)
