#!/usr/bin/env python3
"""Capture only Aether's own stock windows inside private Xvfb."""

from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import struct
import subprocess as sp
import sys
import tempfile
import time

STAGES = (("start-00", "Aether"), ("about-10", "Aether · О проекте — Aether"))
MAX_IMAGE = 8 * 1024 * 1024


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def exact_product(path):
    if path.resolve(strict=True) != path or not path.is_file() or not os.access(path, os.X_OK):
        raise RuntimeError("expected exact stock-history executable, not an override")
    return path


def owned_window(pid, title, budget=lambda: 3):
    search = sp.run(["xdotool", "search", "--all", "--onlyvisible", "--pid", str(pid)],
                    capture_output=True, timeout=budget())
    ids = search.stdout.splitlines()
    if search.returncode == 1 and not ids:
        return None
    if search.returncode or len(ids) != 1 or not re.fullmatch(rb"[1-9][0-9]*", ids[0]):
        raise RuntimeError("expected one mapped X11 window for the owned PID")
    xid = ids[0].decode("ascii")
    owner = sp.check_output(["xdotool", "getwindowpid", xid], timeout=budget()).strip()
    if owner != str(pid).encode("ascii"):
        raise RuntimeError("mapped X11 window no longer belongs to the owned PID")
    # getwindowname prefers _NET_WM_NAME; search --name misreads legacy WM_NAME.
    name = sp.check_output(["xdotool", "getwindowname", xid], timeout=budget())
    return xid if name.rstrip(b"\n") == title.encode("utf-8") else None


def wait_owned(child, condition, label, deadline, probe="history"):
    while time.monotonic() < deadline:
        status = child.poll()
        if status is not None:
            raise RuntimeError(f"owned {probe} probe exited before {label} (exit={status})")
        value = condition()
        if value is not None and time.monotonic() < deadline:
            return value
        time.sleep(max(0, min(0.06, deadline - time.monotonic())))
    raise RuntimeError(f"owned {probe} capture timed out at {label}")


def png_extent(png):
    if not 45 <= png.stat().st_size <= MAX_IMAGE:
        raise RuntimeError("expected a bounded window PNG from Xvfb")
    with png.open("rb") as stream:
        header = stream.read(24)
        stream.seek(-12, os.SEEK_END)
        trailer = stream.read()
    if (len(header) != 24 or trailer != b"\x00\x00\x00\x00IEND\xaeB\x60\x82"
            or header[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"):
        raise RuntimeError("expected a bounded window PNG from Xvfb")
    extent = struct.unpack("!II", header[16:24])
    if not all(0 < size <= 1280 for size in extent):
        raise RuntimeError("expected a bounded window PNG from Xvfb")
    return extent


def window_pixels(png, timeout):
    width, height = png_extent(png)
    decoder = shutil.which("magick") or shutil.which("convert")
    if decoder is None:
        raise RuntimeError("missing ImageMagick window PNG decoder")
    # Decode only for measurement. The full, unmodified X11 PNG is the artifact.
    pixels = sp.check_output([decoder, str(png), "-alpha", "off", "-depth", "8", "rgb:-"],
                             stderr=sp.DEVNULL, timeout=timeout)
    if len(pixels) != width * height * 3:
        raise RuntimeError("unexpected decoded window extent")
    return width, height, pixels


def history_body(png, viewport, timeout):
    width, height = png_extent(png)
    x, y, w, h = viewport
    if w < 32 or h < 32 or x + w > width or y + h > height:
        return None, "viewport-outside-window"
    return card_body(*window_pixels(png, timeout), viewport)


def card_body(width, height, pixels, viewport):
    x, y, w, h = viewport
    edge = min(16, w // 16, h // 16)
    x0, y0, x1, y1 = x + edge, y + edge, x + w - edge, y + h - edge
    samples = [(i, j, pixels[(j * width + i) * 3:(j * width + i) * 3 + 3])
               for j in range(y0, y1, 2) for i in range(x0, x1, 2)]
    canvas = Counter(pixel for _, _, pixel in samples).most_common(1)[0][0]
    occupied = [(i, j) for i, j, pixel in samples
                if any(abs(a - b) > 6 for a, b in zip(pixel, canvas))]
    if not occupied:
        return None, "empty-viewport"
    left, right = min(i for i, _ in occupied), max(i for i, _ in occupied)
    top, bottom = min(j for _, j in occupied), max(j for _, j in occupied)
    # Both built-in history fixture pages have a broad, centered content card.
    # A corner fragment or uniform viewport is not a capture of either page.
    span_x, span_y = x1 - x0, y1 - y0
    if (right - left < span_x * .30 or bottom - top < span_y * .23
            or len(occupied) < len(samples) * .07
            or abs(left + right - (x0 + x1)) > span_x * .12
            or abs(top + bottom - (y0 + y1)) > span_y * .18):
        return None, "incomplete-or-off-center-card"
    body = hashlib.sha256()
    for row in range(y0, y1):
        body.update(pixels[(row * width + x0) * 3:(row * width + x1) * 3])
    return body.digest(), None


def capture(child, directory, name, title, previous_body=None):
    ready = directory / (name + ".ready")
    ack = directory / (name + ".ack")
    if ack.exists() or ack.is_symlink():
        raise RuntimeError("unexpected preexisting capture acknowledgement")
    png = directory / (name + ".png")
    started = time.monotonic()
    deadline = started + 8
    first_rejection = None
    last_candidate = None
    locked_window = None

    def budget(maximum=3):
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise RuntimeError(f"owned history capture timed out at {name}")
        return min(maximum, remaining)

    def observe():
        nonlocal first_rejection, last_candidate, locked_window
        if ready.is_symlink():
            raise RuntimeError("invalid owned history capture ready marker")
        if not ready.exists():
            return None
        if ready.stat().st_size > 32:
            raise RuntimeError("invalid owned history capture ready marker")
        marker = re.fullmatch(rb"ready (\d{1,4}) (\d{1,4}) (\d{1,4}) (\d{1,4})\n",
                              ready.read_bytes())
        if marker is None:
            raise RuntimeError("invalid owned history capture ready marker")
        viewport = tuple(map(int, marker.groups()))
        xid = owned_window(child.pid, title, budget)
        if xid is None:
            last_candidate = None
            return None
        identity = (xid, viewport)
        if locked_window is not None and locked_window != identity:
            raise RuntimeError("owned mapped window or viewport changed between captures")
        locked_window = identity
        sp.run(["import", "-quiet", "-window", xid, str(png)], check=True, timeout=budget(4))
        if child.poll() is not None or owned_window(child.pid, title, budget) != xid:
            raise RuntimeError("owned mapped window changed during capture")
        body, rejection = history_body(png, viewport, budget(4))
        if body is not None and body == previous_body:
            rejection = "unchanged-previous-page"
        if rejection is not None:
            if first_rejection is None:
                first_rejection = rejection
                elapsed = round((time.monotonic() - started) * 1000)
                print(f"Aether: first invalid history capture at {name}: {rejection} ({elapsed} ms)",
                      file=sys.stderr, flush=True)
            last_candidate = None
            return None
        if last_candidate == body:
            return body
        last_candidate = body
        return None

    body = wait_owned(child, observe, name, deadline)
    if child.poll() is not None or owned_window(child.pid, title, budget) != locked_window[0]:
        raise RuntimeError("owned mapped window changed before capture acknowledgement")
    budget()
    with ack.open("xb") as receipt:
        receipt.write(b"captured\n")
    return png, body


def private_display(directory):
    expected = directory / "authority"
    actual = Path(os.environ["XAUTHORITY"]).resolve(strict=True)
    display = os.environ.get("DISPLAY", "")
    token = (directory / "owner-token").read_text(encoding="ascii")
    if (not re.fullmatch(r":[1-9][0-9]*(?:\.0)?", display)
            or actual != expected or actual.stat().st_mode & 0o077
            or os.environ.get("AETHER_OWN_X11_TOKEN") != token):
        raise RuntimeError("private authenticated Xvfb was not established")
    cookie = sp.check_output(["xauth", "-f", str(expected), "nlist", display], timeout=3)
    if not cookie.strip():
        raise RuntimeError("missing private Xvfb authorization")


def stop_owned(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=5)
        except sp.TimeoutExpired:
            child.kill()
            child.wait(timeout=3)


def run_owned(directory, output, pr_head, checkout):
    private_display(directory)
    root = Path.cwd().resolve()
    smoke = exact_product(root / "target/debug/examples/toolbar_smoke")
    host = exact_product(root / "apps/engine-host/target/debug/aether-engine-host")
    probes = {"example_sha256": digest(smoke), "host_sha256": digest(host)}
    env = dict(os.environ, AETHER_OWN_WINDOW_CAPTURE_DIR=str(directory))
    child = sp.Popen([str(smoke), "--history-controls"], env=env)
    try:
        pngs = []
        previous_body = None
        for label, title in STAGES:
            png, previous_body = capture(child, directory, label, title, previous_body)
            pngs.append(png)
        if child.wait(timeout=23):
            raise RuntimeError("owned history example exited unsuccessfully")
    finally:
        stop_owned(child)
    images = {p.name: digest(p) for p in pngs}
    if len(set(images.values())) != len(STAGES):
        raise RuntimeError("history captures did not contain two different UI images")
    metadata = dict(pr_head_sha=pr_head, checkout_sha=checkout, capture="owned X11 window only",
                    validation="stable centered history card at current viewport",
                    images=images, **probes)
    output.mkdir(mode=0o700)
    for png in pngs:
        png.replace(output / png.name)
    (output / "evidence.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
    print("Aether: captured Start 00 and About 10 in the owned Xvfb window")


def sidebar_viewport(width, height, pixels, side):
    if (width, height) != (960, 640):
        return None, "unexpected-stock-window-extent"

    def matches(x, y, rgb):
        start = (y * width + x) * 3
        return all(abs(pixels[start + i] - channel) <= 4 for i, channel in enumerate(rgb))

    # The private display uses the stock Light tokens at 1x, 256 px and Soft
    # (8 px) page inset. Observe the actual sidebar start, not a crop or titlebar.
    sidebar = (0xed, 0xed, 0xf3)
    panel_x = 0 if side == "left" else width - 256
    outside = 258 if side == "left" else panel_x - 2
    top = next((y for y in range(44, 104) if matches(panel_x + 4, y, sidebar)), None)
    if (top is None or not all(matches(panel_x + 250, y, sidebar) and not matches(outside, y, sidebar)
                               for y in (top + 100, height // 2, height - 12))):
        return None, f"missing-{side}-column"
    if side == "right" and matches(4, height // 2, sidebar):
        return None, "unexpected-left-column"
    active = (0xe8, 0xe1, 0xfa)
    accent = (0x80, 0x63, 0xc9)
    rows = range(top + 24, top + 92)
    stripe = [(x, y) for y in rows for x in range(8, 24) if matches(panel_x + x, y, accent)]
    if not stripe:
        return None, "missing-selected-row-marker"
    xs, ys = zip(*stripe)
    if (not 1 <= max(xs) - min(xs) <= 5 or not 10 <= max(ys) - min(ys) <= 16
            or sum(matches(panel_x + 168, y, active) for y in rows) < 20):
        return None, "incomplete-selected-row"
    center = (min(ys) + max(ys)) // 2
    if sum(matches(panel_x + x, y, (0x25, 0x24, 0x2c)) for y in range(center - 9, center + 10)
           for x in range(22, 112)) < 8:
        return None, "missing-selected-row-label"
    page_x = 264 if side == "left" else 8
    return (page_x, top + 8, width - 272, height - top - 16), None


def sidebar_body(png, timeout, side):
    width, height, pixels = window_pixels(png, timeout)
    viewport, problem = sidebar_viewport(width, height, pixels, side)
    if problem is not None:
        return None, problem
    body, problem = card_body(width, height, pixels, viewport)
    if problem is not None:
        return None, problem
    observed = hashlib.sha256(body)
    panel_x = 0 if side == "left" else width - 256
    for y in range(viewport[1] - 8, viewport[1] + 88):
        start = (y * width + panel_x) * 3
        observed.update(pixels[start:start + 256 * 3])
    return observed.digest(), None


def capture_sidebar(directory, app, smoke, env, side):
    flag = f"--{side}-sidebar-preview"
    sp.run([str(smoke), flag], env=env, check=True, timeout=30)
    child = sp.Popen([str(app), flag], env=env)
    try:
        deadline = time.monotonic() + 18
        png = directory / f"{side}-sidebar-start.png"
        locked_window = None
        last_body = None
        last_problem = "no-mapped-window"

        def budget():
            return max(.001, min(3, deadline - time.monotonic()))

        def observe():
            nonlocal locked_window, last_body, last_problem
            xid = owned_window(child.pid, "Aether", budget)
            if xid is None:
                last_body = None
                last_problem = "no-mapped-window"
                return None
            if locked_window is not None and locked_window != xid:
                raise RuntimeError("owned mapped sidebar window changed")
            locked_window = xid
            sp.run(["import", "-quiet", "-window", xid, str(png)],
                   check=True, timeout=budget())
            if child.poll() is not None or owned_window(child.pid, "Aether", budget) != xid:
                raise RuntimeError("owned mapped sidebar window changed during capture")
            body, problem = sidebar_body(png, budget(), side)
            if problem is not None:
                last_body = None
                last_problem = problem
                return None
            last_problem = "unstable-start-card"
            if last_body == body:
                return body
            last_body = body
            return None

        try:
            wait_owned(child, observe, f"full Start with selected {side} sidebar row",
                       deadline, "sidebar")
        except RuntimeError:
            print(f"Aether: last owned {side} sidebar observation: {last_problem}", file=sys.stderr)
            raise
        if child.poll() is not None or owned_window(child.pid, "Aether", budget) != locked_window:
            raise RuntimeError("owned mapped sidebar window changed before publication")
        width, height = png_extent(png)
        return png, dict(command=f"aether {flag}", owned_pid=child.pid, owned_xid=locked_window,
                         width=width, height=height, images={png.name: digest(png)})
    finally:
        stop_owned(child)


def run_sidebar(directory, output, pr_head, checkout):
    private_display(directory)
    root = Path.cwd().resolve()
    app = exact_product(root / "target/debug/aether")
    smoke = exact_product(root / "target/debug/examples/toolbar_smoke")
    host = exact_product(root / "target/debug/aether-engine-host")
    canonical = exact_product(root / "apps/engine-host/target/debug/aether-engine-host")
    host_hash = digest(host)
    if host_hash != digest(canonical):
        raise RuntimeError("staged sidebar host differs from its ordinary Cargo executable")
    probes = {"app_sha256": digest(app), "example_sha256": digest(smoke), "host_sha256": host_hash}
    env = dict(os.environ, AETHER_THEME="light", GPUI_X11_SCALE_FACTOR="1")
    for side, manifest in (("left", "evidence.json"), ("right", "right-evidence.json")):
        png, observation = capture_sidebar(directory, app, smoke, env, side)
        metadata = dict(pr_head_sha=pr_head, checkout_sha=checkout, capture="owned X11 window only",
                        sidebar_side=side, theme="light", scale=1,
                        validation="selected row and stable centered Start card in the whole window",
                        **observation, **probes)
        if side == "left":
            output.mkdir(parents=True, mode=0o700)
        shutil.copyfile(png, output / png.name)
        (output / manifest).write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
        print(f"Aether: captured the full owned stock {side} sidebar and Start window (Linux Xvfb)")


def main(argv):
    sidebar = argv == ["--sidebar-preview"]
    if len(argv) == 5 and argv[0] in ("--inside", "--sidebar-inside"):
        mode, directory, output, pr_head, checkout = argv
        run = run_sidebar if mode == "--sidebar-inside" else run_owned
        run(Path(directory), Path(output), pr_head, checkout)
        return
    if ((argv and not sidebar) or os.environ.get("GITHUB_ACTIONS") != "true"
            or os.environ.get("RUNNER_OS") != "Linux"):
        raise RuntimeError("owned window capture is only for the Linux CI step")
    runner_temp = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    output = (Path.cwd().resolve() / "target/servo-evidence/sidebar-preview"
              if sidebar else runner_temp / "aether-history-screens")
    if output.exists() or output.is_symlink():
        raise RuntimeError("capture destination must not already exist")
    checkout = sp.check_output(["git", "rev-parse", "--verify", "HEAD"], text=True).strip()
    pr_head = os.environ.get("AETHER_PR_HEAD_SHA") or "not-a-pr"
    if not re.fullmatch(r"[a-f0-9]{40}", checkout) or not re.fullmatch(r"[a-f0-9]{40}|not-a-pr", pr_head):
        raise RuntimeError("invalid stock window checkout provenance")
    profile = "sidebar" if sidebar else "history"
    with tempfile.TemporaryDirectory(prefix=f"aether-stock-{profile}-", dir=runner_temp) as temp:
        directory = Path(temp)
        for name in ("home", "runtime", "cache", "config", "data"):
            (directory / name).mkdir(mode=0o700)
        auth = directory / "authority"
        auth.touch(mode=0o600)
        token = secrets.token_hex(16)
        (directory / "owner-token").write_text(token, encoding="ascii")
        # No inherited session display, auth, dbus, app settings or profiles.
        env = {
            "PATH": "/usr/bin:/bin", "HOME": str(directory / "home"), "LC_ALL": "C.UTF-8",
            "XDG_RUNTIME_DIR": str(directory / "runtime"), "XDG_CACHE_HOME": str(directory / "cache"),
            "XDG_CONFIG_HOME": str(directory / "config"), "XDG_DATA_HOME": str(directory / "data"),
            "XDG_SESSION_TYPE": "x11", "DBUS_SESSION_BUS_ADDRESS": f"unix:path={directory}/no-session",
            "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={directory}/no-system",
            "AETHER_GPU": "0", "LIBGL_ALWAYS_SOFTWARE": "1", "AETHER_OWN_X11_TOKEN": token,
        }
        sp.run(["timeout", "--kill-after=4s", "65s", "xvfb-run", "-a", "-f", str(auth), "-s",
                "-screen 0 1280x800x24 -nolisten tcp", sys.executable, "-u", str(Path(__file__).resolve()),
                "--sidebar-inside" if sidebar else "--inside",
                str(directory), str(output), pr_head, checkout], env=env, check=True)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (OSError, RuntimeError, KeyError, sp.SubprocessError) as error:
        # Never publish an unverified image; this step must not look green.
        profile = "sidebar" if any(arg.startswith("--sidebar-") for arg in sys.argv[1:2]) else "history"
        print(f"Aether: owned {profile} screenshots NOT RUN or not verified ({type(error).__name__})",
              file=sys.stderr)
        if isinstance(error, RuntimeError):
            print(str(error), file=sys.stderr)
        sys.exit(1)
