"""Run from the repository root after building the fixture example."""
import struct
import subprocess
import threading
import time
from pathlib import Path
import sys

binary = Path("apps/engine-host/target/debug/examples/fixture")
if sys.platform == "win32":
    binary = binary.with_suffix(".exe")


def check():
    with subprocess.Popen([binary, "--stream"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE) as host:
        def wait_for(expected):
            while True:
                tag = host.stdout.read(1)
                if tag not in (b"E", b"F"):
                    raise RuntimeError(f"Stream stopped before {expected!r}")
                size = int.from_bytes(host.stdout.read(4), "little")
                if size > 230400:
                    raise ValueError("Oversized packet")
                data = host.stdout.read(size)
                if tag == b"E" and expected in data:
                    print(data.decode())
                    return

        timer = threading.Timer(20, host.kill)
        timer.start()
        try:
            for _ in range(8):
                if host.stdout.readline(1024) == b"AE01\n":
                    break
            else:
                raise RuntimeError("Missing handshake")
            wait_for(b"Load(Complete)")
            time.sleep(0.25)
            for tag in (b"M", b"D", b"U"):
                host.stdin.write(tag + struct.pack("<fff", 110, 17, 0))
            host.stdin.flush()
            time.sleep(0.15)
            host.stdin.write(b"T" + struct.pack("<III", ord("a"), 0, 0))
            host.stdin.flush()
            wait_for(b"Input: ")
            host.stdin.write(b"W" + struct.pack("<fff", 90, 110, 60))
            host.stdin.flush()
            wait_for(b"Scroll: 60")
            host.communicate(timeout=5)
            if host.returncode != 0:
                raise RuntimeError(f"Shutdown failed: {host.returncode}")
        finally:
            timer.cancel()
            if host.poll() is None:
                host.kill()


if __name__ == "__main__":
    check()
