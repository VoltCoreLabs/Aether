"""Unprivileged guest for the fixed, synthetic HTTPS fixture. No Internet mode."""
import asyncio
import contextlib
import errno
import os
from pathlib import Path
import re
import socket
import stat
import sys

OK = b"Servo HTTPS: contained synthetic GET rendered exact fixture"
UDS = "/fixture/channel/relay.sock"
PORT = 18443
MAX_BYTES = 192 * 1024

# The controller imports the same vocabulary. Stderr is never collected; no
# other driver text, payload, process status number or identifier is relayed.
PHASES = (b"entry", b"guarded", b"servo", b"surface", b"view", b"request", b"document", b"screenshot")
FAILURE_CATEGORIES = {
    b"isolated Linux fixture without arguments required": b"guard",
    b"cannot inspect namespace": b"guard",
    b"loopback-only fixture namespace required": b"guard",
    b"ambient network configuration is not supported": b"guard",
    b"missing fixture CA": b"ca",
    b"separate fixture CA file required": b"ca",
    b"unreadable fixture CA": b"ca",
    b"exactly one usable fixture CA required": b"ca",
    b"TLS provider initialization failed": b"provider",
    b"software surface unavailable": b"surface",
    b"request outside the synthetic contract": b"policy",
    b"fixture screenshot did not match": b"pixels",
    b"missing complete native fixture document and pixels": b"deadline",
}
PREFIX = b"Servo HTTPS: contained synthetic fixture failed: "


def count_class(value):
    return "none" if value == 0 else "one" if value == 1 else "many"


class NativeEvidence:
    def __init__(self):
        self.phase = self.failure = b"unavailable"

    def record(self, line):
        if line.startswith(b"fixture-stage ") and line[14:] in PHASES:
            self.phase = line[14:]
        if line.startswith(PREFIX) and line[len(PREFIX):] in FAILURE_CATEGORIES:
            self.failure = FAILURE_CATEGORIES[line[len(PREFIX):]]

    def report(self, rc, markers, ancillary):
        receipt = count_class(len(ancillary))
        if len(ancillary) == 1 and ancillary[0] > 0xFFFFFFFF:
            receipt = "invalid"
        return (f"guest failure: native rc={rc} phase={self.phase.decode('ascii')} "
                f"cause={self.failure.decode('ascii')} ok={count_class(markers)} ancillary={receipt}")


# A second local TCP accept is not a second CONNECT or HTTP request. Record
# the first failing operation before TaskGroup nests exceptions from its legs.
class AdapterReceipt:
    def __init__(self):
        self.accepts = 0
        self.opened = False
        self.first = None

    def claim(self):
        self.accepts = min(2, self.accepts + 1)
        if self.accepts != 1:
            self.fail("admit", "duplicate")
            return False
        return True

    def fail(self, stage, kind):
        if self.first is None:
            self.first = (stage, kind)

    def valid(self):
        return self.accepts == 1 and self.first is None

    def report(self):
        stage, kind = self.first or ("none", "none")
        return f"guest failure: receipt accepts={count_class(self.accepts)} uds_open={int(self.opened)} first={stage} cause={kind}"


def io_kind(err):
    if isinstance(err, BrokenPipeError):
        return "brokenpipe"
    if isinstance(err, ConnectionResetError):
        return "reset"
    return "os" if isinstance(err, OSError) else "other"


def safe_guest_failure(line):
    if re.fullmatch(rb"guest failure: receipt accepts=(?:none|one|many) uds_open=[01] first=(?:none|admit|open|deadline|other|"
                    rb"(?:to_relay|to_browser)_(?:read|limit|write|drain|eof)) "
                    rb"cause=(?:none|duplicate|timeout|bounds|brokenpipe|reset|os|other)", line):
        return True
    if line in (b"guest failure: isolation", b"guest failure: adapter"):
        return True
    phase = b"|".join((*PHASES, b"unavailable"))
    cause = b"|".join(sorted({*FAILURE_CATEGORIES.values(), b"unavailable"}))
    return re.fullmatch(rb"guest failure: native rc=(?:zero|nonzero|timeout|output) phase=(?:"
                        + phase + rb") cause=(?:" + cause
                        + rb") ok=(?:none|one|many) ancillary=(?:none|one|many|invalid)", line) is not None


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
    # The image supplies a searchable sealed parent, the host only the exact socket.
    parent, endpoint = Path(UDS).parent.lstat(), Path(UDS).lstat()
    if (not stat.S_ISDIR(parent.st_mode) or stat.S_IMODE(parent.st_mode) != 0o555
            or not stat.S_ISSOCK(endpoint.st_mode) or stat.S_IMODE(endpoint.st_mode) != 0o666):
        raise RuntimeError("unexpected fixture endpoint")
    # UDP connect is route selection only: never send(2) or write even one byte.
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        try:
            probe.connect(("192.0.2.1", 9))
        except OSError as error:
            if error.errno != errno.ENETUNREACH:
                raise RuntimeError("unconfirmed absence of external route") from None
        else:
            raise RuntimeError("unexpected route outside the namespace")


async def copy_limited(reader, writer, failure=None):
    count = 0
    stage = "read"
    try:
        while part := await reader.read(8192):
            count += len(part)
            if count > MAX_BYTES:
                stage = "limit"
                raise RuntimeError("fixture stream exceeded limit")
            stage = "write"
            writer.write(part)
            stage = "drain"
            await writer.drain()
            stage = "read"
        stage = "eof"
        if writer.can_write_eof():
            writer.write_eof()
    except Exception as err:
        if failure is not None:
            failure(stage, "bounds" if stage == "limit" else io_kind(err))
        raise


async def serve_adapter(receipt, open_owned, reader, writer):
    upstream = None
    try:
        if not receipt.claim():
            return  # Denied: no second upstream even if bytes are waiting.
        async with asyncio.timeout(18):
            try:
                back, upstream = await open_owned()
                receipt.opened = True
            except Exception as err:
                receipt.fail("open", io_kind(err))
                raise
            async with asyncio.TaskGroup() as group:
                group.create_task(copy_limited(reader, upstream, lambda s, k: receipt.fail("to_relay_" + s, k)))
                group.create_task(copy_limited(back, writer, lambda s, k: receipt.fail("to_browser_" + s, k)))
    except TimeoutError:
        receipt.fail("deadline", "timeout")
    except Exception:
        receipt.fail("other", "other")  # First precise leaf, if any, is preserved.
    finally:
        writer.close()
        if upstream:
            upstream.close()


async def main():
    Path(os.environ["HOME"]).mkdir(mode=0o700)
    runtime = Path("/tmp/owned-xdg")
    runtime.mkdir(mode=0o700)
    receipt = AdapterReceipt()
    handlers = set()

    def open_owned():
        return asyncio.open_unix_connection(UDS, limit=16384)

    def schedule(reader, writer):
        work = asyncio.create_task(serve_adapter(receipt, open_owned, reader, writer))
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
        evidence = NativeEvidence()
        markers, ancillary = 0, []
        try:
            async with asyncio.timeout(24):
                total = 0
                while line := await process.stdout.readline():
                    total += len(line)
                    if total > 4096:
                        raise RuntimeError("unbounded guest output")
                    line = line.rstrip(b"\r\n")
                    evidence.record(line)
                    markers += line == OK
                    if match := re.fullmatch(rb"Servo HTTPS: ancillary cancelled=([0-9]{1,10})", line):
                        ancillary.append(int(match[1]))
                rc = await process.wait()
                server.close()
                if handlers:
                    await asyncio.gather(*handlers)
        except TimeoutError:
            print(evidence.report("timeout", markers, ancillary), flush=True)
            raise
        except (RuntimeError, ValueError):
            print(evidence.report("output", markers, ancillary), flush=True)
            raise
        finally:
            if process.returncode is None:
                with contextlib.suppress(ProcessLookupError):
                    process.kill()
                await process.wait()
        if rc != 0 or markers != 1 or len(ancillary) != 1 or ancillary[0] > 0xFFFFFFFF:
            print(evidence.report("nonzero" if rc else "zero", markers, ancillary), flush=True)
            raise RuntimeError("native fixture failed")
        if not receipt.valid():
            print(receipt.report(), flush=True)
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
