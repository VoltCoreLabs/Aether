#!/usr/bin/env python3
"""Capture only Aether's own stock-history window inside private Xvfb."""

import hashlib
import json
import os
from pathlib import Path
import re
import secrets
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


def owned_window(pid, title):
    search = sp.run(["xdotool", "search", "--all", "--onlyvisible", "--pid", str(pid)],
                    capture_output=True, timeout=3)
    ids = search.stdout.splitlines()
    if search.returncode == 1 and not ids:
        return None
    if search.returncode or len(ids) != 1 or not re.fullmatch(rb"[1-9][0-9]*", ids[0]):
        raise RuntimeError("expected one mapped X11 window for the owned PID")
    xid = ids[0].decode("ascii")
    owner = sp.check_output(["xdotool", "getwindowpid", xid], timeout=3).strip()
    if owner != str(pid).encode("ascii"):
        raise RuntimeError("mapped X11 window no longer belongs to the owned PID")
    # getwindowname prefers _NET_WM_NAME; search --name misreads legacy WM_NAME.
    name = sp.check_output(["xdotool", "getwindowname", xid], timeout=3)
    return xid if name.rstrip(b"\n") == title.encode("utf-8") else None


def wait_owned(child, condition, label):
    deadline = time.monotonic() + 8
    while time.monotonic() < deadline:
        status = child.poll()
        if status is not None:
            raise RuntimeError(f"owned history probe exited before {label} (exit={status})")
        value = condition()
        if value is not None:
            return value
        time.sleep(0.06)
    raise RuntimeError(f"owned history capture timed out at {label}")


def capture(child, directory, name, title):
    ready = directory / (name + ".ready")
    ack = directory / (name + ".ack")
    if ack.exists() or ack.is_symlink():
        raise RuntimeError("unexpected preexisting capture acknowledgement")

    def get_ready():
        if not ready.exists():
            return None
        if ready.is_symlink() or ready.stat().st_size != len(b"ready\n") or ready.read_bytes() != b"ready\n":
            raise RuntimeError("invalid owned history capture ready marker")
        return owned_window(child.pid, title)

    xid = wait_owned(child, get_ready, name)
    png = directory / (name + ".png")
    sp.run(["import", "-quiet", "-window", xid, str(png)], check=True, timeout=4)
    if child.poll() is not None or owned_window(child.pid, title) != xid:
        raise RuntimeError("owned mapped window changed during capture")
    if not 45 <= png.stat().st_size <= MAX_IMAGE:
        raise RuntimeError("expected a bounded window PNG from Xvfb")
    with png.open("rb") as stream:
        header = stream.read(24)
        stream.seek(-12, os.SEEK_END)
        trailer = stream.read()
    if (len(header) != 24 or trailer != b"\x00\x00\x00\x00IEND\xaeB\x60\x82"
            or header[:16] != b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR"
            or not all(0 < size <= 1280 for size in struct.unpack("!II", header[16:24]))):
        raise RuntimeError("expected a bounded window PNG from Xvfb")
    with ack.open("xb") as receipt:
        receipt.write(b"captured\n")
    return png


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


def run_owned(directory, output, pr_head, checkout):
    private_display(directory)
    root = Path.cwd().resolve()
    smoke = exact_product(root / "target/debug/examples/toolbar_smoke")
    host = exact_product(root / "apps/engine-host/target/debug/aether-engine-host")
    probes = {"example_sha256": digest(smoke), "host_sha256": digest(host)}
    env = dict(os.environ, AETHER_OWN_WINDOW_CAPTURE_DIR=str(directory))
    child = sp.Popen([str(smoke), "--history-controls"], env=env)
    try:
        pngs = [capture(child, directory, label, title) for label, title in STAGES]
        if child.wait(timeout=23):
            raise RuntimeError("owned history example exited unsuccessfully")
    finally:
        if child.poll() is None:
            child.terminate()
            try:
                child.wait(timeout=5)
            except sp.TimeoutExpired:
                child.kill()
                child.wait(timeout=3)
    images = {p.name: digest(p) for p in pngs}
    if len(set(images.values())) != len(STAGES):
        raise RuntimeError("history captures did not contain two different UI images")
    metadata = dict(pr_head_sha=pr_head, checkout_sha=checkout, capture="owned X11 window only",
                    images=images, **probes)
    output.mkdir(mode=0o700)
    for png in pngs:
        png.replace(output / png.name)
    (output / "evidence.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
    print("Aether: captured Start 00 and About 10 in the owned Xvfb window")


def main(argv):
    if len(argv) == 5 and argv[0] == "--inside":
        _mode, directory, output, pr_head, checkout = argv
        run_owned(Path(directory), Path(output), pr_head, checkout)
        return
    if argv or os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_OS") != "Linux":
        raise RuntimeError("owned history capture is only for the Linux CI step")
    runner_temp = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    output = runner_temp / "aether-history-screens"
    if output.exists() or output.is_symlink():
        raise RuntimeError("capture destination must not already exist")
    checkout = sp.check_output(["git", "rev-parse", "--verify", "HEAD"], text=True).strip()
    pr_head = os.environ.get("AETHER_PR_HEAD_SHA") or "not-a-pr"
    if not re.fullmatch(r"[a-f0-9]{40}", checkout) or not re.fullmatch(r"[a-f0-9]{40}|not-a-pr", pr_head):
        raise RuntimeError("invalid stock history checkout provenance")
    with tempfile.TemporaryDirectory(prefix="aether-stock-history-", dir=runner_temp) as temp:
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
                "--inside", str(directory), str(output), pr_head, checkout], env=env, check=True)


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (OSError, RuntimeError, KeyError, sp.SubprocessError) as error:
        # Never publish an unverified image; this step must not look green.
        print(f"Aether: owned history screenshots NOT RUN or not verified ({type(error).__name__})",
              file=sys.stderr)
        if isinstance(error, RuntimeError):
            print(str(error), file=sys.stderr)
        sys.exit(1)
