#!/usr/bin/env python3
"""Windows go to VR and come back to the same place, whatever the monitors: the GNOME extension in
private headless GNOMEs, each with other monitors (sizes, scales, rotation, positions), and
halcyon-host --headless-bridge. Normal, maximized, fullscreen, half-tiled and X11 windows. About a minute.

Usage: tools/monitor-test.py [--keep] [SETUP...]    (build with tools/build-host.sh first)
"""
import atexit
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.path.join(ROOT, os.environ.get("HALCYON_TARGET_DIR", "target/host"), "release")
UUID = "halcyon@halcyon.local"
KEEP = "--keep" in sys.argv
# Each monitor: its mode, then x, y, scale, transform (1: turned a quarter) and whether it is the primary one.
SETUPS = {
    "laptop": [("1366x768", 0, 0, 1, 0, True)],
    "primary-right": [("1920x1080", 0, 0, 1, 0, False), ("1920x1080", 1920, 0, 1, 0, True)],
    "stacked": [("1920x1080", 320, 0, 1, 0, False), ("2560x1440", 0, 1080, 1, 0, True)],
    "portrait": [("1920x1080", 0, 0, 1, 1, False), ("2560x1440", 1080, 322, 1, 0, True)],
    "large-portrait": [("2560x1440", 0, 0, 1, 1, False), ("2560x1440", 1440, 500, 1, 0, True)],
    "fractional": [("2560x1440", 0, 0, 1.25, 0, True), ("1920x1080", 2048, 72, 1, 0, False)],
    "two-scales": [("3840x2160", 0, 0, 2, 0, True), ("1920x1080", 1920, 0, 1, 0, False)],
    "three-4k": [("3840x2160", 0, 0, 1, 0, False), ("3840x2160", 3840, 0, 1, 0, True), ("3840x2160", 7680, 0, 1, 0, False)],
}
NAMES = [a for a in sys.argv[1:] if a in SETUPS]


def outside(name):
    tmp = tempfile.mkdtemp(prefix="halcyon-test-")
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY")}
    for d in ("CONFIG_HOME", "DATA_HOME", "CACHE_HOME", "STATE_HOME", "RUNTIME_DIR"):
        env["XDG_" + d] = os.path.join(tmp, d.lower())
        os.makedirs(env["XDG_" + d], mode=0o700)
    os.symlink(os.path.join(os.environ["XDG_RUNTIME_DIR"], "pipewire-0"), env["XDG_RUNTIME_DIR"] + "/pipewire-0")
    os.makedirs(env["XDG_DATA_HOME"] + "/gnome-shell/extensions")
    os.symlink(f"{ROOT}/gnome-extension/{UUID}", f"{env['XDG_DATA_HOME']}/gnome-shell/extensions/{UUID}")
    os.makedirs(env["XDG_CONFIG_HOME"] + "/halcyon")
    open(env["XDG_CONFIG_HOME"] + "/halcyon/trust-all-callers-in-headless-test-shell", "w").close()
    env.update(GSETTINGS_BACKEND="keyfile", XDG_CURRENT_DESKTOP="GNOME", GTK_A11Y="none", GDK_DEBUG="no-portals", TEST_TMP=tmp)
    try:
        code = subprocess.run(["timeout", "-k", "3", "80", "dbus-run-session", "--", sys.executable, os.path.abspath(__file__), name],
                              env=env, stderr=open(tmp + "/err", "w"), stdout=open(tmp + "/out", "w")).returncode
        err = open(tmp + "/err").read()
        trace = err[err.index("Traceback"):][:1500] if "Traceback" in err else ""
        print(f"== {name}\n" + open(tmp + "/out").read() + trace + (f"logs: {tmp}" if KEEP else ""), flush=True)
        return code
    finally:
        if not KEEP:
            shutil.rmtree(tmp, ignore_errors=True)


if "TEST_TMP" not in os.environ:
    with ThreadPoolExecutor(max(1, min(len(SETUPS), (os.cpu_count() or 4) // 3))) as pool:
        sys.exit(max(pool.map(outside, NAMES or SETUPS)))

from gi.repository import Gio, GLib  # noqa: E402

TMP = os.environ["TEST_TMP"]
DISPLAYS = "org.gnome.Mutter.DisplayConfig"
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
children = []
results = []


def spawn(name, args, **kw):
    children.append(subprocess.Popen(args, stdout=open(f"{TMP}/{name}.log", "w"), stderr=subprocess.STDOUT, **kw))


@atexit.register
def stop_all():
    for p in reversed(children):
        p.terminate()
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()


def wait(what, seconds, ready):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        try:
            if r := ready():
                return r
        except (GLib.Error, AssertionError):
            pass
        time.sleep(0.05)
    print("TIMEOUT waiting for", what, flush=True)
    return None


def shell(js):
    ok, out = bus.call_sync("org.gnome.Shell", "/org/gnome/Shell", "org.gnome.Shell", "Eval",
                            GLib.Variant("(s)", (js,)), None, 0, 8000, None).unpack()
    assert ok, out
    return json.loads(out) if out else None


def act(js):
    shell(f"(() => {{ {js}; return 1; }})()")


def displays(method, args=None):
    return bus.call_sync(DISPLAYS, "/org/gnome/Mutter/DisplayConfig", DISPLAYS, method, args, None, 0, 8000, None).unpack()


def monitors():
    return sorted((m[5][0][0], m[0], m[1], round(m[2], 3), m[3], m[4]) for m in displays("GetCurrentState")[2])


def layout():
    return shell("halcyon._layout()")


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("PASS" if ok else "FAIL", name, "|", detail, flush=True)


def arrange(setup):
    """Sets the monitors up and saves that, as a user does in Settings."""
    serial, now = displays("GetCurrentState")[:2]
    config = []
    for (spec, modes, _), (_, x, y, scale, transform, primary) in zip(sorted(now, key=lambda m: m[0][0]), setup):
        mode = modes[0]
        config.append((x, y, min(mode[5], key=lambda s: abs(s - scale)), transform, primary, [(spec[0], mode[0], {})]))
    displays("ApplyMonitorsConfig", GLib.Variant("(uua(iiduba(ssa{sv}))a{sv})", (serial, 2, config, {})))
    wait("the question whether to keep it", 5, lambda: shell("!!Main.layoutManager.modalDialogGroup.get_children().find(d => d._onSuccess)"))
    act("Main.layoutManager.modalDialogGroup.get_children().find(d => d._onSuccess)._onSuccess()")
    wait("the saved monitors", 5, lambda: os.path.exists(os.environ["XDG_CONFIG_HOME"] + "/monitors.xml"))
    time.sleep(0.7)


WINDOWS = ["Normal", "NormalLast", "Maximized", "Fullscreen", "Tiled", "X11"]
FIRST = ("Normal", "Fullscreen", "Tiled")  # on the first monitor, the others on the last


def main(name):
    subprocess.run(["gsettings", "set", "org.gnome.shell", "enabled-extensions", f"['{UUID}']"])
    subprocess.run(["gsettings", "set", "org.gnome.shell", "welcome-dialog-last-shown-version", "99"])
    virtual = [a for m in SETUPS[name] for a in ("--virtual-monitor", m[0])]
    spawn("shell", ["gnome-shell", "--headless", "--unsafe-mode", "--wayland-display", "halcyon-test", *virtual])
    wait("the shell", 25, lambda: shell("Main.layoutManager._startingUp") is False)
    act("Main.overview.hide(); globalThis.halcyon = Main.extensionManager.lookup('" + UUID + "').stateObj;"
        "globalThis.win = t => global.get_window_actors().map(a => a.meta_window).find(w => w.get_title() === t)")
    # The desk's monitors are virtual here, too: the extension must take them for real ones.
    act("const all = halcyon._existingVirtualConnectors.bind(halcyon), desk = all();"
        "halcyon._existingVirtualConnectors = () => all().filter(c => !desk.includes(c))")
    arrange(SETUPS[name])
    before_monitors = monitors()

    wayland = {**os.environ, "WAYLAND_DISPLAY": "halcyon-test", "GDK_BACKEND": "wayland"}
    x11 = {**os.environ, "GDK_BACKEND": "x11", "DISPLAY": shell("imports.gi.GLib.getenv('DISPLAY')"),
           "XAUTHORITY": shell("imports.gi.GLib.getenv('XAUTHORITY')") or ""}
    for t in WINDOWS:
        spawn(t, [sys.executable, ROOT + "/tools/test_window.py", t, "808080", "static"], env=x11 if t == "X11" else wayland)
    for t in WINDOWS:
        wait(t, 10, lambda: shell(f"!!win('{t}')"))
    time.sleep(0.8)
    for t in WINDOWS:
        i = "0" if t in FIRST else "Main.layoutManager.monitors.length - 1"
        act(f"const w = win('{t}'), a = w.get_work_area_for_monitor({i}), part = (n, f) => Math.floor(n * f); w.move_to_monitor({i});"
            "w.move_resize_frame(false, a.x + part(a.width, 0.11), a.y + part(a.height, 0.11), part(a.width, 0.55), part(a.height, 0.6))")
    time.sleep(0.8)
    act("win('Maximized').maximize(); win('Fullscreen').make_fullscreen(); win('Tiled').activate(global.get_current_time())")
    time.sleep(0.8)
    act("const {Clutter, GLib} = imports.gi; globalThis.keys = global.stage.context.get_backend().get_default_seat()"
        ".create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);"
        "for (const [k, down] of [[Clutter.KEY_Super_L, 1], [Clutter.KEY_Left, 1], [Clutter.KEY_Left, 0], [Clutter.KEY_Super_L, 0]])"
        "    keys.notify_keyval(GLib.get_monotonic_time(), k, down)")
    time.sleep(0.8)

    def desk():
        return {t: shell(f"(w => {{ const r = w.get_frame_rect(); return [r.x, r.y, r.width, r.height, halcyon._monitorConnector("
                         f"w.get_monitor()), w.get_maximize_flags(), w.is_fullscreen()]; }})(win('{t}'))") for t in WINDOWS}

    before = desk()
    # GNOME doesn't tile windows on portrait monitors.
    check("the windows are set up", before["Maximized"][5] == 3 and before["Fullscreen"][6] and
          (before["Tiled"][5] == 2 or SETUPS[name][0][4] == 1), str(before))

    def same(what):
        now = desk()
        check(what, now == before, "; ".join(f"{t}: {before[t]} -> {now[t]}" for t in WINDOWS if now[t] != before[t]))

    spawn("host", [BIN + "/halcyon-host", "--dev", "--headless-bridge", "--fake-aim", "--no-voice", "--no-agent", "--size", "3840x2160",
                   "--scale", "2.5"], cwd=ROOT, env={**os.environ, "RUST_LOG": "info"})
    if not wait("the dashboard monitor", 25, lambda: layout()["ready"]):
        return check("the dashboard opens", False)
    time.sleep(1.8)
    act("for (const w of [...halcyon._tiles]) halcyon._returnWindow(w)")
    time.sleep(1)
    same("opening the dashboard leaves the desk's windows alone")

    act("halcyon._showWindow(win('Normal'), true)")
    time.sleep(0.8)
    act("halcyon._sizes.set(win('Normal'), {width: 1900, height: 1000}); halcyon._retile()")
    check("the dashboard monitor grows", wait("it", 5, lambda: monitors() and layout()["monitor"]["width"] > 1900), str(layout()["monitor"]))
    time.sleep(1.8)
    act("halcyon._returnWindow(win('Normal'))")
    time.sleep(1)
    same("so does making a window larger in VR")

    show = "".join(f"halcyon._showWindow(win('{t}'), true, 0, true);" for t in WINDOWS)
    act(show)
    check("all windows are shown in VR", wait("them", 6, lambda: len(layout()["tiles"]) == len(WINDOWS) and not layout()["blocked"]),
          str(layout()["blocked"]))
    time.sleep(0.5)
    act("for (const w of [...halcyon._tiles]) halcyon._returnWindow(w)")
    time.sleep(1.5)
    same("they come back to where they were")

    act(show)
    wait("all of them again", 6, lambda: len(layout()["tiles"]) == len(WINDOWS) and not layout()["blocked"])
    act("halcyon._closeDashboard(true)")
    time.sleep(3.5)
    same("also when the dashboard closes")
    check("the monitors are as before", monitors() == before_monitors, str(monitors()))
    errors = [x for x in open(f"{TMP}/shell.log").read().split("\n") if "JS ERROR" in x or "Extension halcyon" in x]
    check("the extension logged no errors", not errors, "\n".join(errors[:5]))


main(next(a for a in sys.argv[1:] if a in SETUPS))
print(f"{sum(results)} of {len(results)} checks passed")
sys.exit(0 if results and all(results) else 1)
