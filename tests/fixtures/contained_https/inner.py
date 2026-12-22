"""Unprivileged guest for the fixed, synthetic HTTPS fixture. No Internet mode."""
import asyncio
import contextlib
import errno
import os
from pathlib import Path
import re
import socket
import sys

OK = b"Servo HTTPS: contained synthetic GET rendered exact fixture"
UDS = "/fixture/channel/relay.sock"
PORT = 18443
MAX_BYTES = 192 * 1024


def check_inherited_fds():
    # Run before asyncio creates epoll and its own wakeup socketpair. The FD used
    # by listdir itself is already closed; readlink avoids printing any target.
    for fd in os.listdir("/proc/self/fd"):
        if int(fd) <= 2:
            continue
        try:
            os.readlink(f"/proc/self/fd/{fd}")
        except FileNotFoundError:
            continue
        raise RuntimeError("unexpected inherited descriptor")


def check_guest():
    check_inherited_fds()
    if os.getuid() == 0 or set(os.listdir("/sys/class/net")) != {"lo"}:
        raise RuntimeError("guest identity or namespace")
    status = dict(line.split(":", 1) for line in Path("/proc/self/status").read_text().splitlines())
    if status["NoNewPrivs"].strip() != "1" or any(
        int(status[name].strip(), 16) for name in ("CapEff", "CapPrm", "CapBnd", "CapAmb")
    ):
        raise RuntimeError("guest capabilities")
    if set(os.environ) - {"HOME", "PATH", "LC_CTYPE"} or os.environ["HOME"] != "/tmp/owned-home":
        raise RuntimeError("unexpected guest environment")
    if any(Path(p).exists() for p in ("/var/run/docker.sock", "/home/runner", "/github", "/workspace")):
        raise RuntimeError("unexpected host mount")
    # UDP connect is route selection only: never send(2) or write even one byte.
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        try:
            probe.connect(("192.0.2.1", 9))
        except OSError as error:
            if error.errno != errno.ENETUNREACH:
                raise RuntimeError("unconfirmed absence of external route") from None
        else:
            raise RuntimeError("unexpected route outside the namespace")


async def copy_limited(reader, writer):
    count = 0
    while part := await reader.read(8192):
        count += len(part)
        if count > MAX_BYTES:
            raise RuntimeError("fixture stream exceeded limit")
        writer.write(part)
        await writer.drain()
    if writer.can_write_eof():
        writer.write_eof()


async def main():
    Path(os.environ["HOME"]).mkdir(mode=0o700)
    runtime = Path("/tmp/owned-xdg")
    runtime.mkdir(mode=0o700)
    admitted = 0
    failures = []
    handlers = set()

    async def accept(reader, writer):
        nonlocal admitted
        admitted += 1
        upstream = None
        try:
            if admitted != 1:
                raise RuntimeError("duplicate proxy connection")
            async with asyncio.timeout(18):
                back, upstream = await asyncio.open_unix_connection(UDS, limit=16384)
                async with asyncio.TaskGroup() as group:
                    group.create_task(copy_limited(reader, upstream))
                    group.create_task(copy_limited(back, writer))
        except Exception:
            failures.append(True)
        finally:
            writer.close()
            if upstream:
                upstream.close()

    def schedule(reader, writer):
        work = asyncio.create_task(accept(reader, writer))
        handlers.add(work)
        work.add_done_callback(handlers.discard)

    try:
        server = await asyncio.start_server(schedule, "127.0.0.1", PORT, limit=16384)
    except OSError:
        print("guest failure: adapter", flush=True)
        raise
    async with server:
        process = await asyncio.create_subprocess_exec(
            "/usr/bin/xvfb-run", "-a", "-s", "-screen 0 640x480x24 -nolisten tcp",
            "/fixture/contained_https", stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
            env={"HOME": os.environ["HOME"], "PATH": "/usr/bin:/bin",
                 "XDG_RUNTIME_DIR": str(runtime), "LIBGL_ALWAYS_SOFTWARE": "1"},
            limit=4096, close_fds=True,
        )
        try:
            async with asyncio.timeout(24):
                total = 0
                markers = 0
                ancillary = []
                while line := await process.stdout.readline():
                    total += len(line)
                    if total > 4096:
                        raise RuntimeError("unbounded guest output")
                    line = line.rstrip(b"\r\n")
                    markers += line == OK
                    if match := re.fullmatch(rb"Servo HTTPS: ancillary cancelled=([0-9]{1,10})", line):
                        ancillary.append(int(match[1]))
                rc = await process.wait()
                server.close()
                if handlers:
                    await asyncio.gather(*handlers)
        finally:
            if process.returncode is None:
                with contextlib.suppress(ProcessLookupError):
                    process.kill()
                await process.wait()
        if rc != 0 or markers != 1 or len(ancillary) != 1 or ancillary[0] > 0xFFFFFFFF:
            print("guest failure: native", flush=True)
            raise RuntimeError("native fixture failed")
        if admitted != 1 or failures:
            print("guest failure: receipt", flush=True)
            raise RuntimeError("single-channel check failed")
    print(f"guest: ancillary_cancelled={ancillary[0]}")
    print("guest: uid_nonroot caps_zero nnp lo_only no_direct_route single_fixture_socket title_pixels")


if __name__ == "__main__":
    if len(sys.argv) != 1:
        raise SystemExit(2)
    try:
        check_guest()
    except (OSError, RuntimeError, KeyError):
        print("guest failure: isolation", flush=True)
        raise SystemExit(1) from None
    asyncio.run(main())
