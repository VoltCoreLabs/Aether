"""Run from the repository root after building the fixture example."""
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


def check():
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
    check()
