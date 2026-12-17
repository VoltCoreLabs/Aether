"""Verify a click on the real built-in link after resizing the local host."""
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

INITIAL = (320, 180)
SIZE = (768, 640)
FRAME_BYTES = 8 + SIZE[0] * SIZE[1] * 4
CANVAS = {bytes((243, 243, 247, 255)), bytes((247, 243, 243, 255))}
ACCENT = {bytes((105, 74, 176, 255)), bytes((176, 74, 105, 255))}
LOCAL_START = re.compile(rb"AETHER_URL=http://127\.0\.0\.1:([1-9][0-9]{0,4})/")
TITLE = b"AETHER_TITLE=Aether"
ABOUT_TITLE = "AETHER_TITLE=О проекте — Aether".encode("utf-8")
COMPLETE = b"AETHER_LOAD=Complete"
WHITE = b"\xff" * 4


def locate_link(rgba):
    """Locate the unique accent underline inside the reflowed light card."""
    width, height = SIZE
    if len(rgba) != width * height * 4 or bytes(rgba[:4]) not in CANVAS:
        return None

    def pixel(x, y):
        index = (y * width + x) * 4
        return bytes(rgba[index:index + 4])

    lines = []
    # The card is centered (max-width 560); its link is below the content
    # in the left half, after the old viewport's bottom edge.
    for y in range(height // 2, 4 * height // 5):
        if pixel(660, y) != WHITE or pixel(666, y) not in CANVAS:
            continue
        start = None
        for x in range(124, 350):
            if pixel(x, y) in ACCENT and x != 349:
                if start is None:
                    start = x
            elif start is not None:
                if 124 < start and 40 <= x - start <= 110 and x < 349:
                    lines.append((start, x, y))
                start = None
    if not lines:
        return None
    left, right, y = lines[0]
    if any(abs(x1 - left) > 2 or abs(x2 - right) > 2 or row - y > 2
           for x1, x2, row in lines[1:]):
        return None
    # Pick a point over the text just inside the underlined link.
    return (left + right - 1) // 2, y - 5


def packets(stream):
    remaining = 8192
    while remaining:
        line = stream.readline(remaining)
        if line == b"AE01\n":
            break
        if not line.endswith(b"\n"):
            raise ValueError("Missing AE01 handshake")
        remaining -= len(line)
    else:
        raise ValueError("Missing AE01 handshake")

    while True:
        header = stream.read(5)
        if not header:
            return
        if len(header) != 5:
            raise ValueError("Incomplete AE01 header")
        tag, size = struct.unpack("<cI", header)
        if not ((tag == b"E" and size <= 4096) or (tag == b"F" and 8 <= size <= FRAME_BYTES)):
            raise ValueError("Invalid AE01 packet")
        data = stream.read(size)
        if len(data) != size:
            raise ValueError("Incomplete AE01 packet")
        if tag == b"F":
            width, height = struct.unpack_from("<II", data)
            if (width, height) not in (INITIAL, SIZE) or size != 8 + width * height * 4:
                raise ValueError("Unexpected frame dimensions")
        if tag == b"E" and data.startswith(b"AETHER_ERROR="):
            raise ValueError("Host reported a page error")
        yield tag, data


def wait_start(source):
    start = None
    title = complete = painted = False
    for tag, data in source:
        if tag == b"E":
            if data.startswith(b"AETHER_URL="):
                match = LOCAL_START.fullmatch(data)
                if not match or int(match[1]) > 65535:
                    raise ValueError("Expected the built-in loopback start page")
                start = data
            elif data.startswith(b"AETHER_TITLE="):
                title = data == TITLE
            elif data.startswith(b"AETHER_LOAD="):
                complete = data == COMPLETE
        elif struct.unpack_from("<II", data) == INITIAL:
            painted = painted or data[8:12] in CANVAS
        if start and title and complete and painted:
            return start
    raise ValueError("Host exited before the initial local page")


def wait_link(source, start):
    for tag, data in source:
        if tag == b"E" and data.startswith(b"AETHER_URL=") and data != start:
            raise ValueError("Initial page changed before click")
        if tag == b"F" and struct.unpack_from("<II", data) == SIZE:
            if point := locate_link(memoryview(data)[8:]):
                return point
    raise ValueError("Host exited before a unique link was visible after resize")


def wait_about(source, start, *, require_complete=True):
    about = start + b"about"
    arrived = title = complete = False
    for tag, data in source:
        if tag != b"E":
            continue
        if data.startswith(b"AETHER_URL="):
            if data not in (start, about):
                raise ValueError("Click reached an unexpected address")
            arrived = data == about
            if not arrived:
                title = complete = False
        elif data.startswith(b"AETHER_TITLE="):
            title = data == ABOUT_TITLE
        elif data.startswith(b"AETHER_LOAD="):
            complete = arrived and data == COMPLETE
        if arrived and title and (complete or not require_complete):
            return
    raise ValueError("Host exited before the local about page completed")


def wait_link_after_back(source, start):
    about = start + b"about"
    arrived = title = False
    for tag, data in source:
        if tag == b"E":
            if data.startswith(b"AETHER_URL="):
                if data != start and (data != about or arrived):
                    raise ValueError("Back reached an unexpected address")
                arrived = data == start
            elif data.startswith(b"AETHER_TITLE="):
                title = data == TITLE
        elif arrived and title and struct.unpack_from("<II", data) == SIZE:
            if point := locate_link(memoryview(data)[8:]):
                return point
    raise ValueError("Host exited before the returned start page had a unique visible link")


def click(stdin, x, y):
    for tag in (b"M", b"D", b"U"):
        stdin.write(struct.pack("<cfff", tag, x, y, 0.0))
    stdin.flush()


def verify_click(stdout, stdin, notify, *, roundtrip=False):
    source = packets(stdout)
    start = wait_start(source)
    notify(None)
    stdin.write(struct.pack("<cIIf", b"R", *SIZE, 1.0))
    stdin.flush()
    x, y = wait_link(source, start)
    notify((x, y))
    click(stdin, x, y)
    wait_about(source, start)
    notify(None)
    if roundtrip:
        stdin.write(struct.pack("<c12x", b"b"))  # AE01 Control::Back.
        stdin.flush()
        x, y = wait_link_after_back(source, start)
        notify((x, y))
        click(stdin, x, y)
        # A cached history target does not have to send a new Complete.
        wait_about(source, start, require_complete=False)
        notify(None)


def run_probe(binary, directory, *, roundtrip=False):
    env = dict(os.environ, AETHER_GPU="0", AETHER_THEME="light")
    if os.name != "nt":
        env["LIBGL_ALWAYS_SOFTWARE"] = "1"
    phases = [
        ("the initial local page", 20),
        ("a visible link after resize", 10),
        ("the local about page after click", 10),
    ]
    if roundtrip:
        phases += [
            ("the start page and a visible link after Back", 10),
            ("the local about page after the second click", 10),
        ]
    notices = queue.Queue(maxsize=len(phases) + 1)
    host = subprocess.Popen(
        [binary, "--stream"],
        cwd=directory,
        env=env,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
    )

    def drive():
        try:
            verify_click(host.stdout, host.stdin, notices.put, roundtrip=roundtrip)
            while host.stdout.read(65536):
                pass
        except ValueError as exc:
            notices.put(exc)
        except OSError:
            notices.put(ValueError("Could not read from or send input to owned host"))

    reader = threading.Thread(target=drive, daemon=True)
    reader.start()
    results = []
    try:
        for phase, timeout in phases:
            try:
                result = notices.get(timeout=timeout)
            except queue.Empty:
                raise ValueError(f"Timed out waiting for {phase}") from None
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
    return (results[1], results[3]) if roundtrip else results[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--roundtrip", action="store_true",
                        help="also go Back and click the link on the returned local start page")
    args = parser.parse_args()
    if sys.platform not in ("win32", "linux"):
        parser.error("resize hit test requires Windows or Linux")
    binary = args.binary.resolve()
    name = "aether-engine-host.exe" if os.name == "nt" else "aether-engine-host"
    if binary.name.lower() != name or not binary.is_file() or not os.access(binary, os.X_OK):
        parser.error(f"--binary must point to a built {name}")
    try:
        with tempfile.TemporaryDirectory(prefix="aether-host-hit-") as directory:
            result = run_probe(binary, directory, roundtrip=args.roundtrip)
    except (OSError, ValueError, subprocess.TimeoutExpired) as exc:
        reason = str(exc) if isinstance(exc, ValueError) else "Cannot launch or reap owned host"
        parser.exit(1, reason + "\n")
    first_click, second_click = result if args.roundtrip else (result, None)
    report = {"scale": 1, "viewport": SIZE, "click": first_click, "local_about_loaded": True}
    if second_click is not None:
        report["roundtrip"] = {"click": second_click, "local_about_reopened": True}
    print(json.dumps(report))


if __name__ == "__main__":
    main()
