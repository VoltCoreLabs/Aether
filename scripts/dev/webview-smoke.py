"""Run from the repository root after building the fixture example."""
import argparse
import struct
import subprocess
import threading
import time
from pathlib import Path
import os
import sys

binary = Path(os.environ.get(
    "AETHER_SMOKE_BINARY", "apps/engine-host/target/debug/examples/fixture"
))
if sys.platform == "win32":
    if not binary.suffix:
        binary = binary.with_suffix(".exe")


def check_error_history(address, stream, packets):
    from http.client import HTTPConnection
    from urllib.parse import urlsplit

    origin = urlsplit(address)
    port = origin.port
    if (origin.scheme != "http" or port is None
            or origin.netloc != f"127.0.0.1:{port}"
            or origin.path != "/" or origin.query or origin.fragment):
        raise RuntimeError("--error-history requires the engine-host's loopback origin")

    missing_path = "/missing"
    # Direct connection to our fixture only: no proxy and no redirects.
    conn = HTTPConnection("127.0.0.1", port, timeout=3)
    try:
        conn.request("GET", missing_path, headers={"Connection": "close"})
        response = conn.getresponse()
        if response.status != 404:
            raise RuntimeError(f"Expected local HTTP 404, received {response.status}")
        response.read(64 * 1024)
    finally:
        conn.close()
    print("Local /missing HTTP 404")

    def send(frame):
        stream.write(frame)
        stream.flush()

    def wait_page(url, title):
        expected = {f"AETHER_URL={url}".encode(), f"AETHER_TITLE={title}".encode()}
        for value in packets:
            if isinstance(value, bytes) and value in expected:
                print(value.decode())
                expected.remove(value)
                if not expected:
                    return

    base = address.rstrip("/")
    missing = base + missing_path
    about = base + "/about"
    target = missing.encode()
    send(b"N" + struct.pack("<I", len(target)) + target)
    wait_page(missing, "Страница не найдена")
    send(b"b" + bytes(12))
    wait_page(about, "О проекте — Aether")
    send(b"f" + bytes(12))
    wait_page(missing, "Страница не найдена")


def check(edit_keys=False, error_history=False):
    with subprocess.Popen([binary, "--stream"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as host:
        def packet():
            while True:
                tag = host.stdout.read(1)
                if tag not in (b"E", b"F"):
                    error = host.stderr.read().decode("utf-8", "replace")
                    raise RuntimeError(
                        f"Unexpected end of Servo stream (exit={host.poll()}): {error}"
                    )
                size = int.from_bytes(host.stdout.read(4), "little")
                if size > 67_108_872:
                    raise ValueError("Oversized packet")
                data = host.stdout.read(size)
                if len(data) != size:
                    raise ValueError("Truncated packet")
                if tag == b"E":
                    yield data
                else:
                    if size < 8:
                        raise ValueError("Invalid frame packet")
                    width, height = struct.unpack("<II", data[:8])
                    if len(data) != 8 + width * height * 4:
                        raise ValueError("Frame dimensions do not match payload")
                    yield (width, height)

        packets = packet()

        def wait_for(expected):
            for value in packets:
                if isinstance(value, bytes) and expected in value:
                    print(value.decode())
                    return value

        def wait_for_frame_size(width, height):
            for value in packets:
                if value == (width, height):
                    print(f"Servo frame: {width}x{height}")
                    return

        timer = threading.Timer(20, host.kill)
        timer.start()
        try:
            for _ in range(8):
                if host.stdout.readline(1024) == b"AE01\n":
                    break
            else:
                raise RuntimeError("Missing handshake")
            address = wait_for(b"AETHER_URL=").decode().split("=", 1)[1]
            wait_for(b"AETHER_LOAD=Complete")
            host.stdin.write(b"R" + struct.pack("<IIf", 640, 360, 2.0))
            host.stdin.flush()
            wait_for_frame_size(640, 360)
            host.stdin.write(b"R" + struct.pack("<IIf", 320, 180, 1.0))
            host.stdin.flush()
            wait_for_frame_size(320, 180)
            if binary.name.startswith("aether-engine-host"):
                for percent in (150, 100):
                    host.stdin.write(b"Z" + struct.pack("<H", percent) + bytes(10))
                    host.stdin.flush()
                    wait_for(f"AETHER_ZOOM={percent}".encode())
                target = address.rstrip("/") + "/about"
                navigation = target.encode()
                host.stdin.write(b"N" + struct.pack("<I", len(navigation)) + navigation)
                host.stdin.flush()
                wait_for(b"AETHER_URL=" + target.encode())
                wait_for("AETHER_TITLE=О проекте".encode())
                if error_history:
                    check_error_history(address, host.stdin, packets)
                host.communicate(timeout=5)
                if host.returncode != 0:
                    raise RuntimeError(f"Shutdown failed: {host.returncode}")
                return
            time.sleep(0.25)
            for tag in (b"M", b"D", b"U"):
                host.stdin.write(tag + struct.pack("<fff", 110, 17, 0))
            host.stdin.flush()
            time.sleep(0.15)
            host.stdin.write(b"T" + struct.pack("<III", ord("a"), 0, 0))
            host.stdin.flush()
            wait_for(b"Input: ")
            host.stdin.write(b"h" * 13)
            # Stale focus, typing and scrolling must not affect a hidden DOM.
            host.stdin.write(b"G" + bytes(12))
            host.stdin.write(b"T" + struct.pack("<III", ord("x"), 0, 0))
            host.stdin.write(b"W" + struct.pack("<fff", 90, 110, -10))
            host.stdin.flush()
            time.sleep(0.15)
            host.stdin.write(b"s" * 13)
            host.stdin.flush()
            time.sleep(0.15)
            host.stdin.write(b"T" + struct.pack("<III", ord("b"), 0, 0))
            host.stdin.flush()
            wait_for(b"Input: Servoab")
            if edit_keys:
                # The existing field has its caret after "Servoab".
                left, right, delete = (tag + bytes(12) for tag in (b"<", b">", b"X"))
                for commands, expected in (
                    (left + b"T" + struct.pack("<III", ord("x"), 0, 0), b"Servoaxb"),
                    (right + b"T" + struct.pack("<III", ord("y"), 0, 0), b"Servoaxby"),
                    (left + delete, b"Servoaxb"),
                ):
                    host.stdin.write(commands)
                    host.stdin.flush()
                    actual = wait_for(b"AETHER_TITLE=Input: ")
                    if actual != b"AETHER_TITLE=Input: " + expected:
                        raise RuntimeError(f"Expected field value {expected!r}, got {actual!r}")
            host.stdin.write(b"W" + struct.pack("<fff", 90, 110, -60))
            host.stdin.flush()
            wait_for(b"Scroll: 60")
            target = address.rstrip("/") + "/about"
            navigation = target.encode()
            host.stdin.write(b"N" + struct.pack("<I", len(navigation)) + navigation)
            host.stdin.flush()
            wait_for(b"/about")
            host.communicate(timeout=5)
            if host.returncode != 0:
                raise RuntimeError(f"Shutdown failed: {host.returncode}")
        finally:
            timer.cancel()
            if host.poll() is None:
                host.kill()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--edit-keys", action="store_true", help="check caret movement and Delete in the fixture")
    parser.add_argument("--error-history", action="store_true",
                        help="check the built-in 404 page and back/forward in engine-host")
    args = parser.parse_args()
    if args.edit_keys and binary.name not in ("fixture", "fixture.exe"):
        parser.error("--edit-keys requires the fixture example")
    if args.error_history and not binary.name.startswith("aether-engine-host"):
        parser.error("--error-history requires the engine-host binary")
    check(edit_keys=args.edit_keys, error_history=args.error_history)
