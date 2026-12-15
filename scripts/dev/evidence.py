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


def png(pixels, width, height):
    if len(pixels) != width * height * 4:
        raise ValueError("Invalid RGBA frame size")
    stride = width * 4
    rows = b"".join(bytes(1) + pixels[i:i + stride]
                    for i in range(0, len(pixels), stride))
    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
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
                (tag == b"F" and 8 <= size <= 67_108_872)):
            raise ValueError("Invalid packet")
        data = stream.read(size)
        if len(data) != size:
            raise ValueError("Truncated packet")
        if tag == b"E":
            print(data.decode("utf8"))
            ready |= b"AETHER_TITLE=Aether: Servo DOM ready" in data
            loaded |= b"AETHER_LOAD=Complete" in data
        elif ready and loaded:
            width, height = struct.unpack("<II", data[:8])
            pixels = data[8:]
            if not (1 <= width <= 4096 and 1 <= height <= 4096
                    and len(pixels) == width * height * 4):
                raise ValueError("Invalid frame dimensions")
            background = pixels.count(bytes((18, 24, 39, 255)))
            if not width * height // 2 < background < width * height:
                continue
            if first is not None and first[:2] != (width, height):
                first = None
            if first is not None and pixels == first[2]:
                continue
            name = "first.png" if first is None else "changed.png"
            (output / name).write_bytes(png(pixels, width, height))
            print(name, f"{width}x{height}", hashlib.sha256(pixels).hexdigest())
            if first is not None:
                return
            first = (width, height, pixels)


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
