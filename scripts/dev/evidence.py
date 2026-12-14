"""Capture two distinct Servo frames from a staged dev executable."""
import hashlib
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import zlib


def chunk(tag, data):
    return (struct.pack(">I", len(data)) + tag + data
            + struct.pack(">I", zlib.crc32(tag + data)))


def png(pixels):
    if len(pixels) != 320 * 180 * 4:
        raise ValueError("Invalid RGBA frame size")
    rows = b"".join(bytes(1) + pixels[i:i + 1280]
                    for i in range(0, len(pixels), 1280))
    header = struct.pack(">IIBBBBB", 320, 180, 8, 6, 0, 0, 0)
    return (bytes.fromhex("89504e470d0a1a0a") + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def capture(stream, output):
    for _ in range(8):
        if stream.readline(1024) == b"AE01\n":
            break
    else:
        raise RuntimeError("Missing AE01 handshake")
    ready = loaded = False
    first = None
    while True:
        header = stream.read(5)
        if len(header) != 5:
            raise RuntimeError("Early EOF or capture timeout")
        tag, size = struct.unpack("<cI", header)
        if not ((tag == b"E" and size <= 4096) or
                (tag == b"F" and size == 230400)):
            raise ValueError("Invalid packet")
        data = stream.read(size)
        if len(data) != size:
            raise ValueError("Truncated packet")
        if tag == b"E":
            print(data.decode("utf8"))
            ready |= b"Aether: Servo DOM ready" in data
            loaded |= b"Load(Complete)" in data
        elif ready and loaded and data != first:
            background = data.count(bytes((18, 24, 39, 255)))
            if not 28800 < background < 57600:
                continue
            name = "first.png" if first is None else "changed.png"
            (output / name).write_bytes(png(data))
            print(name, hashlib.sha256(data).hexdigest())
            if first is not None:
                return
            first = data


def main():
    binary = Path("apps/engine-host/target/debug/examples/fixture")
    if sys.platform == "win32":
        binary = binary.with_suffix(".exe")
    output = Path("target/servo-evidence")
    output.mkdir(parents=True, exist_ok=True)
    for name in ("first.png", "changed.png"):
        (output / name).unlink(missing_ok=True)
    with tempfile.TemporaryDirectory() as work:
        staged = shutil.copy2(binary.resolve(), work)
        print("Staged executable without source files:", binary.name)
        with subprocess.Popen([staged, "--stream"], cwd=work,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE) as host:
            timer = threading.Timer(30, host.kill)
            timer.start()
            try:
                capture(host.stdout, output)
                host.communicate(timeout=5)
                if host.returncode != 0:
                    raise RuntimeError(f"Shutdown failed: {host.returncode}")
                print("Clean shutdown")
            finally:
                timer.cancel()
                if host.poll() is None:
                    host.kill()


if __name__ == "__main__":
    main()
