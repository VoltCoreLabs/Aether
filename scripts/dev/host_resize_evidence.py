"""Verify actual resize of Aether's built-in local page with a trusted host."""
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

# At 1x, each transition has different CSS margins than a stretched old layout.
SIZES = ((320, 180), (768, 360), (240, 300), (320, 180))
FRAME_LIMIT = 8 + max(w * h for w, h in SIZES) * 4
CANVAS = {bytes((243, 243, 247, 255)), bytes((247, 243, 243, 255))}
WHITE = b"\xff" * 4
LOCAL_START = re.compile(rb"AETHER_URL=http://127\.0\.0\.1:([1-9][0-9]{0,4})/")


def layout_rows(rgba, width, height):
    """Count central rows with the expected CSS card edge on both sides."""
    # CSS: padding clamp(16px, 5vw, 48px) and card max-width 560px.
    margin = max(16, min(width // 20, 48), (width - 560) // 2)
    rows = range(3 * height // 10, 7 * height // 10, 5)
    matched = 0
    for y in rows:
        def pixel(x):
            offset = (y * width + x) * 4
            return rgba[offset:offset + 4]

        if (
            all(pixel(x) in CANVAS for x in (margin - 3, width - margin + 2))
            and all(pixel(x) == WHITE for x in (margin + 3, width - margin - 4))
        ):
            matched += 1
    return matched if matched * 2 >= len(rows) else 0


def check_frames(stream, record, *, resize_started=None, clock=time.monotonic_ns):
    budget = 8192
    while budget:
        line = stream.readline(budget)
        if line == b"AE01\n":
            break
        if not line.endswith(b"\n"):
            raise ValueError("Missing AE01 handshake")
        budget -= len(line)
    else:
        raise ValueError("Missing AE01 handshake")

    address = titled = complete = False
    for index, (width, height) in enumerate(SIZES):
        skipped = 0
        while True:
            header = stream.read(5)
            if len(header) != 5:
                raise ValueError(f"Host stream ended before layout at {width}x{height}")
            tag, length = struct.unpack("<cI", header)
            if not ((tag == b"E" and length <= 4096) or (tag == b"F" and 8 <= length <= FRAME_LIMIT)):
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
                continue

            received_ns = clock() if index and resize_started is not None else None
            actual_width, actual_height = struct.unpack_from("<II", data)
            if not (actual_width and actual_height and length == 8 + actual_width * actual_height * 4):
                raise ValueError("Invalid AE01 frame dimensions")
            if (actual_width, actual_height) == (width, height) and address and titled and complete:
                rows = layout_rows(memoryview(data)[8:], width, height)
                if rows:
                    stage = {"width": width, "height": height,
                             "matching_rows": rows, "skipped_frames": skipped}
                    if received_ns is not None:
                        started_ns = resize_started(index)
                        if started_ns is None or received_ns < started_ns:
                            skipped += 1
                            continue
                        stage["resize_to_frame_ms"] = (received_ns - started_ns) / 1_000_000
                    record(stage)
                    break
            skipped += 1


def run_probe(binary, directory, *, timings=False, clock=time.monotonic_ns):
    env = dict(os.environ, AETHER_GPU="0", AETHER_THEME="light")
    if os.name != "nt":
        env["LIBGL_ALWAYS_SOFTWARE"] = "1"
    notices = queue.Queue(maxsize=len(SIZES) + 1)
    starts = {}
    starts_lock = threading.Lock()
    host = subprocess.Popen(
        [binary, "--stream"],
        cwd=directory,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
    )

    def resize_started(index):
        with starts_lock:
            return starts.get(index)

    def read_stream():
        try:
            check_frames(host.stdout, notices.put,
                         resize_started=resize_started if timings else None, clock=clock)
            # Continue draining while stdin closes; do not save raw output.
            while host.stdout.read(65536):
                pass
        except ValueError as exc:
            notices.put(exc)
        except OSError:
            notices.put(ValueError("Cannot read host stdout"))

    reader = threading.Thread(target=read_stream, daemon=True)
    reader.start()
    results = []
    try:
        for index, (width, height) in enumerate(SIZES):
            if index:
                command = struct.pack("<cIIf", b"R", width, height, 1.0)
                if timings:
                    with starts_lock:
                        starts[index] = clock()
                host.stdin.write(command)
                host.stdin.flush()
            try:
                result = notices.get(timeout=10 if index else 20)
            except queue.Empty:
                raise ValueError(f"Timed out waiting for layout at {width}x{height}") from None
            if isinstance(result, ValueError):
                raise result
            results.append(result)
        host.stdin.close()
        try:
            code = host.wait(timeout=10)
        except subprocess.TimeoutExpired:
            raise ValueError("Host did not exit after stdin EOF") from None
        if code:
            raise ValueError(f"Host exited with code {code}")
    finally:
        if host.poll() is None:
            host.kill()
            host.wait(timeout=3)
        reader.join(3)
        if reader.is_alive():
            raise ValueError("Host output did not close")
        host.stdin.close()
        host.stdout.close()
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--timings", action="store_true",
                        help="include resize-to-matching-frame milliseconds (not startup or display)")
    args = parser.parse_args()
    if sys.platform not in ("win32", "linux"):
        parser.error("resize evidence requires Windows or Linux")
    binary = args.binary.resolve()
    name = "aether-engine-host.exe" if os.name == "nt" else "aether-engine-host"
    if binary.name.lower() != name or not binary.is_file() or not os.access(binary, os.X_OK):
        parser.error(f"--binary must point to a built {name}")
    try:
        with tempfile.TemporaryDirectory(prefix="aether-host-resize-") as directory:
            results = run_probe(binary, directory, timings=args.timings)
    except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
        message = str(exc) if isinstance(exc, ValueError) else "Cannot open or reap owned host"
        parser.exit(1, message + "\n")
    print(json.dumps({"mode": "local_software_light", "scale": 1, "stages": results}))


if __name__ == "__main__":
    main()
