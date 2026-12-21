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
import stat
import struct
import subprocess as sp
import sys
import tempfile
import time
import traceback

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
    fixture_flag = f"--{side}-sidebar-preview"
    sp.run([str(smoke), fixture_flag], env=env, check=True, timeout=30)
    app_args = [] if side == "left" else [fixture_flag]
    child = sp.Popen([str(app), *app_args], env=env)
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
        return png, dict(command=" ".join(["aether", *app_args]), argv=app_args,
                         owned_pid=child.pid, owned_xid=locked_window,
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


def split_receipt(path, pid):
    if path.is_symlink() or not path.is_file() or not 1 <= path.stat().st_size <= 4096:
        raise RuntimeError("invalid owned split receipt file")
    raw = path.read_bytes()
    if len(raw) > 4096 or not raw.endswith(b"\n"):
        raise RuntimeError("invalid owned split receipt size")
    try:
        header, state, a, b, delta = raw.decode("ascii").splitlines()
    except ValueError as error:
        raise RuntimeError("invalid owned split receipt fields") from error
    marker = re.fullmatch(r"ae02-final-v1 ([1-9][0-9]*) ([0-9]{3}) ([0-9]{3}) ([0-9a-f]{6})", header)
    if (marker is None or int(marker[1]) != pid
            or state != "A=/about B=/ focus=B scroll=B unchanged=A"):
        raise RuntimeError("owned split receipt does not identify the verified final state")
    w, h = map(int, marker.group(2, 3))
    if not (700 <= w <= 780 and 270 <= h <= 350):
        raise RuntimeError("owned split receipt canvas is outside the fixed demo")
    panes, grids = [], []
    for label, line in zip(("A", "B"), (a, b)):
        match = re.fullmatch(r"([AB]) ([0-9]{1,3}) ([0-9]{1,3}) ([1-9][0-9]{0,19}) "
                             r"((?:[0-9a-f]{6}|------){220})", line)
        if match is None or match[1] != label:
            raise RuntimeError("invalid owned split pane receipt")
        x, y, sequence = map(int, match.group(2, 3, 4))
        if x < 8 or y < 8 or x + 328 >= w or y + 188 >= h:
            raise RuntimeError("owned split pane geometry is outside its canvas")
        grid = [None if token == "------" else bytes.fromhex(token)
                for token in re.findall(r".{6}", match[5])]
        if sum(sample is not None for sample in grid) < 100:
            raise RuntimeError("insufficient owned split pane landmarks")
        panes.append(dict(slot=label, x=x, y=y, width=320, height=180, sequence=sequence,
                          path="/about" if label == "A" else "/"))
        grids.append(grid)
    if panes[0]["x"] + 320 >= panes[1]["x"] or panes[0]["y"] != panes[1]["y"]:
        raise RuntimeError("owned split pane geometry overlaps")
    if not re.fullmatch(r"B(?: [0-9]{1,3}){8,20}", delta):
        raise RuntimeError("invalid owned split B scroll witnesses")
    witnesses = list(map(int, delta.split()[1:]))
    if (len(set(witnesses)) != len(witnesses)
            or any(i >= 220 or grids[1][i] is None for i in witnesses)):
        raise RuntimeError("owned split B scroll witnesses are outside the accepted image")
    return (w, h), bytes.fromhex(marker[4]), panes, grids, witnesses


def split_pixels(png, receipt, timeout):
    width, height, rgb = window_pixels(png, timeout)
    canvas, chrome, panes, grids, witnesses = receipt
    if (width, height) != canvas:
        return "full-X11-window-extent-differs-from-current-canvas"

    def matches(x, y, expected):
        offset = (y * width + x) * 3
        return all(abs(a - b) <= 6 for a, b in zip(rgb[offset:offset + 3], expected))

    if not all(matches(x, y, chrome) for x in (6, width - 7) for y in (6, height - 7)):
        return "split-canvas-corners-not-present"
    for pane, grid in zip(panes, grids):
        present = {i: matches(pane["x"] + 8 + (i % 20) * 16,
                              pane["y"] + 8 + (i // 20) * 16, expected)
                   for i, expected in enumerate(grid) if expected is not None}
        if sum(present.values()) * 100 < len(present) * 96:
            return f"pane-{pane['slot']}-does-not-match-current-image"
        if pane["slot"] == "B" and sum(present[i] for i in witnesses) < max(8, (3 * len(witnesses) + 3) // 4):
            return "pane-B-does-not-match-the-scrolled-state"
    return None


def focus_split_window(child, began):
    title = "Aether • AE02 local split"
    xid = wait_owned(child, lambda: owned_window(child.pid, title),
                      "a single mapped PID window", began + 15, "split")
    sp.run(["xdotool", "windowfocus", "--sync", xid], timeout=5, check=True)
    if (sp.check_output(["xdotool", "getwindowfocus", "-f"], text=True, timeout=3).strip() != xid
            or owned_window(child.pid, title) != xid):
        raise RuntimeError("could not confirm focus on mapped own split XID")
    print("AE02 Xvfb: one owned mapped window, exact title and focus confirmed", flush=True)
    return title, xid


def run_stock_split_in_private_display(directory, app, host):
    env = dict(os.environ, GPUI_X11_SCALE_FACTOR="1")
    env.pop("AETHER_AE02_CAPTURE_DIR", None)
    log = directory / "stock-split.log"
    with log.open("xb") as stream:
        child = sp.Popen([str(app), "--check", str(host)], env=env,
                         stdout=stream, stderr=sp.STDOUT)
        try:
            began = time.monotonic()
            focus_split_window(child, began)
            status = child.wait(timeout=max(1, began + 54 - time.monotonic()))
        finally:
            stop_owned(child)
    if not 0 < log.stat().st_size <= 131072:
        raise RuntimeError("unexpected stock split smoke log size")
    lines = log.read_text(encoding="utf-8", errors="replace").splitlines()
    for line in lines:
        print(f"AE02 stock: {line}", flush=True)
    if status or lines.count("Aether AE02 GPUI check passed") != 1:
        raise RuntimeError("exact stock AE02 GPUI smoke did not prove Stop/EOF")
    print("Aether: stock AE02 host GPUI check passed (no capture)", flush=True)


def run_split(directory, output, pr_head, checkout, *, fixture=False):
    private_display(directory)
    root = Path.cwd().resolve()
    app = exact_product(root / "target/debug/examples/ae02_split_gpui_smoke")
    engine = root / "apps/engine-host/target/debug"
    host = exact_product(engine / ("examples/ae02_visual_fixture" if fixture else "aether-engine-host"))
    hashes = {"example_sha256": digest(app), "host_sha256": digest(host)}
    if (hashes["example_sha256"] != os.environ["AETHER_AE02_EXAMPLE_SHA256"]
            or hashes["host_sha256"] != os.environ["AETHER_AE02_HOST_SHA256"]):
        raise RuntimeError("exact split Cargo products differ from the checked digests")
    if fixture:
        stock = exact_product(engine / "aether-engine-host")
        hashes["stock_host_sha256"] = digest(stock)
        if hashes["stock_host_sha256"] != os.environ["AETHER_AE02_STOCK_HOST_SHA256"]:
            raise RuntimeError("exact stock split Cargo product differs from the checked digest")
        run_stock_split_in_private_display(directory, app, stock)
        if digest(host) != hashes["host_sha256"] or digest(app) != hashes["example_sha256"]:
            raise RuntimeError("fixture capture products changed during the stock smoke")
        hashes["visual_fixture_sha256"] = hashes["host_sha256"]
    env = dict(os.environ, AETHER_AE02_CAPTURE_DIR=str(directory), GPUI_X11_SCALE_FACTOR="1")
    child = sp.Popen([str(app), "--check", str(host)], env=env)
    try:
        began = time.monotonic()
        title, xid = focus_split_window(child, began)

        marker = directory / "split.receipt"
        receipt = wait_owned(child, lambda: split_receipt(marker, child.pid)
                             if marker.exists() or marker.is_symlink() else None,
                             "the confirmed ScrollB receipt", began + 49, "split")
        deadline = time.monotonic() + 13
        png = directory / "ae02-final-split.png"
        last_problem = "no-full-split-frame"

        def budget():
            return max(.001, min(3, deadline - time.monotonic()))

        def observe():
            nonlocal last_problem
            if owned_window(child.pid, title, budget) != xid:
                raise RuntimeError("owned split XID changed before the capture")
            sp.run(["import", "-quiet", "-window", xid, str(png)], check=True, timeout=budget())
            if child.poll() is not None or owned_window(child.pid, title, budget) != xid:
                raise RuntimeError("owned split XID changed during the capture")
            problem = split_pixels(png, receipt, budget())
            if problem is not None:
                last_problem = problem
                return None
            return png_extent(png)

        try:
            width, height = wait_owned(child, observe, "matching full A/B window pixels",
                                       deadline, "split")
        except RuntimeError:
            print(f"Aether: last owned split X11 capture observation: {last_problem}", file=sys.stderr)
            raise
        if child.poll() is not None or owned_window(child.pid, title, budget) != xid:
            raise RuntimeError("owned split XID changed before acknowledgement")
        pending_ack = directory / "split.ack.pending"
        with pending_ack.open("xb") as ack:
            ack.write(b"captured\n")
        pending_ack.replace(directory / "split.ack")
        if child.wait(timeout=12):
            raise RuntimeError("owned split example did not complete its proved Stop/EOF")
    finally:
        stop_owned(child)

    publish_split(png, output, pr_head, checkout, receipt, hashes,
                  "owned X11 window only", {"owned_pid": child.pid, "owned_xid": xid},
                  "x86_64-unknown-linux-gnu", (width, height))
    print("Aether: captured the full owned AE02 final split window (Linux Xvfb)")


def publish_split(png, output, pr_head, checkout, receipt, hashes, source, owner, host, extent):
    width, height = extent
    if png.name != "ae02-final-split.png" or png_extent(png) != extent:
        raise RuntimeError("published split PNG differs from the verified full-window extent")
    metadata = dict(pr_head_sha=pr_head, checkout_sha=checkout, capture=source,
                    run_id=os.environ["GITHUB_RUN_ID"], run_attempt=os.environ["GITHUB_RUN_ATTEMPT"],
                    job=os.environ["GITHUB_JOB"], host=host, width=width, height=height, scale=1,
                    canvas_width=receipt[0][0], canvas_height=receipt[0][1],
                    panes=receipt[2], confirmed_focus="B", scrolled="B", unchanged="A",
                    validation="full canvas and landmarks of both current panes, with B scroll witnesses",
                    images={png.name: digest(png)}, **owner, **hashes)
    output.mkdir(mode=0o700)
    shutil.copyfile(png, output / png.name)
    (output / "evidence.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")


_TOOLBAR_PROOF = "Aether: first-frame toolbar focus and AE01 input gates passed"
_TOOLBAR_PHASES = (
    ("held", "Aether · toolbar fixture: held input audit passed"),
    ("ready", "Aether · toolbar fixture: ready input audit passed"),
)


def toolbar_receipt(path, pid, phase):
    if path.is_symlink() or not path.is_file():
        raise RuntimeError("expected a regular toolbar readiness receipt")
    with path.open("rb") as stream:
        raw = stream.read(161)
    match = re.fullmatch(
        rb"toolbar-v1 ([1-9][0-9]{0,9}) (held|ready) "
        rb"([0-9]{1,4}) ([0-9]{1,4}) ([0-9]{1,3}) ([0-9]{1,3}) ([0-9]{1,3}) "
        rb"([0-9]{1,3}) ([0-9]{1,2}) ([0-9a-f]{6}) ([0-9a-f]{6})\n",
        raw,
    )
    if match is None or int(match[1]) != pid or match[2].decode("ascii") != phase:
        raise RuntimeError("toolbar readiness receipt mismatches the owned stage")
    width, height, *points, row, radius = map(int, match.groups()[2:9])
    if not (320 <= width <= 1250 and 240 <= height <= 750 and 4 <= radius <= 24
            and radius <= row <= 90 and all(radius <= x <= 200 and x + radius < width for x in points)
            and all(right > left + 2 * radius for left, right in zip(points, points[1:]))
            and match[10] != match[11]):
        raise RuntimeError("toolbar readiness receipt has invalid viewport landmarks")
    return width, height, points, row, radius, bytes.fromhex(match[10].decode()), bytes.fromhex(match[11].decode())


def toolbar_x11_pixels(png, receipt, phase, timeout):
    width, height, points, row, radius, secondary, text = receipt
    actual_w, actual_h, pixels = window_pixels(png, timeout)
    if (actual_w, actual_h) != (width, height):
        raise RuntimeError("owned X11 toolbar client size does not match the full PNG")
    held = phase == "held"
    tone = secondary if held else text

    def color_at(x, y, color, tolerance):
        offset = (y * width + x) * 3
        return all(abs(left - right) <= tolerance
                   for left, right in zip(pixels[offset:offset + 3], color))

    body = all(color_at(width // 2 + k, height // 2 + k, (40, 60, 80), 8) for k in (0, 8, 16))
    if body == held:
        raise RuntimeError("owned toolbar PNG did not show the expected held/ready body")
    for center in points:
        tile = [(x, y) for x in range(center - radius, center + radius + 1)
                for y in range(row - radius, row + radius + 1)]
        if (sum(color_at(x, y, tone, 18) for x, y in tile) < 2
                or held and any(color_at(x, y, text, 12) for x, y in tile)):
            raise RuntimeError("owned toolbar PNG did not show all three expected control tints")


def toolbar_windows_handle(child, budget):
    # Refresh only the process the launcher started; the WGC worker also
    # verifies the returned exact HWND's owner and visibility before readback.
    code = (f"$p=Get-Process -Id {child.pid} -ErrorAction Stop; $p.Refresh(); "
            "[Console]::Write($p.MainWindowHandle.ToInt64().ToString('x'))")
    value = sp.check_output(["pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-Command", code],
                            timeout=budget()).strip()
    if value == b"0":
        return None
    if not re.fullmatch(rb"[1-9a-f][0-9a-f]{0,15}", value):
        raise RuntimeError("invalid HWND for owned toolbar process")
    return value.decode("ascii")


def require_toolbar_host(platform):
    if (os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_OS") != platform
            or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"):
        raise RuntimeError("owned toolbar capture requires a GitHub-hosted job")


def verify_toolbar_checkout(pr_head, checkout):
    actual = sp.check_output(["git", "rev-parse", "--verify", "HEAD^{commit}"], text=True, timeout=3).strip()
    if actual != checkout:
        raise RuntimeError("owned toolbar checkout does not match the recorded commit")
    if pr_head == "not-a-pr":
        return

    # The hosted checkout has depth one. Inspect this commit's recorded
    # parents without traversing them or looking at text in its message.
    raw = sp.check_output(["git", "--no-replace-objects", "cat-file", "-p", checkout], timeout=3)
    header, separator, _ = raw.partition(b"\n\n")
    parents = [line.removeprefix(b"parent ") for line in header.splitlines() if line.startswith(b"parent ")]
    if (not separator or len(parents) != 2
            or any(not re.fullmatch(rb"[a-f0-9]{40}", parent) for parent in parents)
            or parents[1] != pr_head.encode("ascii")):
        raise RuntimeError("owned toolbar checkout does not contain the stated PR head")


def palette_receipt(path, pid, phase):
    if path.is_symlink() or not path.is_file():
        raise RuntimeError("expected a regular palette readiness receipt")
    with path.open("rb") as stream:
        return palette_receipt_bytes(stream.read(161), pid, phase)


def palette_receipt_bytes(raw, pid, phase):
    match = re.fullmatch(
        rb"palette-v1 ([1-9][0-9]{0,9}) (known-back|known-forward|unknown) "
        rb"([0-9]{1,4}) ([0-9]{1,4}) ([0-9]{1,4}) ([0-9]{1,3}) ([0-9]{1,3}) "
        rb"([0-9]{1,3}) ([0-9]{1,3}) ([0-9]{1,2}) "
        rb"([0-9a-f]{6}) ([0-9a-f]{6}) ([0-9a-f]{6}) ([0-9a-f]{6})\n",
        raw,
    )
    if match is None or int(match[1]) != pid or match[2].decode("ascii") != phase:
        raise RuntimeError("palette readiness receipt mismatches the owned stage")
    w, h, center, search, first, third, label, radius = map(int, match.groups()[2:10])
    if not (320 <= w <= 1250 and 240 <= h <= 750 and 4 <= radius <= 20 and abs(center - w // 2) <= 1
            and 32 <= search <= 120 and first > search + radius and third > first + radius
            and third < h - radius and 12 <= label <= w // 3 and label + 8 * radius < w):
        raise RuntimeError("palette readiness receipt has invalid viewport landmarks")
    colors = tuple(bytes.fromhex(value.decode("ascii")) for value in match.groups()[10:14])
    return w, h, center, search, first, third, label, radius, colors


def palette_x11_pixels(png, receipt, phase, timeout):
    width, height, center, search, first, third, label, radius, colors = receipt
    actual_w, actual_h, pixels = window_pixels(png, timeout)
    if (actual_w, actual_h) != (width, height):
        raise RuntimeError("owned X11 palette client size does not match the full PNG")
    accent, active, surface, text = colors

    def matches(x, y, rgb, tolerance):
        offset = (y * width + x) * 3
        return all(abs(left - right) <= tolerance
                   for left, right in zip(pixels[offset:offset + 3], rgb))

    if not (any(matches(center, y, accent, 15) for y in range(search - 2, search + 3))
            and matches(center, first, active, 10)):
        raise RuntimeError("owned palette PNG did not show a focused query and selected command")
    if phase == "unknown" and not (matches(center, third, surface, 10)
            and any(matches(x, y, text, 24) for y in range(third - radius, third + radius + 1)
                    for x in range(label, label + 8 * radius))):
        raise RuntimeError("owned Unknown palette PNG did not show the unfiltered command list")


def appearance_receipt(path, pid, phase):
    if path.is_symlink() or not path.is_file():
        raise RuntimeError("expected a regular Appearance readiness receipt")
    with path.open("rb") as stream:
        raw = stream.read(161)
    match = re.fullmatch(rb"appearance-v1 ([1-9][0-9]{0,9}) (opened-standard|escaped-trigger) "
                         rb"([0-9]{1,4}) ([0-9]{1,4}) ([0-9]{1,3}) ([0-9]{1,3}) ([0-9a-f]{6})\n", raw)
    if match is None or int(match[1]) != pid or match[2].decode("ascii") != phase:
        raise RuntimeError("Appearance receipt mismatches the owned focus phase")
    width, height, top, bottom = map(int, match.groups()[2:6])
    if (not (320 <= width <= 1250 and 240 <= height <= 750 and top + 24 <= bottom <= height // 2)
            or (top < 24 if phase == "opened-standard" else top != 0)):
        raise RuntimeError("invalid Appearance owned focus band")
    return width, height, top, bottom, bytes.fromhex(match[7].decode("ascii"))


def appearance_x11_pixels(png, receipt, _phase, timeout):
    width, height, top, bottom, accent = receipt
    w, h, pixels = window_pixels(png, timeout)
    if (w, h) != (width, height):
        raise RuntimeError("owned X11 Appearance extent does not match the full PNG")
    first = None
    for y in range(top, bottom):
        run = 0
        for offset in range(y * width * 3, (y + 1) * width * 3, 3):
            pixel = pixels[offset:offset + 3]
            run = run + 1 if all(abs(a - b) <= 12 for a, b in zip(pixel, accent)) else 0
            if run >= 10:
                if first is not None and y - first >= 14:
                    return
                first = y if first is None else first
                break
    raise RuntimeError("Appearance focus outline was not visible in the owned X11 chrome")


def sidebar_width_receipt(path, pid, phase):
    if path.is_symlink() or not path.is_file():
        raise RuntimeError("expected a regular resized sidebar receipt")
    with path.open("rb") as stream:
        raw = stream.read(161)
    match = re.fullmatch(rb"sidebar-width-v1 ([1-9][0-9]{0,9}) (left-resized|right-resized) "
                         rb"([0-9]{1,4}) ([0-9]{1,4}) 264 ([0-9]{1,4}) ([4-7]) ([0-9a-f]{6})\n", raw)
    if match is None or int(match[1]) != pid or match[2].decode("ascii") != phase:
        raise RuntimeError("resized sidebar receipt does not match the owned phase")
    w, h, x, radius = map(int, match.groups()[2:6])
    if (not (320 <= w <= 1250 and 240 <= h <= 750 and radius < x < w - radius)
            or not (x < w // 2 if phase == "left-resized" else x > w // 2)):
        raise RuntimeError("resized sidebar grip is outside the expected owned pane")
    return w, h, x, radius, bytes.fromhex(match[7].decode("ascii"))


def sidebar_drag_receipt(path, pid, phase):
    if phase not in ("left-dragged", "right-dragged") or path.is_symlink() or not path.is_file():
        raise RuntimeError("expected an owned sidebar pointer receipt")
    with path.open("rb") as stream:
        raw = stream.read(161)
    match = re.fullmatch(rb"sidebar-drag-v1 ([1-9][0-9]{0,9}) (left-dragged|right-dragged) "
                         rb"([0-9]{1,4}) ([0-9]{1,4}) 420 ([0-9]{1,4}) ([4-7]) ([0-9a-f]{6})\n", raw)
    if match is None or int(match[1]) != pid or match[2].decode("ascii") != phase:
        raise RuntimeError("sidebar pointer receipt does not match the owned phase")
    w, h, x, radius = map(int, match.groups()[2:6])
    if (not (320 <= w <= 1250 and 240 <= h <= 750 and radius < x < w - radius)
            or not (x < w // 2 if phase == "left-dragged" else x > w // 2)):
        raise RuntimeError("dragged sidebar grip is outside the expected owned pane")
    return w, h, x, radius, bytes.fromhex(match[7].decode("ascii"))


def check_sidebar_drag_pair(scratch, pid, side):
    before = sidebar_width_receipt(scratch / (side + "-resized.ready"), pid, side + "-resized")
    after = sidebar_drag_receipt(scratch / (side + "-dragged.ready"), pid, side + "-dragged")
    if before[:2] != after[:2]:
        raise RuntimeError("sidebar pointer proof changed the owned client extent")
    edge_before = before[2] if side == "left" else before[0] - before[2]
    edge_after = after[2] if side == "left" else after[0] - after[2]
    # The grips are 4 logical px in from 264 and 420. Infer the scale from
    # the keyboard receipt and compare movement in the same owned window.
    if abs(260 * edge_after - 416 * edge_before) > 3 * 260:
        raise RuntimeError("sidebar pointer receipt does not show the expected moved grip")


def sidebar_rail_receipt(path, pid, phase):
    if phase not in ("left-rail", "right-rail") or path.is_symlink() or not path.is_file():
        raise RuntimeError("expected an owned sidebar rail receipt")
    with path.open("rb") as stream:
        raw = stream.read(161)
    match = re.fullmatch(rb"sidebar-rail-v1 ([1-9][0-9]{0,9}) (left-rail|right-rail) "
                         rb"([0-9]{1,4}) ([0-9]{1,4}) 56 ([0-9]{1,2}) ([0-9]{1,3}) "
                         rb"([0-9]{1,4}) ([0-9a-f]{6})\n", raw)
    if match is None or int(match[1]) != pid or match[2].decode("ascii") != phase:
        raise RuntimeError("sidebar rail receipt does not match the owned phase")
    w, h, rail, row, page = map(int, match.groups()[2:7])
    if (not (320 <= w <= 1250 and 240 <= h <= 750 and 42 <= rail <= 84 and 20 <= row < h // 2)
            or not (320 <= page <= 1700 and (page + 56) * rail <= (w + 12) * 56)):
        raise RuntimeError("sidebar rail geometry does not match the owned client")
    return w, h, rail, row, page, bytes.fromhex(match[8].decode("ascii"))


def sidebar_input_receipt(path, pid, phase):
    if phase in ("left-rail", "right-rail"):
        return sidebar_rail_receipt(path, pid, phase)
    if phase in ("left-dragged", "right-dragged"):
        return sidebar_drag_receipt(path, pid, phase)
    return sidebar_width_receipt(path, pid, phase)


def sidebar_width_x11_pixels(png, receipt, _phase, timeout):
    w, h, center, radius, accent = receipt
    width, height, pixels = window_pixels(png, timeout)
    if (width, height) != (w, h):
        raise RuntimeError("resized sidebar PNG extent does not match the owned client")
    strokes = []
    for x in range(center - radius, center + radius + 1):
        if all(all(abs(a - b) <= 12 for a, b in zip(pixels[i:i + 3], accent))
               for i in ((y * w + x) * 3 for y in range(h // 2 - 10, h // 2 + 11))):
            strokes.append(x)
    if not strokes or strokes[-1] - strokes[0] < 3:
        raise RuntimeError("focused resized sidebar grip is not visible in the owned X11 frame")


def sidebar_rail_x11_body(w, h, pixels, rail, row, page, phase):
    # This owned Xvfb fixture is 1x. The existing rail receipt records the
    # real 56px rail, page width, and toggle center (16px below the page top).
    inset = 8
    x = inset + (rail if phase == "left-rail" else 0)
    y = row - 16
    if rail != 56 or w != page + rail + 2 * inset or not 0 < y < h - inset - 32:
        raise RuntimeError("owned X11 rail page geometry is not the fixed 1x fixture")
    body, _ = card_body(w, h, pixels, (x, y, page, h - y - inset))
    if body is None:
        raise RuntimeError("new viewport Start card is not present in the owned X11 rail frame")


def sidebar_input_x11_pixels(png, receipt, phase, timeout):
    if phase not in ("left-rail", "right-rail"):
        return sidebar_width_x11_pixels(png, receipt, phase, timeout)
    w, h, rail, row, page, accent = receipt
    width, height, pixels = window_pixels(png, timeout)
    if (width, height) != (w, h):
        raise RuntimeError("sidebar rail PNG extent does not match the owned client")

    def pixel(inward, y):
        x = inward if phase == "left-rail" else w - 1 - inward
        i = (y * w + x) * 3
        return pixels[i:i + 3]

    def stroke(around):
        return any(all(all(abs(a - b) <= 12 for a, b in zip(pixel(x, y), accent))
                       for y in range(row - 3, row + 4)) for x in range(around - 2, around + 3))

    edge = all(all(4 <= gutter - panel <= 10
                   for panel, gutter in zip(pixel(rail - 3, y)[:2], pixel(rail + 1, y)[:2]))
               for y in range(h // 2 - 3, h // 2 + 4))
    center, half_toggle = rail // 2, (2 * rail + 3) // 7
    if not (edge and stroke(center - half_toggle) and stroke(center + half_toggle - 1)):
        raise RuntimeError("owned sidebar rail edge or focused toggle is not visible")
    sidebar_rail_x11_body(w, h, pixels, rail, row, page, phase)


def chrome_profile(name):
    if name in ("sidebar-width-left", "sidebar-width-right"):
        side = name.rsplit("-", 1)[1]
        phases = tuple((side + "-" + phase, STAGES[0][1]) for phase in ("resized", "dragged", "rail"))
        proof = f"Aether: stock {side.title()} sidebar arrow resize and restored width passed"
        return (f"--{side}-sidebar-preview", phases, proof, "AETHER_SIDEBAR_WIDTH_CAPTURE_DIR",
                "--sidebar-width", sidebar_input_receipt, sidebar_input_x11_pixels)
    if name == "appearance":
        stages = (("opened-standard", STAGES[0][1]), ("escaped-trigger", STAGES[0][1]))
        proof = "Aether: owned Appearance selected and Escape-restored focus captured"
        return ("--appearance-keyboard-focus-capture-ci", stages, proof,
                "AETHER_APPEARANCE_CAPTURE_DIR", "--appearance-focus",
                appearance_receipt, appearance_x11_pixels)
    if name == "startup":
        return ("--startup-toolbar-capture-ci", _TOOLBAR_PHASES, _TOOLBAR_PROOF,
                "AETHER_STARTUP_CAPTURE_DIR", "--toolbar-startup", toolbar_receipt, toolbar_x11_pixels)
    if name == "palette-known":
        stages = (("known-back", STAGES[1][1]), ("known-forward", STAGES[0][1]))
        flag = "--palette-history-controls-capture-ci"
        proof = "Aether: stock palette Back/Forward, restored focus and EOF passed"
    elif name == "palette-unknown":
        stages = (("unknown", STAGES[1][1]),)
        flag = "--palette-history-unknown-capture-ci"
        proof = "Aether: stock palette left Unknown history unavailable"
    else:
        raise RuntimeError("unsupported owned chrome capture profile")
    return (flag, stages, proof, "AETHER_PALETTE_CAPTURE_DIR", "--palette-history",
            palette_receipt, palette_x11_pixels)


def report_palette_failure(profile, error):
    if getattr(error, "_aether_palette_reported", False):
        return
    stage = "preflight-or-cleanup"
    sites = []
    basename = Path(__file__).name
    for frame, line in traceback.walk_tb(error.__traceback__):
        if frame.f_code.co_filename != __file__:
            continue
        sites.append(f"{basename}:{line}")
        if frame.f_code.co_name == "capture_owned_chrome":
            checkpoint = frame.f_locals.get("stage")
            if checkpoint in ("prepare", "launch", "known-back", "known-forward", "unknown", "reap", "proof"):
                stage = checkpoint

    def numeric(key):
        value = getattr(error, key, None)
        return str(value) if type(value) is int else "-"

    source = ",".join(sites[-4:]) or "-"
    try:
        print(f"Aether: owned palette failure profile={profile} stage={stage} "
              f"error={type(error).__name__} errno={numeric('errno')} winerror={numeric('winerror')} "
              f"source={source}", file=sys.stderr, flush=True)
    except (OSError, ValueError):
        # A closed reporting stream cannot replace the original capture fault.
        return
    error._aether_palette_reported = True


def report_palette_child_failure(log, profile, phase):
    """Log only allowlisted breadcrumbs from the owned Linux palette probe."""
    try:
        limit = 8192
        offset = max(0, os.fstat(log.fileno()).st_size - limit)
        # Read the same private file without seeking the child's output fd.
        tail = os.pread(log.fileno(), limit, offset)
        if offset:
            tail = tail.partition(b"\n")[2]
        fatal, source, probe_stage = "not-observed", "-", "-"
        unknown_state = None
        for line in tail.split(b"\n")[:-1]:
            line = line.removesuffix(b"\r")
            deadline = re.fullmatch(
                rb"Native palette history probe deadline: "
                rb"(Startup|AddressFocus|AddressDraft|FirstAbout|Retire|Reaping|"
                rb"(?:Open|Search|Enter|Observe|Dismissed)\((?:Reported|Unknown|Eof)\((?:Back|Forward)\)\))",
                line,
            )
            if deadline:
                probe_stage = deadline[1].decode("ascii")
            if profile == "palette-unknown":
                state = re.fullmatch(
                    rb"Aether palette Unknown prerequisite "
                    rb"(checkpoint=(?:Open|Search|Capture|CaptureStarted|Enter) result=(?:waiting-load|invalid) "
                    rb"surface=(?:Closed|AwaitingFrame|Live|Unavailable) frame_present=(?:true|false) "
                    rb"input_present=(?:true|false) loading=(?:true|false) about_match=(?:true|false) "
                    rb"history_unknown=(?:true|false) route_current=(?:true|false) "
                    rb"focus=(?:address|palette|web|other-or-none) palette_open=(?:true|false) "
                    rb"zoom_default=(?:true|false))",
                    line,
                )
                if state:
                    unknown_state = state[1].decode("ascii")
            panic = re.fullmatch(rb"thread '[^'\r\n]{1,64}'(?: \([0-9]{1,10}\))? panicked at (.{1,512}):", line)
            if panic:
                fatal = "rust-panic"
                location = re.fullmatch(
                    rb"(?:.{1,384}[/\\])?apps[/\\]desktop[/\\]examples[/\\]"
                    rb"(?:toolbar_smoke[/\\](palette_history\.rs)|(toolbar_smoke\.rs))"
                    rb":([1-9][0-9]{0,5}):[1-9][0-9]{0,5}",
                    panic[1],
                )
                if location and source == "-":
                    filename = location[1] or location[2]
                    source = (filename + b":" + location[3]).decode("ascii")
        print(f"Aether: owned palette child profile={profile} stage={phase} "
              f"fatal={fatal} source={source} probe_stage={probe_stage}", file=sys.stderr, flush=True)
        if unknown_state is not None:
            print(f"Aether: owned Linux palette Unknown prerequisite {unknown_state}",
                  file=sys.stderr, flush=True)
    except (OSError, ValueError):
        # Diagnostics must not replace the original readiness failure.
        return


_KNOWN_BACK_STAGES = (
    "process-entry", "owned-window", "live-about-known-history",
    "palette-search-focused", "search-dispatch-returned", "enter-stage-reached",
    "enter-palette-closed", "enter-search-focus-lost", "enter-surface-not-live",
    "enter-loading", "enter-local-page-changed", "enter-history-changed",
    "before-checkpoint", "receipt-committed",
)
_KNOWN_BACK_MARKERS = {
    ("Aether owned Known Back marker: " + stage).encode("ascii"): stage
    for stage in _KNOWN_BACK_STAGES
}


def known_back_last_stage(tail):
    stage = "not-observed"
    for line in tail.split(b"\n")[:-1]:
        stage = _KNOWN_BACK_MARKERS.get(line.removesuffix(b"\r"), stage)
    return stage


def read_known_back_file(path, limit, writer=None):
    # Read only an owned regular file without changing the child writer's position.
    expected = path.lstat()
    if not stat.S_ISREG(expected.st_mode) or not expected.st_ino:
        raise ValueError("not an owned known-back file")
    if writer is not None and not os.path.samestat(expected, os.fstat(writer.fileno())):
        raise ValueError("known-back child log identity changed")
    with path.open("rb") as reader:
        actual = os.fstat(reader.fileno())
        current = path.lstat()
        if (not stat.S_ISREG(actual.st_mode) or not stat.S_ISREG(current.st_mode)
                or not os.path.samestat(actual, expected) or not os.path.samestat(current, expected)):
            raise ValueError("known-back observation identity changed")
        offset = max(0, actual.st_size - limit) if writer is not None else 0
        reader.seek(offset)
        data = reader.read(limit)
    return data.partition(b"\n")[2] if offset else data


def report_windows_known_back_failure(child, writer, report, ready, wgc_attempted):
    numeric, marker, receipt = "-", "not-observed", "not-observed"
    try:
        status = child.poll()
        if type(status) is int:
            numeric = str(status)
    except (OSError, ValueError):
        pass
    try:
        marker = known_back_last_stage(read_known_back_file(report, 8192, writer=writer))
    except (OSError, ValueError):
        pass
    try:
        palette_receipt_bytes(read_known_back_file(ready, 161), child.pid, "known-back")
        receipt = "valid"
    except FileNotFoundError:
        pass
    except (OSError, ValueError, RuntimeError):
        receipt = "invalid"
    try:
        print(f"Aether: owned Windows Known Back child_exit={numeric} last_marker={marker} "
              f"receipt={receipt} wgc_attempted={'yes' if wgc_attempted else 'no'}",
              file=sys.stderr, flush=True)
    except (OSError, ValueError):
        # Never replace the original failure or change its exit.
        pass


def remove_known_back_markers_from_success(text):
    allowed = {entry.decode("ascii") for entry in _KNOWN_BACK_MARKERS}
    return "".join(line for line in text.splitlines(keepends=True) if line.rstrip("\r\n") not in allowed)


def capture_owned_chrome(directory, smoke, wgc, base_env, profile):
    stage = "prepare"
    flag, stages, proof, variable, wgc_mode, read_receipt, check_x11 = chrome_profile(profile)
    scratch = directory / profile
    scratch.mkdir(mode=0o700)
    env = dict(base_env, **{variable: str(scratch)})
    report = directory / (profile + ".log")
    linux_sidebar = sys.platform == "linux" and wgc is None and profile in (
        "sidebar-width-left", "sidebar-width-right")
    phases, locked_window = {}, None
    deadline = time.monotonic() + 22

    def budget(maximum=3):
        remain = deadline - time.monotonic()
        if remain <= 0:
            raise RuntimeError("owned chrome capture expired within its original deadline")
        return min(maximum, remain)

    stage = "launch"
    linux_palette = sys.platform == "linux" and wgc is None and profile in ("palette-known", "palette-unknown")
    windows_known = sys.platform == "win32" and wgc is not None and profile == "palette-known"
    wgc_attempted = False
    with report.open("x+b" if linux_palette else "xb") as log:
        child = sp.Popen([str(smoke), flag], env=env, stdout=log, stderr=sp.STDOUT)
        try:
            for phase, title in stages:
                stage = phase
                ready, png, ack = (scratch / (phase + ext) for ext in (".ready", ".png", ".ack"))
                try:
                    wait_owned(child, lambda: ready if ready.exists() or ready.is_symlink() else None,
                               phase, deadline, profile)
                except RuntimeError:
                    if linux_palette:
                        report_palette_child_failure(log, profile, phase)
                    raise
                receipt = read_receipt(ready, child.pid, phase)

                def own_window():
                    return (toolbar_windows_handle(child, budget) if wgc
                            else owned_window(child.pid, title, budget))

                window = wait_owned(child, own_window, f"{phase} own window", deadline, profile)
                if locked_window is None:
                    locked_window = window
                if window != locked_window:
                    raise RuntimeError("owned chrome window changed between capture phases")
                if wgc:
                    worker_budget = budget(8)
                    if windows_known and phase == "known-back":
                        wgc_attempted = True
                    sp.run([str(wgc), wgc_mode, str(child.pid), window, phase],
                           env=env, check=True, timeout=worker_budget)
                else:
                    sp.run(["import", "-quiet", "-window", window, str(png)], check=True, timeout=budget(4))
                    check_x11(png, receipt, phase, budget(4))
                if child.poll() is not None or own_window() != locked_window:
                    raise RuntimeError("owned chrome window changed while capturing")
                if png.is_symlink():
                    raise RuntimeError("invalid owned chrome PNG path")
                width, height = png_extent(png)
                phases[phase] = dict(name=png.name, sha256=digest(png), width=width, height=height,
                                     view_width=receipt[0], view_height=receipt[1])
                if linux_sidebar and phase in ("left-resized", "right-resized"):
                    # The keyboard evidence is already validated. Use genuine
                    # X11 focus before granting permission for the pointer phase.
                    focus_owned_sidebar_window(child, window, own_window, budget)
                pending = ack.with_suffix(".ack.pending")
                with pending.open("xb") as signal:
                    signal.write(b"captured\n")
                pending.rename(ack)
            stage = "reap"
            if child.wait(timeout=budget(22)):
                raise RuntimeError(f"native {profile} input/focus/EOF did not pass after capture")
        except (OSError, RuntimeError, sp.SubprocessError) as error:
            # Record the first fault before the child or temporary-dir cleanup
            # can replace it with a second exception.
            if profile in ("palette-known", "palette-unknown"):
                report_palette_failure(profile, error)
            if windows_known and stage == "known-back":
                report_windows_known_back_failure(
                    child, log, report, scratch / "known-back.ready", wgc_attempted
                )
            if profile in ("sidebar-width-left", "sidebar-width-right") and stage in ("left-rail", "right-rail"):
                report_sidebar_rail_paint(log, report, stage)
            raise
        finally:
            if linux_sidebar and stage in ("left-dragged", "right-dragged") and stage not in phases:
                report_sidebar_drag_failure(log, report, stage)
            stop_owned(child)
    stage = "proof"
    if report.stat().st_size > 65536:
        raise RuntimeError("unexpected verbose owned chrome test output")
    text = report.read_text(encoding="utf-8")
    text = remove_known_back_markers_from_success(text) if windows_known else text
    private = profile in ("appearance", "sidebar-width-left", "sidebar-width-right")
    if not private:
        print(text, end="")
    if text.splitlines().count(proof) != 1:
        raise RuntimeError(f"missing native {profile} success marker")
    if private:
        print(proof)
    if profile in ("sidebar-width-left", "sidebar-width-right"):
        side = profile.rsplit("-", 1)[1].title()
        rail_proof = f"Aether: stock {side} 56px rail capture and expanded width restored"
        if text.splitlines().count(rail_proof) != 1:
            raise RuntimeError("missing owned sidebar rail restoration marker")
        print(rail_proof)
    if len({(p["width"], p["height"]) for p in phases.values()}) != 1:
        raise RuntimeError("owned chrome window extent changed between capture phases")
    return scratch, phases, dict(pid=child.pid, window=locked_window)


def sidebar_rail_paint_marker(tail):
    markers = {
        b"Aether owned rail paint: confirmed-current": "confirmed-current",
        b"Aether owned rail paint: stale": "stale",
        b"Aether owned rail paint: inconclusive": "inconclusive",
    }
    result = "not-observed"
    for line in tail.split(b"\n")[:-1]:
        result = markers.get(line.removesuffix(b"\r"), result)
    return result


def report_sidebar_rail_paint(writer, report, phase):
    paint = "not-observed"
    try:
        # Reuse the bounded same-file observation; never print child output.
        paint = sidebar_rail_paint_marker(read_known_back_file(report, 8192, writer=writer))
    except (OSError, ValueError):
        pass
    try:
        print(f"Aether: owned sidebar paint phase={phase} first-match={paint}", file=sys.stderr, flush=True)
    except (OSError, ValueError):
        pass


def focus_owned_sidebar_window(child, xid, lookup, budget):
    """Focus the exact mapped XID in the sidebar profile's private Xvfb."""
    try:
        if child.poll() is not None or lookup() != xid:
            raise RuntimeError("owned sidebar window was lost before focus")
        sp.run(["xdotool", "windowfocus", "--sync", xid], timeout=budget(),
               check=True, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
        focused = sp.check_output(["xdotool", "getwindowfocus", "-f"], timeout=budget(),
                                  stderr=sp.DEVNULL).strip()
        if focused != xid.encode("ascii") or child.poll() is not None or lookup() != xid:
            raise RuntimeError("could not verify focus on the owned sidebar window")
    except (OSError, sp.SubprocessError):
        raise RuntimeError("could not set focus on the owned sidebar window") from None


def sidebar_child_assertion(tail):
    """Classify a complete own-probe line without emitting child text."""
    assertions = {
        b"owned sidebar window must be active for pointer proof": "window-not-active",
        b"real grip handler owns down": "grip-down-not-owned",
        b"drag move leaked to page": "held-move-leaked",
        b"up really is over the resized page": "post-resize-page-miss",
        b"grip release leaked to WebContent": "release-leaked",
        b"ordinary page click works immediately after dragging": "post-drag-page-focus",
        b"the dragged splitter must remain keyboard-reachable": "post-drag-tab-focus",
    }
    lines = [line.removesuffix(b"\r") for line in tail.split(b"\n")[:-1]]
    result = "not-observed"
    for index, line in enumerate(lines):
        timeout = re.fullmatch(rb"Stock (?:Left|Right) sidebar smoke timed out at pointer-(frame|capture)", line)
        if timeout:
            result = "resized-frame-timeout" if timeout[1] == b"frame" else "drag-receipt-timeout"
        elif re.fullmatch(
            rb"thread '[^'\r\n]{1,64}'(?: \([0-9]{1,10}\))? panicked at "
            rb"(?:[^:\r\n]{1,384}/)?apps/desktop/examples/toolbar_smoke"
            rb"(?:\.rs|/(?:sidebar_pointer|startup_capture)\.rs):[1-9][0-9]{0,5}:[1-9][0-9]{0,5}:",
            line,
        ):
            message = lines[index + 1] if index + 1 < len(lines) else b""
            result = assertions.get(message, "sidebar-probe-panic")
    return result


def report_sidebar_drag_failure(log, report, phase):
    # Accept only the existing exclusive owned log, never a replacement path.
    # A separate read fd leaves the child's write position untouched.
    assertion = "not-observed"
    try:
        expected = os.fstat(log.fileno())
        fd = os.open(report, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        try:
            metadata = os.fstat(fd)
            if stat.S_ISREG(metadata.st_mode) and os.path.samestat(expected, metadata):
                limit = 8192
                offset = max(0, metadata.st_size - limit)
                tail = os.pread(fd, limit, offset)
                assertion = sidebar_child_assertion(tail.partition(b"\n")[2] if offset else tail)
        finally:
            os.close(fd)
    except (OSError, ValueError):
        pass
    try:
        print(f"Aether: owned sidebar failure phase={phase} assertion={assertion}", file=sys.stderr, flush=True)
    except (OSError, ValueError):
        return


def chrome_leaf(palette, appearance, sidebar_width=False):
    return ("aether-owned-sidebar-width" if sidebar_width else "aether-owned-appearance-focus" if appearance else
            "aether-owned-palette-history" if palette else "aether-owned-toolbar-startup")


def run_toolbar(directory, output, pr_head, checkout, windows=False, palette=False, appearance=False, sidebar_width=False):
    require_toolbar_host("Windows" if windows else "Linux")
    temp = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    directory = directory.resolve(strict=True)
    leaf = chrome_leaf(palette, appearance, sidebar_width)
    if (directory == temp or not directory.is_relative_to(temp)
            or output != temp / leaf or output.exists() or output.is_symlink()):
        raise RuntimeError("owned chrome capture requires new paths below runner temp")
    run_id, attempt, job = (os.environ[key] for key in ("GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"))
    if not (re.fullmatch(r"[1-9][0-9]*", run_id) and re.fullmatch(r"[1-9][0-9]*", attempt)
            and re.fullmatch(r"[A-Za-z0-9_-]+", job)
            and re.fullmatch(r"[a-f0-9]{40}|not-a-pr", pr_head)
            and re.fullmatch(r"[a-f0-9]{40}", checkout)):
        raise RuntimeError("invalid owned chrome checkout provenance")
    verify_toolbar_checkout(pr_head, checkout)
    if not windows:
        private_display(directory)
    root = Path.cwd().resolve()
    examples = root / "target/debug/examples"
    smoke = exact_product(examples / ("toolbar_smoke.exe" if windows else "toolbar_smoke"))
    wgc = exact_product(examples / "owned_windows_sidebar_capture.exe") if windows else None
    figures = {smoke: digest(smoke)}
    if wgc:
        figures[wgc] = digest(wgc)
    host = None
    if palette or appearance or sidebar_width:
        host = exact_product(root / "apps/engine-host/target/debug" /
                             ("aether-engine-host.exe" if windows else "aether-engine-host"))
        figures[host] = digest(host)
    env = dict(os.environ, AETHER_THEME="light", AETHER_TOOLBAR_DENSITY="standard")
    for name in ("AETHER_ENGINE_HOST", "AETHER_WEBVIEW", "AETHER_OWN_WINDOW_CAPTURE_DIR",
                 "AETHER_VIEWPORT", "AETHER_STARTUP_CAPTURE_DIR", "AETHER_PALETTE_CAPTURE_DIR",
                 "AETHER_APPEARANCE_CAPTURE_DIR", "AETHER_SIDEBAR_WIDTH_CAPTURE_DIR"):
        env.pop(name, None)
    evidence, owners, files = {}, {}, []
    profiles = (("sidebar-width-left", "sidebar-width-right") if sidebar_width else
                ("appearance",) if appearance else ("palette-known", "palette-unknown") if palette else ("startup",))
    for profile in profiles:
        try:
            scratch, phases, owners[profile] = capture_owned_chrome(directory, smoke, wgc, env, profile)
        except (OSError, RuntimeError, sp.SubprocessError) as error:
            if palette:
                report_palette_failure(profile, error)
            raise
        evidence.update(phases)
        files.extend(scratch / entry["name"] for entry in phases.values())
        if palette:
            history = {"known-back": "10", "known-forward": "01", "unknown": "unknown"}
            for phase, entry in phases.items():
                entry.update(profile=profile, history=history[phase], **owners[profile])
        if appearance:
            for phase, entry in phases.items():
                receipt = scratch / (phase + ".ready")
                appearance_receipt(receipt, owners[profile]["pid"], phase)
                files.append(receipt)
                opened = phase == "opened-standard"
                entry.update(receipt=receipt.name, receipt_sha256=digest(receipt), expanded=opened,
                             density="standard", focus="selected-standard" if opened else "trigger")
        if sidebar_width:
            check_sidebar_drag_pair(scratch, owners[profile]["pid"], profile.rsplit("-", 1)[1])
            for phase, entry in phases.items():
                receipt = scratch / (phase + ".ready")
                coordinates = sidebar_input_receipt(receipt, owners[profile]["pid"], phase)
                files.append(receipt)
                if phase in ("left-rail", "right-rail"):
                    entry.update(receipt=receipt.name, receipt_sha256=digest(receipt), sidebar_width_px=56,
                                 page_width_px=coordinates[4], focus="rail-toggle", input="gpui-keyboard",
                                 restored_width_px=420, restored_focus="splitter", profile=profile,
                                 **owners[profile])
                    continue
                dragged = phase in ("left-dragged", "right-dragged")
                width = 420 if dragged else 264
                entry.update(receipt=receipt.name, receipt_sha256=digest(receipt), sidebar_width_px=width,
                             focus="splitter", profile=profile, **owners[profile])
                if dragged:
                    entry.update(input="gpui-pointer", focus_method="tab-after-drag")
    if sidebar_width and len({owner["pid"] for owner in owners.values()}) != 2:
        raise RuntimeError("each resized sidebar side needs its own process")
    if palette and owners["palette-known"]["pid"] == owners["palette-unknown"]["pid"]:
        raise RuntimeError("Unknown palette evidence must use its own process")
    if len({item["sha256"] for item in evidence.values()}) != len(evidence):
        raise RuntimeError("owned chrome captures did not show distinct phases")
    if any(digest(path) != value for path, value in figures.items()):
        raise RuntimeError("owned capture executable changed")
    record = dict(pr_head_sha=pr_head, checkout_sha=checkout, capture="WGC" if windows else "private Xvfb/X11",
                  run_id=run_id, run_attempt=attempt, job=job, example_sha256=figures[smoke],
                  capture_sha256=figures[wgc] if wgc else None, phases=evidence)
    if palette or sidebar_width:
        record.update(host_sha256=figures[host], processes=owners, accessibility="not established by PNG")
    elif appearance:
        record.update(host_sha256=figures[host], accessibility="not established by PNG", **owners["appearance"])
    else:
        record.update(**owners["startup"])
    output.mkdir(mode=0o700)
    for path in files:
        shutil.copyfile(path, output / path.name)
    (output / "evidence.json").write_text(json.dumps(record, indent=2) + "\n", encoding="utf-8")
    if palette:
        print("Aether: captured Known Back, Known Forward and Unknown in owned native palette windows")
    elif sidebar_width:
        print("Aether: captured both focused resized sidebars in their owned native windows")
        print("Aether: captured both pointer-dragged sidebars in their same owned native windows")
        print("Aether: captured both focused 56px rails and verified expanded restoration")
    elif appearance:
        print("Aether: captured selected Appearance and Escape-restored trigger in one owned native window")
    else:
        print("Aether: captured held and ready startup toolbar in one owned native window")


def main(argv):
    palette = argv == ["--palette-history-preview"]
    toolbar = argv == ["--startup-toolbar"]
    appearance = argv == ["--appearance-focus-preview"]
    sidebar_width = argv == ["--sidebar-width-preview"]
    if argv in (["--startup-toolbar-windows"], ["--palette-history-preview-windows"],
                ["--appearance-focus-preview-windows"], ["--sidebar-width-preview-windows"]):
        palette = argv == ["--palette-history-preview-windows"]
        appearance = argv == ["--appearance-focus-preview-windows"]
        sidebar_width = argv == ["--sidebar-width-preview-windows"]
        require_toolbar_host("Windows")
        runner_temp = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
        checkout = sp.check_output(["git", "rev-parse", "--verify", "HEAD"], text=True, timeout=3).strip()
        pr_head = os.environ.get("AETHER_PR_HEAD_SHA") or "not-a-pr"
        leaf = chrome_leaf(palette, appearance, sidebar_width)
        with tempfile.TemporaryDirectory(prefix=leaf + "-", dir=runner_temp) as temp:
            run_toolbar(Path(temp), runner_temp / leaf, pr_head, checkout, windows=True,
                        palette=palette, appearance=appearance, sidebar_width=sidebar_width)
        return
    sidebar = argv == ["--sidebar-preview"]
    fixture = argv == ["--split-preview-fixture"]
    split = argv == ["--split-preview"] or fixture
    modes = {"--inside": run_owned, "--sidebar-inside": run_sidebar, "--split-inside": run_split,
             "--startup-toolbar-inside": run_toolbar}
    if len(argv) == 5:
        mode, directory, output, pr_head, checkout = argv
        if mode == "--palette-history-inside":
            run_toolbar(Path(directory), Path(output), pr_head, checkout, palette=True)
            return
        if mode == "--appearance-focus-inside":
            run_toolbar(Path(directory), Path(output), pr_head, checkout, appearance=True)
            return
        if mode == "--sidebar-width-inside":
            run_toolbar(Path(directory), Path(output), pr_head, checkout, sidebar_width=True)
            return
        if mode == "--split-fixture-inside":
            run_split(Path(directory), Path(output), pr_head, checkout, fixture=True)
            return
        if mode in modes:
            modes[mode](Path(directory), Path(output), pr_head, checkout)
            return
    if ((argv and not (sidebar or split or toolbar or palette or appearance or sidebar_width)) or os.environ.get("GITHUB_ACTIONS") != "true"
            or os.environ.get("RUNNER_OS") != "Linux"):
        raise RuntimeError("owned window capture is only for the Linux CI step")
    if toolbar or palette or appearance or sidebar_width:
        require_toolbar_host("Linux")
    runner_temp = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    output = (Path.cwd().resolve() / "target/servo-evidence/sidebar-preview"
              if sidebar else runner_temp / (chrome_leaf(palette, appearance, sidebar_width) if toolbar or palette or appearance or sidebar_width
                                             else "aether-owned-ae02-split" if split else "aether-history-screens"))
    if output.exists() or output.is_symlink():
        raise RuntimeError("capture destination must not already exist")
    checkout = sp.check_output(["git", "rev-parse", "--verify", "HEAD"], text=True).strip()
    pr_head = os.environ.get("AETHER_PR_HEAD_SHA") or "not-a-pr"
    if not re.fullmatch(r"[a-f0-9]{40}", checkout) or not re.fullmatch(r"[a-f0-9]{40}|not-a-pr", pr_head):
        raise RuntimeError("invalid stock window checkout provenance")
    profile = ("sidebar-width" if sidebar_width else "appearance-focus" if appearance
               else "palette-history" if palette else "startup-toolbar" if toolbar
               else "sidebar" if sidebar else "split" if split else "history")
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
        if split:
            for name in ("GITHUB_ACTIONS", "RUNNER_OS", "RUNNER_TEMP", "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT",
                         "GITHUB_JOB", "AETHER_AE02_EXAMPLE_SHA256", "AETHER_AE02_HOST_SHA256"):
                env[name] = os.environ[name]
        if toolbar or palette or appearance or sidebar_width:
            for name in ("GITHUB_ACTIONS", "RUNNER_OS", "RUNNER_ENVIRONMENT", "RUNNER_TEMP",
                         "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB"):
                env[name] = os.environ[name]
            env["GPUI_X11_SCALE_FACTOR"] = "1"
        inner = {"sidebar": "--sidebar-inside", "split": "--split-inside", "history": "--inside",
                 "startup-toolbar": "--startup-toolbar-inside", "palette-history": "--palette-history-inside",
                 "appearance-focus": "--appearance-focus-inside", "sidebar-width": "--sidebar-width-inside"}[profile]
        if fixture:
            inner = "--split-fixture-inside"
            env["AETHER_AE02_STOCK_HOST_SHA256"] = os.environ["AETHER_AE02_STOCK_HOST_SHA256"]
        # The added stock smoke has its own deadline; the capture keeps its original limits.
        limit = "49s" if palette or sidebar_width else "26s" if toolbar or appearance else "136s" if fixture else "78s" if split else "65s"
        sp.run(["timeout", "--kill-after=4s", limit, "xvfb-run", "-a", "-f", str(auth), "-s",
                "-screen 0 1280x800x24 -nolisten tcp", sys.executable, "-u", str(Path(__file__).resolve()),
                inner,
                str(directory), str(output), pr_head, checkout], env=env, check=True)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (OSError, RuntimeError, KeyError, sp.SubprocessError) as error:
        # Never publish an unverified image; this step must not look green.
        profile = ("palette history" if any(arg.startswith("--palette-history") for arg in sys.argv[1:2]) else
                   "startup toolbar" if any(arg.startswith("--startup-toolbar") for arg in sys.argv[1:2]) else
                   "split" if any(arg.startswith("--split-") for arg in sys.argv[1:2]) else
                   "sidebar" if any(arg.startswith("--sidebar-") for arg in sys.argv[1:2]) else "history")
        if profile == "palette history":
            report_palette_failure("palette-run", error)
        print(f"Aether: owned {profile} screenshots NOT RUN or not verified ({type(error).__name__})",
              file=sys.stderr)
        if isinstance(error, RuntimeError):
            print(str(error), file=sys.stderr)
        sys.exit(1)
