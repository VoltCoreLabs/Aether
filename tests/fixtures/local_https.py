"""Disposable, IPv4-loopback-only HTTPS for explicit local tests."""

import socket
import ssl
import subprocess
import threading
import time
from collections.abc import Iterator
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from dataclasses import dataclass
from pathlib import Path
from tempfile import TemporaryDirectory

_HOST = "127.0.0.1"
_HEADER_LIMIT = 8192
_CONNECTION_TIMEOUT = 1.5
_PAGE = (
    b"<!doctype html><meta charset=utf-8><title>Aether Local HTTPS</title>"
    b"<style>html,body{height:100%;margin:0}body{background:linear-gradient("
    b"90deg,#175b3d 0%,#175b3d 50%,#266890 50%,#266890 100%)}</style>"
    b"<body><main>Aether Local HTTPS</main></body>"
)
_CERT_CONFIG = """\
[req]
distinguished_name = subject
[subject]
[root]
basicConstraints = critical,CA:TRUE,pathlen:0
keyUsage = critical,keyCertSign,cRLSign
subjectKeyIdentifier = hash
[leaf]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = IP:127.0.0.1
subjectKeyIdentifier = hash
authorityKeyIdentifier = keyid,issuer
"""


@dataclass(frozen=True)
class LocalHttps:
    host: str
    port: int
    ca_pem: Path

    @property
    def url(self) -> str:
        return f"https://{self.host}:{self.port}/"


def _openssl(*args: str) -> None:
    result = subprocess.run(
        ["openssl", *args],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
        timeout=10,
        check=False,
    )
    if result.returncode:
        raise RuntimeError(f"OpenSSL could not create the local test chain: {result.stderr}")


def _certificate_chain(directory: Path, *, contained_servo: bool = False) -> tuple[Path, Path, Path]:
    config = directory / "cert.cnf"
    config_text = _CERT_CONFIG
    if contained_servo:
        config_text = config_text.replace("IP:127.0.0.1", "DNS:aether-fixture.invalid")
    config.write_text(config_text, encoding="ascii")
    ca_pem, ca_key = directory / "ca.pem", directory / "ca.key"
    leaf_pem, leaf_key, leaf_req = (
        directory / "leaf.pem",
        directory / "leaf.key",
        directory / "leaf.csr",
    )
    request = (
        "req", "-new", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
        "-nodes", "-sha256", "-config", str(config),
    )
    _openssl(
        *request, "-x509", "-extensions", "root", "-set_serial", "1", "-days", "1",
        "-subj", "/CN=Aether test root", "-keyout", str(ca_key), "-out", str(ca_pem),
    )
    _openssl(
        *request, "-subj", f"/CN={_HOST}", "-keyout", str(leaf_key), "-out", str(leaf_req),
    )
    _openssl(
        "x509", "-req", "-sha256", "-in", str(leaf_req), "-CA", str(ca_pem),
        "-CAkey", str(ca_key), "-set_serial", "2", "-days", "1", "-extfile",
        str(config), "-extensions", "leaf", "-out", str(leaf_pem),
    )
    ca_key.unlink()
    leaf_req.unlink()
    return ca_pem, leaf_pem, leaf_key


def _remaining(deadline: float) -> float:
    seconds = deadline - time.monotonic()
    if seconds <= 0:
        raise TimeoutError("local HTTPS connection deadline")
    return seconds


def _reply(stream: ssl.SSLSocket, deadline: float) -> None:
    request = bytearray()
    while b"\r\n\r\n" not in request and len(request) < _HEADER_LIMIT:
        stream.settimeout(_remaining(deadline))
        chunk = stream.recv(_HEADER_LIMIT - len(request))
        if not chunk:
            return
        request.extend(chunk)
    if b"\r\n\r\n" not in request:
        return
    if request.partition(b"\r\n")[0] in (b"GET / HTTP/1.1", b"GET / HTTP/1.0"):
        status, body = "200 OK", _PAGE
    else:
        status, body = "404 Not Found", b""
    header = (
        f"HTTP/1.1 {status}\r\n"
        f"Content-Type: text/html; charset=utf-8\r\nContent-Length: {len(body)}\r\n"
        "Connection: close\r\n\r\n"
    )
    stream.settimeout(_remaining(deadline))
    stream.sendall(header.encode("ascii") + body)


def _serve(listener: socket.socket, context: ssl.SSLContext, done: threading.Event) -> None:
    while not done.is_set():
        try:
            peer, _ = listener.accept()
        except TimeoutError:
            continue
        with peer:
            if done.is_set():
                return
            deadline = time.monotonic() + _CONNECTION_TIMEOUT
            try:
                peer.settimeout(_remaining(deadline))
                with context.wrap_socket(peer, server_side=True) as stream:
                    _reply(stream, deadline)
            except (ssl.SSLError, ConnectionError, TimeoutError):
                # Includes the expected rejection by a client lacking our CA.
                continue


@contextmanager
def local_https() -> Iterator[LocalHttps]:
    """Serve the fixed test page until exit; expose the public test CA only."""
    with TemporaryDirectory(prefix="aether-local-https-") as directory:
        ca_pem, leaf_pem, leaf_key = _certificate_chain(Path(directory))
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.minimum_version = ssl.TLSVersion.TLSv1_2
        context.load_cert_chain(leaf_pem, leaf_key)
        leaf_key.unlink()

        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
            listener.bind((_HOST, 0))
            listener.listen(4)
            listener.settimeout(0.1)
            done = threading.Event()
            with ThreadPoolExecutor(max_workers=1, thread_name_prefix="aether-https") as pool:
                worker = pool.submit(_serve, listener, context, done)
                try:
                    yield LocalHttps(_HOST, listener.getsockname()[1], ca_pem)
                finally:
                    done.set()
                    worker.result()
