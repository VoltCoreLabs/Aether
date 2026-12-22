"""Controller for one synthetic Linux container. No DNS, public URL or public mode."""
import asyncio
from email import policy
from email.parser import BytesHeaderParser
import hashlib
import json
import os
from pathlib import Path
import re
import ssl
import stat
import subprocess
import sys
import tempfile

from inner import UDS, copy_limited, count_class, safe_guest_failure
from local_https import _certificate_chain

NAME = "aether-fixture.invalid"
CONNECT = (f"CONNECT {NAME}:443 HTTP/1.1\r\nHost: {NAME}:443\r\n\r\n").encode()
BODY = (
    b"<!doctype html><meta charset=utf-8><title>Aether Contained HTTPS</title>"
    b"<style>html,body{height:100%;margin:0}body{background:linear-gradient("
    b"90deg,#175b3d 0%,#175b3d 50%,#266890 50%,#266890 100%)}</style>"
    b"<body><main>Aether Contained HTTPS</main></body>"
)
RESPONSE = (
    b"HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n"
    b"Cache-Control: no-store\r\nConnection: close\r\n"
    b"Content-Security-Policy: default-src 'none'; script-src 'none'; "
    b"style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'\r\n"
    + f"Content-Length: {len(BODY)}\r\n\r\n".encode() + BODY
)
GUEST_OK = b"guest: uid_nonroot caps_zero nnp lo_only no_direct_route single_fixture_socket title_pixels"


def check_http(request):
    if len(request) > 8192 or not request.endswith(b"\r\n\r\n"):
        raise ValueError("fixture request bounds")
    first, headers = request.split(b"\r\n", 1)
    h = BytesHeaderParser(policy=policy.HTTP).parsebytes(headers)
    if first != b"GET / HTTP/1.1" or h.defects or h.get_all("Host") not in ([NAME], [NAME + ":443"]):
        raise ValueError("fixture method/path/host")
    if any(key in h for key in ("Cookie", "Authorization", "Proxy-Authorization",
                                "Origin", "Referer", "Transfer-Encoding", "Content-Length",
                                "Upgrade", "Range")):
        raise ValueError("unexpected sensitive or body-bearing fixture request")


class Fixture:
    def __init__(self):
        self.connects = self.gets = self.sni = 0
        self.failed = False
        self.active = set()
        self.page_ok = asyncio.Event()
        self.port = None

    def track(self, handler):
        async def run(reader, writer):
            try:
                async with asyncio.timeout(18):
                    await handler(reader, writer)
            except Exception:
                self.failed = True
            finally:
                writer.close()
        def start(reader, writer):
            task = asyncio.create_task(run(reader, writer))
            self.active.add(task)
            task.add_done_callback(self.active.discard)
        return start

    async def page(self, reader, writer):
        self.gets += 1
        if self.gets != 1:
            raise ValueError("extra fixture request")
        check_http(await reader.readuntil(b"\r\n\r\n"))
        writer.write(RESPONSE)
        await writer.drain()
        # Content-Length and Connection: close terminate this one exchange.
        # Do not claim exactly one request if additional bytes are received.
        if await reader.read(1):
            raise ValueError("unexpected second request bytes")
        self.page_ok.set()

    async def connect(self, reader, writer):
        self.connects += 1
        if self.connects != 1 or await reader.readuntil(b"\r\n\r\n") != CONNECT:
            raise ValueError("unexpected CONNECT")
        # No client-selected endpoint: the controller owns this already-bound listener.
        upstream_reader, upstream = await asyncio.open_connection("127.0.0.1", self.port, limit=16384)
        try:
            if upstream.get_extra_info("peername") != ("127.0.0.1", self.port):
                raise ValueError("wrong fixture peer")
            writer.write(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            await writer.drain()
            async with asyncio.TaskGroup() as group:
                group.create_task(copy_limited(reader, upstream))
                group.create_task(copy_limited(upstream_reader, writer))
        finally:
            upstream.close()

    def tls_name(self, _, name, __):
        self.sni += 1
        if name != NAME or self.sni != 1:
            self.failed = True
            return ssl.ALERT_DESCRIPTION_UNRECOGNIZED_NAME
        return None


def docker(env, *args, timeout=15):
    result = subprocess.run(["docker", *args], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=timeout)
    if result.returncode or len(result.stdout) > 65536:
        if args[0] == "start" and len(result.stdout) <= 4096:
            for marker in result.stdout.splitlines():
                if safe_guest_failure(marker):
                    print(marker.decode("ascii"), flush=True)
        raise RuntimeError("Docker control step failed: " + args[0])
    return result.stdout.strip()


def owned_socket_id(sock):
    # The controller creates this private directory and is the only writer there.
    parent, endpoint = sock.parent.lstat(), sock.lstat()
    if (not stat.S_ISDIR(parent.st_mode) or stat.S_IMODE(parent.st_mode) != 0o700
            or parent.st_uid != os.getuid() or not stat.S_ISSOCK(endpoint.st_mode)
            or endpoint.st_uid != os.getuid() or endpoint.st_nlink != 1):
        raise RuntimeError("invalid owned fixture socket")
    return endpoint.st_dev, endpoint.st_ino


def check_config(cfg, sock, ca, image_id):
    opts = cfg["HostConfig"]
    mounts = {(m["Destination"], m["Source"], m["Type"], m["RW"]) for m in cfg["Mounts"]}
    if not (cfg["Image"] == image_id and cfg["Config"]["User"] == "65534:65534"
            and opts["NetworkMode"] == "none" and opts["ReadonlyRootfs"]
            and not opts["Privileged"] and not opts.get("Devices") and not opts.get("CapAdd")
            and {x.upper() for x in opts["CapDrop"]} == {"ALL"}
            and "no-new-privileges" in opts["SecurityOpt"]
            and len(cfg["Mounts"]) == 2 and mounts == {(UDS, str(sock), "bind", False),
                           ("/fixture/ca.pem", str(ca), "bind", False)}):
        raise RuntimeError("container does not match fixture isolation contract")


async def qualify(tmp, image_id):
    fixture = Fixture()
    private = tmp / "private"
    private.mkdir(mode=0o700)
    ca, cert, key = _certificate_chain(private, contained_servo=True)
    public = tmp / "public-root.pem"
    public.write_bytes(ca.read_bytes())
    public.chmod(0o444)
    channel = tmp / "channel"
    channel.mkdir(mode=0o700)
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(cert, key)
    ctx.set_servername_callback(fixture.tls_name)
    env = {"HOME": str(tmp), "PATH": "/usr/bin:/bin"}
    cid = None
    async with await asyncio.start_server(fixture.track(fixture.page), "127.0.0.1", 0,
                                          ssl=ctx, ssl_handshake_timeout=3,
                                          ssl_shutdown_timeout=2, limit=8192) as origin:
        fixture.port = origin.sockets[0].getsockname()[1]
        sock = channel / "relay.sock"
        async with await asyncio.start_unix_server(fixture.track(fixture.connect),
                                                    str(sock), limit=1024) as relay:
            identity = owned_socket_id(sock)
            sock.chmod(0o666)  # Parent stays private; only the endpoint is shared.
            if owned_socket_id(sock) != identity:
                raise RuntimeError("replaced fixture socket")
            try:
                cid = docker(env, "create", "--pull=never", "--network=none", "--read-only",
                             "--cap-drop=ALL", "--security-opt=no-new-privileges", "--user=65534:65534",
                             "--pids-limit=384", "--memory=2g", "--cpus=2", "--ipc=private",
                             "--shm-size=96m", "--hostname=aether-fixture",
                             "--tmpfs=/tmp:rw,noexec,nosuid,nodev,size=192m,mode=1777",
                             f"--mount=type=bind,src={sock},dst={UDS},readonly",
                             f"--mount=type=bind,src={public},dst=/fixture/ca.pem,readonly",
                             image_id).decode()
                if not re.fullmatch(r"[a-f0-9]{64}", cid):
                    cid = None
                    raise RuntimeError("invalid owned container id")
                check_config(json.loads(docker(env, "inspect", cid))[0], sock, public, image_id)
                if owned_socket_id(sock) != identity:
                    raise RuntimeError("replaced fixture socket")
                result = await asyncio.to_thread(docker, env, "start", "-a", cid, timeout=32)
                if (docker(env, "inspect", "--format={{.State.ExitCode}}", cid) != b"0"
                        or result.splitlines().count(GUEST_OK) != 1):
                    raise RuntimeError("missing successful guest evidence")
                counts = [n for line in result.splitlines() if (n := re.fullmatch(rb"guest: ancillary_cancelled=([0-9]{1,10})", line))]
                if len(counts) != 1 or int(counts[0][1]) > 0xFFFFFFFF:
                    raise RuntimeError("missing bounded cancellation counter")
                await asyncio.wait_for(fixture.page_ok.wait(), timeout=3)
                relay.close()
                origin.close()
                if fixture.active:
                    await asyncio.wait_for(asyncio.gather(*fixture.active), timeout=3)
                if fixture.failed or (fixture.connects, fixture.sni, fixture.gets) != (1, 1, 1):
                    raise RuntimeError("synthetic transfer not proven")
                print(f"synthetic: ancillary_cancelled={int(counts[0][1])}")
            except Exception:
                # Attempts are not validated requests; this is a snapshot while
                # teardown is starting, never the successful fixture receipt.
                print(f"synthetic failure snapshot: CONNECT_attempts={count_class(fixture.connects)} "
                      f"SNI_calls={count_class(fixture.sni)} HTTP_attempts={count_class(fixture.gets)} "
                      f"page_receipt={int(fixture.page_ok.is_set())} handler_error={int(fixture.failed)}",
                      flush=True)
                raise
            finally:
                if cid is not None:
                    if docker(env, "rm", "-f", cid) != cid.encode():
                        raise RuntimeError("owned container removal unconfirmed")
                    print("synthetic: removal of owned guest confirmed", flush=True)


def main():
    if (len(sys.argv) != 3 or sys.platform != "linux" or os.getuid() == 0
            or os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_OS") != "Linux"
            or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"
            or os.environ.get("GITHUB_REPOSITORY", "").lower() != "voltcorelabs/aether"):
        raise SystemExit("Synthetic qualification requires its dedicated GitHub-hosted Linux job")
    image_id, expected_full_hash = sys.argv[1:]
    if not re.fullmatch(r"sha256:[a-f0-9]{64}", image_id) or not re.fullmatch(r"[a-f0-9]{64}", expected_full_hash):
        raise SystemExit("Invalid image or artifact digest")
    with Path(__file__).with_name("image.tar").open("rb") as artifact:
        if hashlib.file_digest(artifact, "sha256").hexdigest() != expected_full_hash:
            raise SystemExit("Image archive mismatch")
    with tempfile.TemporaryDirectory(prefix="aether-contained-") as directory:
        asyncio.run(qualify(Path(directory), image_id))
    print("synthetic isolation: owned guest removed; one CONNECT, one TLS SNI, one GET /; no Cookie/Auth; title+pixels matched")


if __name__ == "__main__":
    main()
