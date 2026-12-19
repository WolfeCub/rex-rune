#!/usr/bin/env python3
"""Check Background blur (#456) on private desktops, by protocol and by pixel.

Each leg starts its own Rex server on a scratch socket, a desktop nobody else uses with a
high-contrast striped backdrop (a `foot` window printing black and white blocks), and the
built client with `interface.background_opacity` at 0.5, with `interface.background_blur` on
or off. The client runs with WAYLAND_DEBUG=client, so its log shows every blur request:

- hyprland: Hyprland nested in a private headless labwc, with `decoration.blur` on. With the
  setting on: one `get_background_effect`, a `set_blur_region` again when the window takes its
  size, none on idle frames, and the stripes behind the window blurred. With it off: zero
  blur requests. (Hyprland blurs translucent windows by its own config either way, so pixels
  cannot tell on from off there; Hyprland also marks every window tiled, so Rex's window is
  square on it.)
- hyprland-off: the same with `decoration.blur.enabled` off. The capability is still
  advertised and the request still sent, and the stripes stay sharp: the unblurred
  see-through fallback.
- kwin: `kwin_wayland --virtual` on a private D-Bus bus that activates nothing, captured
  through KWin's ScreenShot2 interface, which a private desktop file authorises. With the
  setting on: a rounded region (one span per corner row) or one rectangle when corners are
  square, the stripes blurred, and the pixel at the window's corner, outside the curve,
  unblurred. With it off: zero requests and sharp stripes.
- labwc: headless labwc, which offers no blur protocol: zero requests with the setting on,
  sharp stripes.
- sway: headless sway, the same as labwc.

Nested Hyprland refuses a seat (LIBSEAT_BACKEND names no backend), so it never opens the
person's seat or input devices, and draws through labwc's GPU render node. Compositor blur
needs GL in the compositor, so the hyprland and kwin legs need a GPU or llvmpipe, not hosted
CI. Rune needs a surface with alpha; see AGENTS.md on VK_DRIVER_FILES. A leg whose desktop is
not installed is skipped by name. `--self-test` checks only the log parser, on a
synthetic trace. `--only LEG` runs one leg, `--captures DIR` keeps the
screenshots and the client logs. REX_BIN names the client (default
target/release/rex-rune). Nothing reaches the person's desktop, server or settings: every
process gets its own HOME, XDG and runtime directories under TMPDIR, and the folder is
removed at the end. Fixture is window-corners-private.py's.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from PIL import Image
from private_sockets import exit_on_sigterm

SCRIPTS = Path(__file__).resolve().parent
_spec = importlib.util.spec_from_file_location("window_corners", SCRIPTS / "window-corners-private.py")
corners = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(corners)
Fixture, wait, near, BINARY = corners.Fixture, corners.wait, corners.near, corners.BINARY

OPACITY = 0.5
# Where the desktops are told to put the client, in pixels at scale 1.
WINDOW = (100, 60, 900, 600)
RESIZED = (700, 450)
# Through a 50% ground, unblurred stripes vary by about 44 levels of grey; blurred ones by
# under 10.
SHARP, BLURRED = 30, 15
STRIPES = ("import sys\nrow = ('\\x1b[47m  \\x1b[40m  ' * 100)\n"
           "sys.stdout.write('\\x1b[?25l' + '\\n'.join([row] * 100))\nsys.stdout.flush()\n")
REQUEST = re.compile(r"-> (ext_background_effect|org_kde_kwin_blur)\S*\.(\w+)\(")
CREATED = re.compile(r"-> wl_compositor#\d+\.create_region\(new id wl_region#(\d+)\)")
ADDED = re.compile(r"-> wl_region#(\d+)\.add\((-?\d+), (-?\d+), (\d+), (\d+)\)")
DESTROYED = re.compile(r"-> wl_region#(\d+)\.destroy\(\)")
SUBMITTED = re.compile(r"-> (?:ext_background_effect_surface_v1|org_kde_kwin_blur)#\d+\.(?:set_blur_region|set_region)"
                       r"\(wl_region#(\d+)\)")


def regions_of(log):
    """The rectangles of each region handed to `set_blur_region` or KDE's `set_region`, in
    order, as they were when handed over. A region's id is reused once it is destroyed, so
    its rectangles start again at `create_region`."""
    live, out = {}, []
    for line in log.splitlines():
        if m := CREATED.search(line):
            live[m.group(1)] = []
        elif m := ADDED.search(line):
            live.setdefault(m.group(1), []).append(tuple(map(int, m.groups()[1:])))
        elif m := DESTROYED.search(line):
            live.pop(m.group(1), None)
        elif m := SUBMITTED.search(line):
            out.append(list(live.get(m.group(1), [])))
    return out


def asks_once(requests):
    """One blur object for the window: `ext_background_effect_manager_v1.get_background_effect`
    or `org_kde_kwin_blur_manager.create`, and not both."""
    return requests.count("get_background_effect") + requests.count("create") == 1


def self_test():
    """The trace parser on a synthetic log, with no compositor: a region id reused after a
    resize, and KDE's protocol."""
    trace = """
 -> wl_compositor#4.create_region(new id wl_region#9)
 -> wl_region#9.add(0, 0, 900, 600)
 -> ext_background_effect_manager_v1#8.get_background_effect(new id ext_background_effect_surface_v1#10, wl_surface#3)
 -> ext_background_effect_surface_v1#10.set_blur_region(wl_region#9)
 -> wl_region#9.add(0, 0, 1, 1)
 -> wl_region#9.destroy()
 wl_display#1.delete_id(9)
 -> wl_compositor#4.create_region(new id wl_region#9)
 -> wl_region#9.add(0, 0, 700, 450)
 -> ext_background_effect_surface_v1#10.set_blur_region(wl_region#9)
 -> wl_region#9.destroy()
"""
    assert regions_of(trace) == [[(0, 0, 900, 600)], [(0, 0, 700, 450)]], regions_of(trace)
    assert asks_once([m.group(2) for m in REQUEST.finditer(trace)])
    kde = """
 -> org_kde_kwin_blur_manager#7.create(new id org_kde_kwin_blur#11, wl_surface#3)
 -> wl_compositor#4.create_region(new id wl_region#12)
 -> wl_region#12.add(0, 0, 900, 600)
 -> org_kde_kwin_blur#11.set_region(wl_region#12)
 -> org_kde_kwin_blur#11.commit()
 -> wl_region#12.destroy()
"""
    assert regions_of(kde) == [[(0, 0, 900, 600)]], regions_of(kde)
    asked = [m.group(2) for m in REQUEST.finditer(kde)]
    assert asked == ["create", "set_region", "commit"] and asks_once(asked), asked
    assert not asks_once(["get_background_effect", "create"]) and not asks_once([])


def sockets(fixture, skip=()):
    return sorted(p.name for p in fixture.runtime.iterdir()
                  if p.name.startswith("wayland-") and not p.name.endswith(".lock") and p.name not in skip)


def backdrop(fixture, extra=()):
    script = fixture.work / "stripes.py"
    script.write_text(STRIPES)
    fixture.spawn(["foot", *extra, "-f", "monospace:size=12", "sh", "-c", f"python3 {script}; sleep 600"],
                  "backdrop")
    time.sleep(2.0)


class Run:
    """One client launch: its log, what it asked of the compositor and a screenshot."""

    def __init__(self, fixture, name, blur, rounded, shoot, captures, then=None):
        self.name = name
        config = fixture.work / f"{name}.json"
        config.write_text(json.dumps({
            "hosts": [{"label": "private", "endpoint": fixture.endpoint}],
            "interface": {"background_opacity": OPACITY, "rounded_window_corners": rounded,
                          **({"background_blur": 100} if blur else {})}}))
        self.log_path = fixture.work / f"{name}.log"
        log = self.log_path.open("w")
        fixture.logs.append(log)
        env = dict(fixture.env, WAYLAND_DEBUG="client")
        # Launched at its default size, so the desktop's rule resizes it once.
        client = subprocess.Popen([BINARY, "--session", fixture.session, "--config", str(config)], env=env,
                                  stdout=log, stderr=subprocess.STDOUT)
        fixture.processes.append(client)
        size = f"configure({WINDOW[2]}, {WINDOW[3]}"
        wait(lambda: size in self.log(), lambda: f"{name}: the window never took its size\n{self.log()[-2000:]}", 30)
        time.sleep(3.0)
        settled = len(self.requests())
        time.sleep(3.0)
        self.idle = len(self.requests()) - settled
        self.shot = (captures or fixture.work) / f"blur-{name}.png"
        shoot(self.shot)
        self.after, self.settled = None, self.regions()
        if then:
            before = len(self.settled)
            then()
            time.sleep(3.0)
            self.after = self.regions()[before:]
        assert client.poll() is None, f"{name}: the client ended"
        client.terminate()
        client.wait(timeout=10)
        if captures:
            shutil.copy(self.log_path, captures / f"blur-{name}.log")

    def log(self):
        return self.log_path.read_text(errors="replace")

    def requests(self):
        return [m.group(2) for m in REQUEST.finditer(self.log())]

    def regions(self):
        return regions_of(self.log())

    def stripes(self):
        """How much the striped backdrop still varies along a line of empty terminal."""
        picture = Image.open(self.shot).convert("L")
        x, y, w, h = WINDOW
        line = [picture.getpixel((px, y + h - 160)) for px in range(x + 200, x + w - 100)]
        return statistics.pstdev(line)

    def corner(self):
        return Image.open(self.shot).convert("RGB").getpixel(WINDOW[:2])


def check(results, name, ok, detail):
    print(f"{'PASS' if ok else 'FAIL'} {name}: {detail}", flush=True)
    results.append(ok)


def judge_off(results, run):
    asked = run.requests()
    check(results, f"{run.name} sends nothing", not asked, f"blur requests {asked}")


def judge_asked(results, run, rounded):
    asked, regions = run.requests(), run.settled
    check(results, f"{run.name} asks once", asks_once(asked) and bool(regions),
          f"requests {asked[:6]}{'...' if len(asked) > 6 else ''}")
    check(results, f"{run.name} idle", run.idle == 0, f"{run.idle} requests on idle frames")
    if regions:
        last = regions[-1]
        whole = (0, 0, WINDOW[2], WINDOW[3])
        if rounded:
            ok = len(last) > 1 and (0, 12, WINDOW[2], WINDOW[3] - 24) in last and all(r[1] < WINDOW[3] for r in last)
        else:
            ok = last == [whole]
        check(results, f"{run.name} region", ok,
              f"{'rounded' if rounded else 'square'} expected, {len(last)} rects: {last[:3]}")


def hyprland(work, captures, desktop_blur):
    leg = "hyprland" if desktop_blur else "hyprland-off"
    results = []
    with Fixture(work) as fixture:
        (work / "config" / "labwc").mkdir(parents=True)
        (work / "config" / "labwc" / "rc.xml").write_text(
            "<labwc_config><core><decoration>client</decoration></core></labwc_config>")
        fixture.spawn(["labwc"], "labwc", {"WLR_BACKENDS": "headless", "WLR_LIBINPUT_NO_DEVICES": "1",
                                           "WLR_RENDERER": "gles2"})
        wait(lambda: sockets(fixture), "headless labwc did not start")
        outer = sockets(fixture)[0]
        config = work / "hyprland.lua"
        config.write_text(f"""
hl.monitor({{ output = "", mode = "1280x720@60", position = "0x0", scale = "1" }})
hl.config({{
  general = {{ gaps_in = 0, gaps_out = 0, border_size = 0 }},
  decoration = {{ rounding = 0, shadow = {{ enabled = false }},
                 blur = {{ enabled = {str(desktop_blur).lower()}, size = 10, passes = 3 }} }},
  animations = {{ enabled = false }},
  misc = {{ disable_hyprland_logo = true, force_default_wallpaper = 0 }},
}})
hl.window_rule({{ name = "rex", match = {{ class = "^dev\\\\.shuv\\\\.rex-rune$" }},
                 float = true, size = "{WINDOW[2]} {WINDOW[3]}", move = "{WINDOW[0]} {WINDOW[1]}" }})
""")
        fixture.spawn(["Hyprland", "-c", str(config)], "hyprland",
                      {"WAYLAND_DISPLAY": outer, "LIBSEAT_BACKEND": "none-private",
                       "HYPRLAND_NO_SD_NOTIFY": "1", "HYPRLAND_NO_CRASHREPORTER": "1"})
        wait(lambda: sockets(fixture, {outer}), lambda: (work / "hyprland.log").read_text()[-2000:], 30)
        fixture.env["WAYLAND_DISPLAY"] = sockets(fixture, {outer})[0]
        backdrop(fixture)

        def shoot(path):
            subprocess.run(["grim", str(path)], env=fixture.env, check=True)

        on = Run(fixture, f"{leg}-on", True, False, shoot, captures)
        judge_asked(results, on, False)
        sd = on.stripes()
        if desktop_blur:
            check(results, f"{on.name} blurred", sd < BLURRED, f"stripes vary by {sd:.1f}")
            off = Run(fixture, f"{leg}-setting-off", False, False, shoot, captures)
            judge_off(results, off)
        else:
            check(results, f"{on.name} see-through, unblurred", sd > SHARP, f"stripes vary by {sd:.1f}")
    return results


def kwin(work, captures):
    results = []
    with Fixture(work) as fixture:
        env = fixture.env
        (work / "config" / "kwinrulesrc").write_text(
            "[General]\ncount=1\nrules=1\n\n[1]\nDescription=Rex\nwmclass=dev.shuv.rex-rune\nwmclassmatch=1\n"
            f"position={WINDOW[0]},{WINDOW[1]}\npositionrule=3\nsize={WINDOW[2]},{WINDOW[3]}\nsizerule=3\n")
        # KWin lets a process capture the screen when a desktop file names its executable.
        (work / "data" / "applications").mkdir(parents=True)
        (work / "data" / "applications" / "rex-blur-capture.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName=capture\nExec={os.path.realpath(sys.executable)}\n"
            "NoDisplay=true\nX-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2\n")
        # A bus of its own with no service directories, so nothing is activated on it.
        bus = work / "bus.sock"
        (work / "bus.conf").write_text(
            '<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" '
            '"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd"><busconfig><type>session</type>'
            f'<listen>unix:path={bus}</listen><auth>EXTERNAL</auth><policy context="default">'
            '<allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/>'
            '</policy></busconfig>')
        fixture.spawn(["dbus-daemon", "--nofork", "--config-file", str(work / "bus.conf")], "dbus")
        wait(bus.exists, "the private bus did not start")
        env["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={bus}"
        fixture.spawn(["kwin_wayland", "--virtual", "--no-lockscreen", "--no-global-shortcuts",
                       "--socket", "wayland-rex", "--width", "1280", "--height", "720"], "kwin",
                      # Its log stays in the work folder, out of the person's journal.
                      {"LIBSEAT_BACKEND": "none-private", "QT_QPA_PLATFORM": "offscreen",
                       "QT_FORCE_STDERR_LOGGING": "1"})
        wait(lambda: (fixture.runtime / "wayland-rex").exists(), "virtual KWin did not start", 30)
        env["WAYLAND_DISPLAY"] = "wayland-rex"
        time.sleep(2.0)
        backdrop(fixture, ["--maximized"])

        def shoot(path):
            capture(path)

        def capture(path):
            # Python with dbus-python: the desktop file above names this interpreter.
            code = (
                "import dbus, os, sys\nfrom PIL import Image\n"
                "bus = dbus.SessionBus()\n"
                "shot = dbus.Interface(bus.get_object('org.kde.KWin', '/org/kde/KWin/ScreenShot2'),"
                " 'org.kde.KWin.ScreenShot2')\n"
                "r, w = os.pipe()\n"
                "meta = shot.CaptureWorkspace({'native-resolution': True}, dbus.types.UnixFd(w))\n"
                "os.close(w)\ndata = b''\n"
                "while chunk := os.read(r, 1 << 20):\n    data += chunk\n"
                "raw = 'BGRA' if int(meta['format']) in (4, 5, 6) else 'RGBA'\n"
                "Image.frombuffer('RGBA', (int(meta['width']), int(meta['height'])), data, 'raw', raw,"
                " int(meta['stride']), 1).convert('RGB').save(sys.argv[1])\n")
            subprocess.run([sys.executable, "-c", code, str(path)], env=env, check=True, timeout=20)

        def resize():
            # A KWin script on this private KWin, the way a person drags an edge.
            script = work / "resize.js"
            script.write_text(
                "for (const w of workspace.windowList()) if (w.resourceClass == 'dev.shuv.rex-rune') "
                f"w.frameGeometry = {{x: {WINDOW[0]}, y: {WINDOW[1]}, width: {RESIZED[0]}, height: {RESIZED[1]}}};\n")
            code = (
                "import dbus, sys\nbus = dbus.SessionBus()\n"
                "scripting = dbus.Interface(bus.get_object('org.kde.KWin', '/Scripting'), 'org.kde.kwin.Scripting')\n"
                "number = scripting.loadScript(sys.argv[1])\n"
                "dbus.Interface(bus.get_object('org.kde.KWin', f'/Scripting/Script{number}'),"
                " 'org.kde.kwin.Script').run()\n")
            subprocess.run([sys.executable, "-c", code, str(script)], env=env, check=True, timeout=20)

        rounded = Run(fixture, "kwin-on-rounded", True, True, shoot, captures, resize)
        judge_asked(results, rounded, True)
        last = rounded.after[-1] if rounded.after else []
        band = (0, 12, RESIZED[0], RESIZED[1] - 24)
        check(results, "kwin-on-rounded follows a resize", band in last,
              f"{len(rounded.after)} new regions after the resize, the last with {len(last)} rects")
        square = Run(fixture, "kwin-on-square", True, False, shoot, captures)
        judge_asked(results, square, False)
        off = Run(fixture, "kwin-setting-off", False, True, shoot, captures)
        judge_off(results, off)
        for run in (rounded, square):
            sd = run.stripes()
            check(results, f"{run.name} blurred", sd < BLURRED, f"stripes vary by {sd:.1f}")
        sd = off.stripes()
        check(results, f"{off.name} unblurred", sd > SHARP, f"stripes vary by {sd:.1f}")
        # Outside the rounded corner Rex draws nothing and asks for nothing: the backdrop
        # shows there as it does with the setting off, not blurred.
        check(results, "kwin-on-rounded corner unblurred", near(rounded.corner(), off.corner(), 8),
              f"corner {rounded.corner()}, with the setting off {off.corner()}")
    return results


def wlroots(work, captures, compositor):
    results = []
    with Fixture(work) as fixture:
        extra = {"WLR_BACKENDS": "headless", "WLR_LIBINPUT_NO_DEVICES": "1", "WLR_RENDERER": "pixman"}
        if compositor == "sway":
            (work / "sway.conf").write_text(
                "output HEADLESS-1 resolution 1280x720\ndefault_border none\n"
                f"for_window [app_id=\"dev.shuv.rex-rune\"] floating enable, resize set {WINDOW[2]} {WINDOW[3]}, "
                f"move position {WINDOW[0]} {WINDOW[1]}\n")
            fixture.spawn(["sway", "-c", str(work / "sway.conf")], "sway", extra)
        else:
            (work / "config" / "labwc").mkdir(parents=True)
            (work / "config" / "labwc" / "rc.xml").write_text(
                "<labwc_config><core><decoration>client</decoration></core><windowRules>"
                "<windowRule identifier=\"dev.shuv.rex-rune\">"
                f"<action name=\"MoveTo\" x=\"{WINDOW[0]}\" y=\"{WINDOW[1]}\"/>"
                f"<action name=\"ResizeTo\" width=\"{WINDOW[2]}\" height=\"{WINDOW[3]}\"/>"
                "</windowRule></windowRules></labwc_config>")
            fixture.spawn(["labwc"], "labwc", extra)
        wait(lambda: sockets(fixture), f"headless {compositor} did not start")
        fixture.env["WAYLAND_DISPLAY"] = sockets(fixture)[0]
        backdrop(fixture, ["-w", "1280x720"])

        def shoot(path):
            subprocess.run(["grim", str(path)], env=fixture.env, check=True)

        on = Run(fixture, f"{compositor}-on", True, False, shoot, captures)
        judge_off(results, on)
        sd = on.stripes()
        check(results, f"{on.name} see-through, unblurred", sd > SHARP, f"stripes vary by {sd:.1f}")
    return results


LEGS = {
    "hyprland": (lambda w, c: hyprland(w, c, True), ["Hyprland", "labwc", "grim", "foot"]),
    "hyprland-off": (lambda w, c: hyprland(w, c, False), ["Hyprland", "labwc", "grim", "foot"]),
    "kwin": (kwin, ["kwin_wayland", "dbus-daemon", "foot"]),
    "labwc": (lambda w, c: wlroots(w, c, "labwc"), ["labwc", "grim", "foot"]),
    "sway": (lambda w, c: wlroots(w, c, "sway"), ["sway", "grim", "foot"]),
}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--only", choices=LEGS)
    parser.add_argument("--captures", type=Path)
    parser.add_argument("--self-test", action="store_true", help="check the trace parser only, with no compositor")
    args = parser.parse_args()
    self_test()
    if args.self_test:
        print("PASS self-test")
        sys.exit(0)
    # Before anything is started: SIGTERM then ends the run through its cleanup.
    exit_on_sigterm()
    if args.captures:
        args.captures.mkdir(parents=True, exist_ok=True)
    assert shutil.which("rex"), "rex required"
    results = []
    for name, (leg, tools) in LEGS.items():
        if args.only not in (None, name):
            continue
        missing = [tool for tool in tools if not shutil.which(tool)]
        if name == "kwin" and importlib.util.find_spec("dbus") is None:
            missing.append("dbus-python")
        if missing:
            print(f"SKIP {name}: {', '.join(missing)} not installed", flush=True)
            continue
        # Hyprland's IPC socket path must stay under 108 bytes, so the folder name is short.
        with tempfile.TemporaryDirectory(prefix="rb") as directory:
            results += leg(Path(directory).resolve(), args.captures)
    assert results and all(results), "a background blur check failed"
    print("PASS")
