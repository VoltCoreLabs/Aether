"""Measure startup of an already-built, trusted local aether-engine-host."""
import argparse
import json
import os
from pathlib import Path
import queue
import re
import struct
import subprocess
import sys
import tempfile
import threading
import time

STARTUP_SECONDS = 20
SHUTDOWN_SECONDS = 10
CLEANUP_SECONDS = 3
HANDSHAKE_LIMIT = 8192
WIDTH, HEIGHT = 320, 180
FRAME_BYTES = 8 + WIDTH * HEIGHT * 4

# The light built-in page paints --canvas in the top-left body padding.
# The same RGB pixel can arrive as RGBA or BGRA on the raw AE01 wire.
CANVAS = {bytes((243, 243, 247, 255)), bytes((247, 243, 243, 255))}
LOCAL_START = re.compile(rb"AETHER_URL=http://127\.0\.0\.1:([1-9][0-9]{0,4})/")


def collect(stream, started, clock=time.monotonic_ns):
    """Stop when the local page, not just the first frame, is ready."""
    def elapsed():
        return (clock() - started) / 1_000_000

    budget = HANDSHAKE_LIMIT
    while budget:
        line = stream.readline(budget)
        if line == b"AE01\n":
            break
        if not line.endswith(b"\n"):
            raise ValueError("Missing AE01 handshake")
        budget -= len(line)
    else:
        raise ValueError("Missing AE01 handshake")
    timings = {"ae01_ms": elapsed()}
    address = titled = complete = painted = False

    while True:
        header = stream.read(5)
        if len(header) != 5:
            raise ValueError("Host stream ended before the start page was ready")
        tag, length = struct.unpack("<cI", header)
        if not ((tag == b"E" and length <= 4096) or (tag == b"F" and length == FRAME_BYTES)):
            raise ValueError("Unexpected AE01 packet")
        data = stream.read(length)
        if len(data) != length:
            raise ValueError("Incomplete AE01 packet")
        if tag == b"E":
            if data.startswith(b"AETHER_ERROR="):
                raise ValueError("Host reported a page error")
            if data.startswith(b"AETHER_URL="):
                match = LOCAL_START.fullmatch(data)
                address = bool(match and int(match[1]) <= 65535)
            if data.startswith(b"AETHER_TITLE="):
                titled = data == b"AETHER_TITLE=Aether"
            if data.startswith(b"AETHER_LOAD="):
                complete = data == b"AETHER_LOAD=Complete"
        else:
            width, height = struct.unpack_from("<II", data)
            if (width, height) != (WIDTH, HEIGHT):
                raise ValueError("Unexpected frame dimensions")
            if "first_frame_ms" not in timings:
                timings["first_frame_ms"] = elapsed()
            painted = painted or data[8:12] in CANVAS
        if address and titled and complete and painted:
            timings["page_ready_ms"] = elapsed()
            return timings


def summarize(runs):
    # The first process is not evidence that the OS disk cache was cold.
    first, *warm = runs
    repeated = None
    if warm:
        repeated = {"runs": len(warm)}
        for stage in first:
            samples = sorted(run[stage] for run in warm)
            repeated[stage] = {
                f"p{p}": round(samples[(len(samples) * p + 99) // 100 - 1], 3)
                for p in (50, 95, 99)
            }
    return {
        "first_process": {stage: round(value, 3) for stage, value in first.items()},
        "repeated_processes": repeated,
    }


def run_once(binary, directory):
    # No GPUI, visible helper window, profile argument, or navigation command.
    env = dict(os.environ, AETHER_GPU="0", AETHER_THEME="light")
    if os.name != "nt":
        env["LIBGL_ALWAYS_SOFTWARE"] = "1"
    result = queue.Queue(maxsize=1)
    started = time.monotonic_ns()
    host = subprocess.Popen(
        [binary, "--stream"],
        cwd=directory,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
    )

    def read_stream():
        try:
            timings = collect(host.stdout, started)
        except (ValueError, OSError) as exc:
            result.put(exc if isinstance(exc, ValueError) else ValueError("Cannot read host stdout"))
            return
        result.put(timings)
        # Keep draining during shutdown so the process cannot block on stdout.
        try:
            while host.stdout.read(65536):
                pass
        except OSError:
            pass

    reader = threading.Thread(target=read_stream, daemon=True)
    reader.start()
    try:
        try:
            remaining = STARTUP_SECONDS - (time.monotonic_ns() - started) / 1e9
            value = result.get(timeout=max(0, remaining))
        except queue.Empty:
            raise ValueError("Timed out waiting for the local start page") from None
        if isinstance(value, ValueError):
            raise value
        host.stdin.close()
        try:
            code = host.wait(timeout=SHUTDOWN_SECONDS)
        except subprocess.TimeoutExpired:
            raise ValueError("Host did not exit after stdin EOF") from None
        if code != 0:
            raise ValueError(f"Host exited with code {code}")
        return value
    finally:
        if host.poll() is None:
            host.kill()
            host.wait(timeout=CLEANUP_SECONDS)
        reader.join(CLEANUP_SECONDS)
        if reader.is_alive():
            raise ValueError("Host output did not close")
        host.stdin.close()
        host.stdout.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--runs", type=int, default=10, metavar="1..100")
    args = parser.parse_args()
    if sys.platform not in ("win32", "linux"):
        parser.error("startup measurements require Windows or Linux")
    if not 1 <= args.runs <= 100:
        parser.error("--runs must be between 1 and 100")
    binary = args.binary.resolve()
    name = "aether-engine-host.exe" if os.name == "nt" else "aether-engine-host"
    if binary.name.lower() != name or not binary.is_file() or not os.access(binary, os.X_OK):
        parser.error(f"--binary must point to a built {name}")

    timings = []
    with tempfile.TemporaryDirectory(prefix="aether-host-startup-") as work:
        for index in range(1, args.runs + 1):
            try:
                timings.append(run_once(binary, work))
            except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
                message = str(exc) if isinstance(exc, ValueError) else "Cannot launch or reap host"
                parser.exit(1, f"Run {index}: {message}\n")
    print(json.dumps({"mode": "local_software_light", **summarize(timings)}))


if __name__ == "__main__":
    main()
