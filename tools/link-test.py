#!/usr/bin/env python3
"""Links between a real Firefox and VR, without a headset, in a private headless GNOME and a private
headless KWin, at the same time, with an empty profile and pages from this computer only.

Usage: tools/link-test.py [--keep] [gnome|kde]...    (build with tools/build-host.sh first; needs Firefox)
"""
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor

sys.dont_write_bytecode = True
import test_leftovers  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN = os.path.join(ROOT, os.environ.get("HALCYON_TARGET_DIR", "target/host"), "release")
UUID = "halcyon@halcyon.local"
KEEP = "--keep" in sys.argv
ALL = ("gnome", "kde")
PARTS = [a for a in sys.argv[1:] if a in ALL]

PREFS = {
    "browser.shell.checkDefaultBrowser": False, "browser.aboutwelcome.enabled": False, "browser.startup.homepage_override.mstone": "ignore",
    "datareporting.policy.dataSubmissionEnabled": False, "toolkit.telemetry.reportingpolicy.firstRun": False, "app.normandy.enabled": False,
    "browser.startup.page": 0, "browser.newtabpage.enabled": False, "app.update.enabled": False, "browser.search.update": False,
    "extensions.getAddons.cache.enabled": False, "network.captive-portal-service.enabled": False, "network.connectivity-service.enabled": False,
    "services.settings.server": "http://127.0.0.1:9", "browser.safebrowsing.provider.mozilla.updateURL": "", "browser.region.network.url": "",
    "browser.sessionstore.resume_from_crash": False, "termsofuse.bypassNotification": True, "browser.preonboarding.enabled": False,
}


def outside(part):
    tmp = tempfile.mkdtemp(prefix="halcyon-test-")
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "AT_SPI_BUS_ADDRESS")}
    for name in ("CONFIG_HOME", "DATA_HOME", "CACHE_HOME", "STATE_HOME", "RUNTIME_DIR"):
        env["XDG_" + name] = os.path.join(tmp, name.lower())
        os.makedirs(env["XDG_" + name], mode=0o700)
    os.symlink(os.path.join(os.environ["XDG_RUNTIME_DIR"], "pipewire-0"), env["XDG_RUNTIME_DIR"] + "/pipewire-0")
    os.makedirs(env["XDG_CONFIG_HOME"] + "/halcyon")
    open(env["XDG_CONFIG_HOME"] + "/halcyon/trust-all-callers-in-headless-test-shell", "w").close()
    if part == "gnome":
        os.makedirs(env["XDG_DATA_HOME"] + "/gnome-shell/extensions")
        os.symlink(f"{ROOT}/gnome-extension/{UUID}", f"{env['XDG_DATA_HOME']}/gnome-shell/extensions/{UUID}")
        env.update(XDG_CURRENT_DESKTOP="GNOME")
    else:
        env.update(HALCYON_KDE_NO_REFRESH="1", HALCYON_TARGET_DIR=os.path.dirname(BIN), XDG_CURRENT_DESKTOP="KDE")
        subprocess.run([ROOT + "/tools/install-kde.sh"], env=env, check=True, stdout=subprocess.DEVNULL)
    env.update(GSETTINGS_BACKEND="keyfile", GDK_DEBUG="no-portals", TEST_TMP=tmp, HOME=tmp, WAYLAND_DISPLAY="halcyon-test", GDK_BACKEND="wayland",
               MOZ_ENABLE_WAYLAND="1", RUST_LOG=env.get("RUST_LOG", "info"))
    try:
        return subprocess.run(["timeout", "-k", "3", "140", "dbus-run-session", "--", sys.executable, os.path.abspath(__file__), part],
                              env=env, stderr=open(tmp + "/err", "w"), stdout=open(tmp + "/out", "w")).returncode
    finally:
        test_leftovers.end(tmp)
        print(f"== {part}\n" + open(tmp + "/out").read() + (f"logs: {tmp}" if KEEP else ""), flush=True)
        if not KEEP:
            shutil.rmtree(tmp, ignore_errors=True)


if "TEST_TMP" not in os.environ:
    with ThreadPoolExecutor() as pool:
        sys.exit(max(pool.map(outside, PARTS or ALL)))

TMP, PART = os.environ["TEST_TMP"], PARTS[0]
children, results, visits, ids = [], [], [], {}

PAGE = """<!doctype html><title>Page {0}</title><body style="font: 40px sans-serif; background: #cde">Page {0}
<p><textarea id=t rows=4 cols=30 oninput="tell('text-' + encodeURIComponent(this.value))"></textarea>
<script>
const tell = what => fetch('/tell/{0}/' + what, {{keepalive: true}});
if ({1}) setTimeout(() => {{ history.pushState(0, '', '/two?x=1'); document.title = 'Page two'; }}, 300);
addEventListener('pagehide', () => tell('left'));
document.addEventListener('visibilitychange', () => tell(document.visibilityState));
</script>"""


class Pages(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        visits.append(self.path)
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        if not self.path.startswith("/tell"):
            self.wfile.write(PAGE.format(re.sub(r"\W", "", self.path), int(visits.count(self.path) > 1)).encode())

    def log_message(self, *_):
        pass


def spawn(name, args, **kw):
    p = subprocess.Popen(args, stdout=open(f"{TMP}/{name}.log", "w"), stderr=subprocess.STDOUT, text=True, **kw)
    children.append(p)
    return p


def stop_all():
    for p in reversed(children):
        p.terminate()
    for p in children:
        try:
            p.wait(3)
        except subprocess.TimeoutExpired:
            p.kill()


def wait(what, seconds, ready):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        r = ready()
        if r:
            return r
        time.sleep(0.03)
    print("TIMEOUT waiting for", what, flush=True)
    return None


def check(name, ok, detail=""):
    results.append(bool(ok))
    print("PASS" if ok else "FAIL", name, "|", detail, flush=True)


def lines(name):
    return open(f"{TMP}/{name}.log").read().splitlines()


def ctl(*args):
    return subprocess.run([BIN + "/halcyonctl", *args], capture_output=True, text=True).stdout.strip()


def said(n, *what, seconds=5):
    return wait(what, seconds, lambda: next((g for g in lines("host")[n:] if all(w in g for w in what)), None))


def call(method, *args):
    return subprocess.run(["gdbus", "call", "--session", "-d", "org.halcyon.Bridge", "-o", "/org/halcyon/Bridge", "-m", "org.halcyon.Bridge1." + method, *args],
                          capture_output=True, text=True).stdout


def items():
    text = call("ListItems")
    return json.loads(text[text.index("["):text.rindex("]") + 1].replace("\\'", "'").replace("\\\\", "\\")) if "[" in text else []


def host_windows():
    return [w for w in json.loads(ctl("context") or "{}").get("windows", []) if not w.get("popup_of")]


def aim(where, fx=0.5, fy=0.5):
    """A window (by a part of its title) at a fraction of its size, `link` beside it, or a target of `halcyonctl aim`."""
    kind, _, name = where.partition(" ")
    for i, w in enumerate(host_windows() if name else []):
        if w["id"] == ids[name]:  # its title may be an old one
            x, y, width, height = w["source"]
            where = f"link:{i}" if kind == "link" else f"win:{i},{x + fx * width},{y + fy * height}"
            break
    ctl("aim", where)
    time.sleep(0.15)


def press(*buttons):
    for b in buttons:
        ctl("click", b)
        time.sleep(0.15)


def send(name, fx, fy):
    """The first object is taken with the laser, sent to a window with the thumbstick, and let go there."""
    aim("file:0")
    press("grip")
    aim("window " + name, fx, fy)
    press("stick:0,1")
    time.sleep(0.4)
    # No hand is quite still, and a window only takes a drag that it has seen move.
    aim("window " + name, fx + 0.03, fy)
    aim("window " + name, fx + 0.05, fy)
    time.sleep(0.2)
    ctl("capture", f"{TMP}/sent-{name.replace(' ', '-')}")
    press("ungrip")


def new_link(name):
    n = len(lines("host"))
    aim("link " + name)
    time.sleep(0.3)
    ctl("capture", f"{TMP}/button-{name.replace(' ', '-')}")
    press("left")
    got = said(n, "is a link")
    time.sleep(1.3)
    ctl("capture", f"{TMP}/link-{name.replace(' ', '-')}")
    return got


# Says what is dropped or typed in it, and what is on the clipboard when it is clicked.
EDITOR = """
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk
def activate(app):
    w = Gtk.ApplicationWindow(application=app, title="Editor", default_width=700, default_height=500)
    t = Gtk.TextView()
    t.get_buffer().connect("changed", lambda b: print("TEXT", b.get_property("text"), flush=True))
    def read(c, r):
        try: print("CLIPBOARD", c.read_text_finish(r), flush=True)
        except Exception as e: print("CLIPBOARD none", e, flush=True)
    g = Gtk.GestureClick(propagation_phase=Gtk.PropagationPhase.CAPTURE)
    g.connect("released", lambda *_: w.get_clipboard().read_text_async(None, read))
    t.add_controller(g)
    w.set_child(t)
    w.present()
app = Gtk.Application(application_id="org.halcyon.testeditor")
app.connect("activate", activate)
app.run()
"""


def desktop():
    if PART == "gnome":
        subprocess.run(["gsettings", "set", "org.gnome.shell", "enabled-extensions", f"['{UUID}']"])
        subprocess.run(["gsettings", "set", "org.gnome.shell", "welcome-dialog-last-shown-version", "99"])
        subprocess.run(["gsettings", "set", "org.gnome.desktop.interface", "enable-hot-corners", "false"])
        spawn("desktop", ["gnome-shell", "--headless", "--unsafe-mode", "--wayland-display", "halcyon-test", "--virtual-monitor", "1920x1080"])
    else:
        spawn("desktop", ["kwin_wayland", "--virtual", "--width", "1920", "--height", "1080", "--xwayland", "--socket", "halcyon-test",
                          "--no-lockscreen", "--no-global-shortcuts"])
    wait("the desktop", 15, lambda: os.path.exists(os.environ["XDG_RUNTIME_DIR"] + "/halcyon-test"))
    subprocess.run(["dbus-update-activation-environment", "WAYLAND_DISPLAY", "XDG_CURRENT_DESKTOP", "RUST_LOG"])
    time.sleep(2)


def main():
    web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Pages)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    base = f"http://127.0.0.1:{web.server_port}"
    desktop()
    # What the host does before a browser is asked for its page.
    subprocess.run(["gdbus", "call", "--session", "-d", "org.a11y.Bus", "-o", "/org/a11y/bus", "-m", "org.freedesktop.DBus.Properties.Set",
                    "org.a11y.Status", "IsEnabled", "<true>"], stdout=subprocess.DEVNULL)
    # systemd would start it, but not in a session of its own.
    registry = next((p for p in ("/usr/lib/at-spi2-registryd", "/usr/libexec/at-spi2-registryd", "/usr/lib/at-spi2-core/at-spi2-registryd") if os.path.exists(p)), None)
    if registry:
        spawn("registry", [registry])
    os.makedirs(TMP + "/profile")
    with open(TMP + "/profile/user.js", "w") as f:
        f.writelines(f"user_pref({json.dumps(k)}, {json.dumps(v)});\n" for k, v in PREFS.items())
    spawn("firefox", ["firefox", "--new-instance", "--profile", TMP + "/profile", base + "/one"])
    spawn("editor", [sys.executable, "-c", EDITOR])
    spawn("host", [BIN + "/halcyon-host", "--dev", "--headless-bridge", "--fake-aim", "--no-voice", "--no-agent", "--size", "1920x1200"], cwd=ROOT)
    if PART == "gnome":
        time.sleep(0.5)
        subprocess.run(["gdbus", "call", "--session", "-d", "org.gnome.Shell", "-o", "/org/gnome/Shell", "-m", "org.gnome.Shell.Eval",
                        "Main.overview.hide()"], stdout=subprocess.DEVNULL)
    wait("the dashboard", 20, lambda: any("dashboard monitor logical" in g for g in lines("host")))
    ids.update(wait("both windows", 25, lambda: (f := {k: i["id"] for i in items() for k in ("Page one", "Editor") if k in i["title"]}) and len(f) == 2 and f))
    if PART == "gnome":  # it only listens to the host
        show = """(e => { for (const t of ['Page one', 'Editor']) { const w = global.get_window_actors().map(a => a.meta_window).find(w => w.get_title().includes(t));
                  e._showWindow(w, true, 0, t === 'Editor'); } })(Main.extensionManager.lookup('halcyon@halcyon.local').stateObj)"""
        subprocess.run(["gdbus", "call", "--session", "-d", "org.gnome.Shell", "-o", "/org/gnome/Shell", "-m", "org.gnome.Shell.Eval", show],
                       stdout=subprocess.DEVNULL)
    else:
        for k in ("Page one", "Editor"):
            call("ActivateItem", ids[k])
            call("LockWindow", ids[k], "--", "-1")
    if not wait("both in VR", 8, lambda: len(host_windows()) == 2):
        return check("the windows are in VR", False, str(host_windows()))
    wait("the dashboard module", 90, lambda: any("dashboard: loaded" in g for g in lines("host")))
    time.sleep(1.5)
    link_tests(base)


def link_tests(base):
    print("-- the link button")
    n = len(lines("host"))
    aim("link Editor")
    press("left")
    time.sleep(0.5)
    check("a window that is no browser has none", not [g for g in lines("host")[n:] if "is a link" in g])
    check("Firefox has one, that makes a link object", new_link("Page one"))

    print("-- copying it")
    aim("dots:0")
    press("left")
    aim("menu:0,0")
    press("left")
    time.sleep(0.4)
    aim("window Editor", 0.5, 0.3)
    press("left")
    got = wait("the clipboard", 3, lambda: [g for g in lines("editor") if g.startswith("CLIPBOARD")])
    check("its address is on the clipboard", got and got[-1] == f"CLIPBOARD {base}/one", str(got))

    print("-- to a new tab")
    n, v = len(lines("host")), len(visits)
    send("Page one", 0.5, 0.6)
    tab = said(n, "a new tab got a link", seconds=8)
    wait("the page", 3, lambda: "/one" in visits[v:])
    time.sleep(1.5)
    new = visits[v:]
    check("the link opens", tab and "/one" in new, f"{tab} {new}")
    check("in a new tab: the page before is still there, behind it", "/tell/one/hidden" in new and "/tell/one/left" not in new, str(new))

    print("-- into another window, from a page that changed its address and title by itself")
    check("again a link", new_link("Page one"))
    send("Editor", 0.5, 0.5)
    got = wait("the text", 4, lambda: [g for g in lines("editor") if g.startswith("TEXT")])
    check("it is pasted as text", got and got[-1] == f"TEXT {base}/two?x=1", str(got))
    time.sleep(1)
    check("the address and the title are not in the log", not [g for g in lines("host") if base in g or "Page one" in g and "[files]" in g])


try:
    main()
except Exception as e:
    import traceback
    traceback.print_exc(file=sys.stdout)
    results.append(False)
finally:
    stop_all()
sys.exit(0 if results and all(results) else 1)
