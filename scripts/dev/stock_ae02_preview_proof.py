"""Hosted proof for the actual stock aether local split, never the AE02 demo."""
from __future__ import annotations

import argparse
from contextlib import contextmanager
from dataclasses import dataclass
import importlib.util
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess as sp
import sys
import tempfile
import time


W, H = 320, 180
PHASES = ("stock-before", "stock-after")
ACK = b"captured\n"
U64_MAX = (1 << 64) - 1
WHEEL_RECEIPT_LIMIT = 128
MANIFEST_LIMIT = 4096
READINESS_PHASES = ("pair", "focus", "scrolled")


def existing_helpers():
    path = Path(__file__).with_name("owned-x11-smoke.py")
    spec = importlib.util.spec_from_file_location("aether_owned_stock_helpers", path)
    if not spec or spec.loader is None:
        raise RuntimeError("missing checked existing capture helpers")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@dataclass(frozen=True)
class Receipt:
    session: int
    viewport: tuple[int, int]
    panes: tuple[tuple[int, int], tuple[int, int]]
    sequence: tuple[int, int]
    chrome: bytes

    @classmethod
    def parse(cls, raw, pid, phase):
        # Exact version, owned PID/phase and positional bounds; no arbitrary text.
        n = rb"([1-9][0-9]{0,19})"
        if phase not in PHASES or len(raw) > 160:
            raise RuntimeError("invalid stock AE02 receipt")
        parts = re.fullmatch(
            rb"stock-ae02-v1 " + b" ".join(
                (n, n, re.escape(phase.encode("ascii")), n, n, n, n, n, n, n, n, rb"([0-9a-f]{6})")
            ) + rb"\n",
            raw,
        )
        if parts is None:
            raise RuntimeError("invalid stock AE02 receipt")
        owner, session, w, h, ax, ay, sa, bx, by, sb = map(int, parts.groups()[:-1])
        if (owner != pid or not 0 < session <= U64_MAX or sa > U64_MAX or sb > U64_MAX
                or not 900 <= w <= 1010 or not 580 <= h <= 720
                or not (8 <= ax < ax + W < bx and 8 <= ay == by)
                or bx + W + 8 > w or by + H + 8 > h):
            raise RuntimeError("unowned or out-of-viewport stock AE02 receipt")
        return cls(session, (w, h), ((ax, ay), (bx, by)), (sa, sb), bytes.fromhex(parts[11].decode()))

    def follows(self, preceding):
        return (self.session == preceding.session and self.viewport == preceding.viewport
                and self.panes == preceding.panes and self.chrome == preceding.chrome
                and self.sequence[0] > preceding.sequence[0]
                and self.sequence[1] >= preceding.sequence[1])


def parse_wheel_receipt(raw, pid, before):
    prefix = f"stock-ae02-wheel-v1 {pid} {before.session} ".encode("ascii")
    if raw == prefix + b"not_needed\n":
        return {"status": "not_needed"}
    numbers = rb"([1-9][0-9]{0,19}) ([1-9][0-9]{0,19})"
    observed = re.fullmatch(re.escape(prefix) + rb"sent_and_observed " + numbers + rb"\n", raw)
    if observed is None:
        raise RuntimeError("invalid owned stock AE02 wheel receipt")
    prior, current = map(int, observed.groups())
    if not 0 < prior < current == before.sequence[0] <= U64_MAX:
        raise RuntimeError("stock AE02 wheel receipt did not prove a fresh A frame")
    return {"status": "sent_and_observed", "a_sequence_before_wheel": prior,
            "a_sequence_observed": current, "b_installed_image_hash_unchanged": True}


def bounded_file(path, maximum):
    if path.is_symlink() or not path.is_file():
        raise RuntimeError("expected a regular stock proof file")
    with path.open("rb") as stream:
        raw = stream.read(maximum + 1)
    if not raw or len(raw) > maximum:
        raise RuntimeError("invalid bounded stock proof file")
    return raw


def near(rgb, color):
    return all(abs(a - b) <= 6 for a, b in zip(rgb, color, strict=True))


def start_link(pixel):
    for y in range(H // 2, H - 12):
        span = 0
        for x in range(40, W // 2):
            span = span + 1 if near(pixel(x, y), (105, 74, 176)) else 0
            if span == 40:
                return True
    return False


def expected_page(pixel, about):
    if not all(near(pixel(x, 7), (243, 243, 247)) for x in (7, W - 8)):
        return False
    tint = sum(near(pixel(x, y), (232, 225, 250)) for x in range(36, 106) for y in range(28, 80))
    if about:
        return tint >= 24
    return (tint < 24
            and sum(near(pixel(x, y), (255, 255, 255)) for x in range(36, 284) for y in range(28, 142)) >= 200
            and sum(near(pixel(x, y), (37, 36, 44)) for x in range(38, 278) for y in range(30, 144)) >= 8)


def x11_b_crop(width, height, rgb, receipt, phase):
    if (width, height) != receipt.viewport or len(rgb) != width * height * 3:
        return None

    def pixel(x, y):
        at = (y * width + x) * 3
        return rgb[at:at + 3]

    if not all(near(pixel(x, y), receipt.chrome) for x in (6, width - 7) for y in (6, height - 7)):
        return None
    (ax, ay), (bx, by) = receipt.panes
    a = lambda x, y: pixel(ax + x, ay + y)
    if not (start_link(a) if phase == PHASES[0] else expected_page(a, True)):
        return None
    if not expected_page(lambda x, y: pixel(bx + x, by + y), False):
        return None
    return b"".join(
        rgb[(y * width + bx + 8) * 3:(y * width + bx + W - 8) * 3]
        for y in range(by + 8, by + H - 8)
    )


def wgc_client_placement(frame, client, origin, dpi, viewport):
    # All rectangles are physical pixels; (right, bottom) is exclusive.
    left, top, right, bottom = frame
    width, height = right - left, bottom - top
    w, h = viewport
    dx, dy = origin[0] - left, origin[1] - top
    if (dpi != 96 or client != (0, 0, w, h)
            or not (w <= width <= w + 16 and h <= height <= h + 64)
            or not (0 <= dx <= width - w and 0 <= dy <= height - h)):
        raise RuntimeError("invalid owned stock WGC client placement")
    return frame, (width, height, dx, dy)


def windows_stock_placement(child, window, viewport):
    # Called only by the hosted stock Windows profile, for its fixed live HWND.
    import ctypes as c
    from ctypes import wintypes as t

    if child.poll() is not None or not re.fullmatch(r"[1-9a-f][0-9a-f]{0,15}", window):
        raise RuntimeError("invalid owned stock WGC window for placement")
    hwnd = t.HWND(int(window, 16))
    user = c.WinDLL("user32", use_last_error=True)
    dwm = c.WinDLL("dwmapi", use_last_error=True)

    def bind(dll, name, result, *args):
        function = getattr(dll, name)
        function.restype, function.argtypes = result, args
        return function

    process_id = bind(user, "GetWindowThreadProcessId", t.DWORD, t.HWND, c.POINTER(t.DWORD))
    visible = bind(user, "IsWindowVisible", t.BOOL, t.HWND)
    iconic = bind(user, "IsIconic", t.BOOL, t.HWND)
    dpi = bind(user, "GetDpiForWindow", t.UINT, t.HWND)
    dpi_context = bind(user, "SetThreadDpiAwarenessContext", t.HANDLE, t.HANDLE)
    client_rect = bind(user, "GetClientRect", t.BOOL, t.HWND, c.POINTER(t.RECT))
    to_screen = bind(user, "ClientToScreen", t.BOOL, t.HWND, c.POINTER(t.POINT))
    visible_rect = bind(dwm, "DwmGetWindowAttribute", c.c_long, t.HWND, t.DWORD, c.c_void_p, t.DWORD)

    def owns():
        pid = t.DWORD()
        return (child.poll() is None and process_id(hwnd, c.byref(pid)) != 0
                and pid.value == child.pid and visible(hwnd) and not iconic(hwnd))

    # PER_MONITOR_AWARE_V2 is thread-local: do not read virtualized coordinates
    # or change the runner's display settings.
    previous = dpi_context(t.HANDLE(-4))
    if not previous:
        raise RuntimeError("cannot read physical owned stock WGC geometry")
    try:
        if not owns():
            raise RuntimeError("owned stock WGC window changed before placement")
        client, frame, origin = t.RECT(), t.RECT(), t.POINT()
        scale = dpi(hwnd)
        # 9 = DWMWA_EXTENDED_FRAME_BOUNDS, excluding invisible resize borders.
        if (not client_rect(hwnd, c.byref(client)) or not to_screen(hwnd, c.byref(origin))
                or visible_rect(hwnd, 9, c.byref(frame), c.sizeof(frame)) != 0):
            raise RuntimeError("cannot read owned stock WGC client/frame bounds")
        if not owns() or dpi(hwnd) != scale:
            raise RuntimeError("owned stock WGC window changed during placement")
        return wgc_client_placement((frame.left, frame.top, frame.right, frame.bottom),
                                    (client.left, client.top, client.right, client.bottom),
                                    (origin.x, origin.y), scale, viewport)
    finally:
        dpi_context(previous)


def receipt_when_ready(directory, phase, pid):
    path = directory / (phase + ".ready")
    if not path.exists() and not path.is_symlink():
        return None
    return Receipt.parse(bounded_file(path, 160), pid, phase)


def publish_ack(directory, phase):
    pending = directory / (phase + ".ack.pending")
    target = directory / (phase + ".ack")
    if target.exists() or target.is_symlink():
        raise RuntimeError("repeated stock capture acknowledgement")
    with pending.open("xb") as file:
        file.write(ACK)
    pending.replace(target)


def readiness_phase(proof):
    for phase in reversed(READINESS_PHASES):
        marker = proof / ("phase-" + phase)
        try:
            if not marker.is_symlink() and marker.is_file():
                return phase
        except OSError:
            continue
    return "not-observed"


def report_failure(label, step, error, proof=None):
    phase = "not-observed" if proof is None else readiness_phase(proof)
    code = getattr(error, "winerror", None) or getattr(error, "errno", None)
    print(f"Aether stock AE02 {label}: observer={step} readiness={phase} "
          f"error={type(error).__name__} os_code={code}", file=sys.stderr, flush=True)


def close_owned_after_failure(child, proof):
    if child.poll() is not None:
        return
    try:
        # Private directory supplied only to this desktop; its GPUI proof closes its own window.
        (proof / "stop.request").mkdir(mode=0o700)
    except OSError as error:
        report_failure("secondary cleanup", "stop-request", error, proof)
    try:
        child.wait(timeout=5)
    except sp.TimeoutExpired:
        # Use the existing 5+3 second failure-cleanup budget and only this Popen owner.
        child.kill()
        child.wait(timeout=3)


def failure_cleanup_reaped(report, pid):
    prefix = f"Aether stock AE02 failure cleanup Reaped pid={pid} session=".encode("ascii")
    pattern = re.escape(prefix) + rb"([1-9][0-9]{0,19})"
    try:
        lines = bounded_file(report, 131072).splitlines()
    except (OSError, RuntimeError):
        return False
    sessions = [int(m[1]) for line in lines if (m := re.fullmatch(pattern, line))]
    return len(sessions) == 1 and sessions[0] <= U64_MAX


def report_producer_failure(child, report):
    # Only read the owned log after the desktop exited, and only expose a closed enum.
    try:
        if child.poll() is None:
            return
    except OSError:
        return

    known = {
        b"GPUI wheel was not queued for A": "wheel-not-queued",
        b"stock AE02 wheel in A changed B's installed pixels": "peer-pixels-changed",
        b"stock AE02 content pane is not 320 by 180": "fixed-geometry",
        b"invalid stock AE02 viewport coordinate": "fixed-geometry",
        b"invalid stock AE02 fixed client layout": "fixed-geometry",
        b"repeated stock AE02 readiness receipt": "receipt-already-exists",
        b"stock AE02 pages or geometry changed during capture": "capture-snapshot-changed",
        b"stock AE02 capture acknowledgement deadline": "capture-ack-deadline",
        b"owned stock AE02 proof deadline or stream failure": "proof-or-stream",
    }
    prefix = b"Owned stock AE02 capture: "
    try:
        lines = bounded_file(report, 131072).split(b"\n")[:-1]
    except (OSError, RuntimeError):
        lines = []
    status = "unknown"
    for line in lines:
        if line.startswith(prefix):
            matched = known.get(line[len(prefix):].removesuffix(b"\r"))
            if matched is not None:
                status = matched
                break
    try:
        print(f"Aether stock AE02 producer failure: status={status}", file=sys.stderr, flush=True)
    except OSError:
        # Diagnostics must not replace the original proof exception.
        pass


@contextmanager
def scratch_directory(runner):
    scratch = tempfile.TemporaryDirectory(prefix="aether-stock-ae02-proof-", dir=runner)
    try:
        yield Path(scratch.name).resolve()
    except BaseException:
        try:
            scratch.cleanup()
        except OSError as error:
            report_failure("secondary cleanup", "proof-scratch", error)
        raise
    else:
        scratch.cleanup()


def observe(helper, work, app, host, wgc, output, provenance):
    windows = wgc is not None
    proof = work / "proof"
    proof.mkdir(mode=0o700)
    env = dict(os.environ, AETHER_STOCK_AE02_PROOF_DIR=str(proof), AETHER_THEME="light",
               AETHER_GPU="0", LIBGL_ALWAYS_SOFTWARE="1")
    for key in ("AETHER_ENGINE_HOST", "AETHER_WEBVIEW", "AETHER_AE02_CAPTURE_DIR",
                "AETHER_VIEWPORT", "AETHER_TOOLBAR_DENSITY", "AETHER_FRAME_TRACE"):
        env.pop(key, None)
    report = work / "stock.log"
    crops, captures = [], []
    first, wheel = None, None
    locked_placement = None
    with report.open("xb") as log:
        try:
            child = sp.Popen([str(app), "--local-split-preview", str(host)], env=env,
                             stdout=log, stderr=sp.STDOUT)
        except OSError as error:
            report_failure("first failure", "launch", error, proof)
            raise
        deadline = time.monotonic() + 75
        step = "own-window"

        def budget(cap=3):
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise RuntimeError("owned stock AE02 deadline")
            return min(cap, remaining)

        def own_window():
            return (helper.toolbar_windows_handle(child, budget) if windows
                    else helper.owned_window(child.pid, "Aether", budget))

        try:
            window = helper.wait_owned(child, own_window, "stock window", time.monotonic() + 15,
                                       "stock AE02")
            if not windows:
                sp.run(["xdotool", "windowfocus", "--sync", window], check=True, timeout=budget(5))
                focused = sp.check_output(["xdotool", "getwindowfocus", "-f"], timeout=budget()).strip()
                if focused != window.encode("ascii") or own_window() != window:
                    raise RuntimeError("could not focus the exact own stock XID")
            for phase in PHASES:
                step = phase + "-ready"
                receipt = helper.wait_owned(
                    child, lambda: receipt_when_ready(proof, phase, child.pid), phase, deadline,
                    "stock AE02",
                )
                if first is not None and not receipt.follows(first):
                    raise RuntimeError("stock AE02 after receipt changed session, layout or sequences")
                if first is None:
                    first = receipt
                    wheel = parse_wheel_receipt(
                        bounded_file(proof / "wheel.receipt", WHEEL_RECEIPT_LIMIT),
                        child.pid, receipt,
                    )
                if child.poll() is not None or own_window() != window:
                    raise RuntimeError("stock AE02 window ownership changed before capture")
                step = phase + "-capture"
                png = proof / (phase + ".png")
                if windows:
                    placement = windows_stock_placement(child, window, receipt.viewport)
                    if locked_placement is None:
                        locked_placement = placement
                    if placement != locked_placement:
                        raise RuntimeError("owned stock WGC placement changed between captures")
                    dimensions = [str(value) for value in placement[1]]
                    sp.run([str(wgc), "--stock-local-split", str(child.pid), window, phase, *dimensions],
                           env=env, timeout=budget(11), check=True)
                    if windows_stock_placement(child, window, receipt.viewport) != placement:
                        raise RuntimeError("owned stock WGC placement changed during capture")
                    raw_crop = bounded_file(png.with_suffix(".bgra"), (W - 16) * (H - 16) * 4)
                    if len(raw_crop) != (W - 16) * (H - 16) * 4:
                        raise RuntimeError("incomplete verified WGC B crop")
                else:
                    capture_deadline = min(deadline, time.monotonic() + 11)

                    def sample():
                        if own_window() != window:
                            raise RuntimeError("stock XID changed before PNG")
                        sp.run(["import", "-quiet", "-window", window, str(png)], check=True,
                               timeout=budget())
                        return x11_b_crop(*helper.window_pixels(png, budget()), receipt, phase)

                    raw_crop = helper.wait_owned(child, sample, phase + " current pane pixels",
                                                 capture_deadline, "stock AE02")
                if child.poll() is not None or own_window() != window or png.is_symlink():
                    raise RuntimeError("stock AE02 window ownership changed during capture")
                width, height = helper.png_extent(png)
                crops.append(raw_crop)
                captures.append(dict(phase=phase, sha256=helper.digest(png), width=width, height=height,
                                     a_sequence=receipt.sequence[0], b_sequence=receipt.sequence[1]))
                if len(crops) == 2 and crops[0] != crops[1]:
                    raise RuntimeError("A /about changed the observed B WebContent crop")
                step = phase + "-ack"
                publish_ack(proof, phase)
            step = "owned-exit"
            if child.wait(timeout=budget(12)):
                raise RuntimeError("owned stock AE02 process did not exit successfully")
        except (OSError, RuntimeError, sp.SubprocessError) as error:
            report_failure("first failure", step, error, proof)
            try:
                log.close()
            except OSError as cleanup:
                report_failure("secondary cleanup", "parent-log-close", cleanup, proof)
            try:
                close_owned_after_failure(child, proof)
            except (OSError, sp.SubprocessError) as cleanup:
                report_failure("secondary cleanup", "owned-exit", cleanup, proof)
            else:
                confirmed = failure_cleanup_reaped(report, child.pid)
                print(f"Aether stock AE02 failure cleanup: reap={'verified' if confirmed else 'unverified'}",
                      file=sys.stderr, flush=True)
                report_producer_failure(child, report)
            raise
    if first is None or wheel is None:
        raise RuntimeError("missing owned stock AE02 before or conditional wheel evidence")
    marker = f"Aether stock AE02 Reaped pid={child.pid} session={first.session}".encode()
    if bounded_file(report, 131072).splitlines().count(marker) != 1:
        raise RuntimeError("owned stock AE02 did not prove a successful Reaped result")
    # Publish files only after both captures and the successful owned exit.
    output.mkdir(mode=0o700)
    for phase in PHASES:
        shutil.copyfile(proof / (phase + ".png"), output / (phase + ".png"))
    result = dict(provenance, desktop_pid=child.pid, session=first.session,
                  window_kind="HWND" if windows else "XID", window=window,
                  scale=1, a_routes=["/", "/about"], b_route="/",
                  wheel=wheel, b_crop_byte_equal=True, owned_host_reaped=True, captures=captures)
    manifest = (json.dumps(result, indent=2) + "\n").encode("ascii")
    if len(manifest) > MANIFEST_LIMIT:
        raise RuntimeError("oversized stock AE02 artifact manifest")
    (output / "evidence.json").write_bytes(manifest)
    print("Aether: stock AE02 owned window pixels and successful Reaped verified", flush=True)
    print("Aether stock AE02 evidence: " + json.dumps(result, separators=(",", ":")), flush=True)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("host", type=Path)
    parser.add_argument("app_sha256")
    parser.add_argument("host_sha256")
    parser.add_argument("--wgc", type=Path)
    parser.add_argument("--staged-bundle", nargs=2, metavar=("PATH", "RECEIPT_SHA256"))
    parser.add_argument("--inside", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    helper = existing_helpers()
    windows = sys.platform == "win32"
    if sys.platform not in ("win32", "linux") or (args.wgc is not None) != windows or windows and args.inside:
        raise RuntimeError("stock AE02 proof requires the specific hosted Windows or Linux observer")
    helper.require_toolbar_host("Windows" if windows else "Linux")
    runner = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    root = Path.cwd().resolve()
    suffix = ".exe" if windows else ""
    checkout, tree = sp.check_output(
        ["git", "rev-parse", "HEAD", "HEAD^{tree}"], text=True, timeout=3,
    ).splitlines()
    bundle_files = None
    if args.staged_bundle:
        if os.environ["GITHUB_SHA"] != checkout:
            raise RuntimeError("staged AE02 bundle must match the test checkout")
        directory, receipt_sha = args.staged_bundle
        directory = Path(directory)
        spec = importlib.util.spec_from_file_location(
            "aether_hosted_bundle", Path(__file__).with_name("build-local-ae02-bundle.py"),
        )
        bundle = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(bundle)
        try:
            bundle_files = bundle.hosted_bundle_files(
                runner, directory, "Windows" if windows else "Linux", (checkout, tree), receipt_sha,
            )
        except (OSError, ValueError):
            raise RuntimeError("invalid owned stock AE02 bundle receipt") from None
        product = helper.exact_product(directory / f"aether{suffix}")
        if args.host != directory / f"aether-engine-host{suffix}":
            raise RuntimeError("expected the feature host from the owned bundle")
    else:
        product = helper.exact_product(root / f"target/debug/aether{suffix}")
    host = helper.exact_product(args.host)
    if args.app != product or host.name != f"aether-engine-host{suffix}":
        raise RuntimeError("expected the literal stock binary and exact feature host")
    if windows:
        if not host.is_relative_to(runner) or args.wgc != helper.exact_product(
                root / "target/debug/examples/owned_windows_sidebar_capture.exe"):
            raise RuntimeError("expected the staged owned Windows host and verified WGC product")
    elif bundle_files is None and host != root / "apps/engine-host/target/debug/aether-engine-host":
        raise RuntimeError("expected the verified Linux feature host")

    def checked_digest(path, expected=None):
        if bundle_files is not None:
            try:
                return bundle.verify_bundled_file(path, bundle_files[path], expected)
            except (OSError, ValueError):
                raise RuntimeError("stock proof bundle file differs from its owned product") from None
        actual = helper.digest(path)
        if expected is not None and actual != expected:
            raise RuntimeError("stock proof products differ from their checked digests")
        return actual

    for expected, path in ((args.app_sha256, product), (args.host_sha256, host)):
        if not re.fullmatch(r"[0-9a-f]{64}", expected):
            raise RuntimeError("stock proof products differ from their checked digests")
        checked_digest(path, expected)
    pr_head = os.environ.get("AETHER_PR_HEAD_SHA") or "not-a-pr"
    helper.verify_toolbar_checkout(pr_head, checkout)
    provenance = dict(checkout_sha=checkout, pr_head_sha=pr_head, desktop_sha256=args.app_sha256,
                      host_sha256=args.host_sha256, run_id=os.environ["GITHUB_RUN_ID"],
                      run_attempt=os.environ["GITHUB_RUN_ATTEMPT"], job=os.environ["GITHUB_JOB"])
    if windows:
        provenance["wgc_sha256"] = helper.digest(args.wgc)
        for name in ("libEGL.dll", "libGLESv2.dll"):
            dll = host.with_name(name)
            if dll.resolve(strict=True) != dll or not dll.is_file() or not dll.stat().st_size:
                raise RuntimeError("stock proof ANGLE DLL is missing from its owned stage")
            provenance[name + "_sha256"] = checked_digest(dll)
    if args.staged_bundle and (windows or args.inside):
        print(f"Aether: matching debug AE02 bundle verified tree={tree} receipt_sha256={receipt_sha}", flush=True)
    output = runner / "aether-stock-local-ae02-proof"
    if output.exists() or output.is_symlink():
        raise RuntimeError("stock AE02 proof requires a new output directory")
    if args.inside:
        inside = args.inside.resolve(strict=True)
        if inside != args.inside or inside.parent != runner:
            raise RuntimeError("stock AE02 Linux scratch directory is not private")
        helper.private_display(inside)
        observe(helper, inside, product, host, None, output, provenance)
        return
    with scratch_directory(runner) as directory:
        if windows:
            observe(helper, directory, product, host, args.wgc, output, provenance)
            return
        for name in ("home", "runtime", "cache", "config", "data"):
            (directory / name).mkdir(mode=0o700)
        authority = directory / "authority"
        authority.touch(mode=0o600)
        token = secrets.token_hex(16)
        (directory / "owner-token").write_text(token, encoding="ascii")
        env = {
            "PATH": "/usr/bin:/bin", "HOME": str(directory / "home"), "LC_ALL": "C.UTF-8",
            "XDG_RUNTIME_DIR": str(directory / "runtime"), "XDG_CACHE_HOME": str(directory / "cache"),
            "XDG_CONFIG_HOME": str(directory / "config"), "XDG_DATA_HOME": str(directory / "data"),
            "XDG_SESSION_TYPE": "x11", "DBUS_SESSION_BUS_ADDRESS": f"unix:path={directory}/no-session",
            "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={directory}/no-system",
            "GPUI_X11_SCALE_FACTOR": "1", "AETHER_OWN_X11_TOKEN": token,
        }
        for key in ("GITHUB_ACTIONS", "RUNNER_ENVIRONMENT", "RUNNER_OS", "RUNNER_TEMP",
                    "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB", "GITHUB_SHA", "AETHER_PR_HEAD_SHA"):
            if key in os.environ:
                env[key] = os.environ[key]
        command = ["timeout", "--kill-after=4s", "78s", "xvfb-run", "-a", "-f", str(authority),
                   "-s", "-screen 0 1280x800x24 -nolisten tcp",
                   sys.executable, "-B", str(Path(__file__).resolve()), str(product), str(host),
                   args.app_sha256, args.host_sha256, "--inside", str(directory)]
        if args.staged_bundle:
            command.extend(["--staged-bundle", *args.staged_bundle])
        sp.run(command, env=env, check=True)


if __name__ == "__main__":
    try:
        main()
    except (KeyError, OSError, RuntimeError, sp.SubprocessError) as error:
        print(f"Aether stock AE02 visual proof NOT verified: {error}", file=sys.stderr)
        sys.exit(1)
