"""Run from the repository root after building the fixture example."""
import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import struct
import subprocess
import sys
import threading
import time

binary = Path(os.environ.get(
    "AETHER_SMOKE_BINARY", "apps/engine-host/target/debug/examples/fixture"
))
if sys.platform == "win32":
    if not binary.suffix:
        binary = binary.with_suffix(".exe")


# The smoke process owns this child and its pipes. Read stderr continuously so
# it cannot block the host, but retain only fixed markers, never raw output.
STDERR_MARKERS = {
    b"start local page server:": "page-server-start-failed",
    b"surface: requiredextensionunavailable": "software-surface-extension-unavailable",
    b"surface: deviceopenfailed": "software-surface-device-open-failed",
    b"current surface:": "make-current-failed",
    b"panicked at": "panic",
}
STDERR_CHUNK_BYTES = 1024
STDERR_TAIL_BYTES = max(map(len, STDERR_MARKERS)) - 1
DIAGNOSTIC_WAIT = 0.25


class StderrSummary:
    def __init__(self, stream):
        self._lock = threading.Lock()
        self._seen = False
        self._markers = set()
        self._read_failed = False
        self._reader = threading.Thread(target=self._drain, args=(stream,), daemon=True)
        self._reader.start()

    def _drain(self, stream):
        tail = b""
        try:
            with stream:
                while chunk := stream.read1(STDERR_CHUNK_BYTES):
                    window = tail + chunk.lower()
                    with self._lock:
                        self._seen = True
                        self._markers.update(
                            marker for token, marker in STDERR_MARKERS.items() if token in window
                        )
                    tail = window[-STDERR_TAIL_BYTES:]
        except (OSError, ValueError):
            with self._lock:
                self._read_failed = True

    def finish(self):
        self._reader.join(DIAGNOSTIC_WAIT)

    def describe(self, *, wait):
        if wait:
            self.finish()
        with self._lock:
            markers = ",".join(sorted(self._markers))
            if not markers:
                markers = "unclassified" if self._seen else "none-seen"
            return markers + (",read-error" if self._read_failed else "")


def spawn_host(command):
    return subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE)


@contextmanager
def monitor_host(host, *, timeout=20):
    # The reader is the sole owner, including after communicate().
    stream, host.stderr = host.stderr, None
    stderr = StderrSummary(stream)
    deadline = threading.Event()

    def stop_at_deadline():
        if host.poll() is None:
            deadline.set()
            host.kill()

    watchdog = threading.Timer(timeout, stop_at_deadline)
    watchdog.start()
    try:
        yield stderr, deadline
    finally:
        watchdog.cancel()
        watchdog.join()
        if host.poll() is None:
            host.kill()
        host.wait()
        stderr.finish()


def host_failure(host, stderr, deadline, *, eof):
    status = host.poll()
    if status is None and eof:
        # EOF can precede the exit status briefly. Inspect it before cleanup
        # can terminate the child; only the existing watchdog may act here.
        try:
            status = host.wait(timeout=DIAGNOSTIC_WAIT)
        except subprocess.TimeoutExpired:
            pass
    return (
        f"exit={status if status is not None else 'not-observed'} "
        f"deadline_kill_requested={'yes' if deadline.is_set() else 'no'} "
        f"stderr={stderr.describe(wait=status is not None)}"
    )


def read_handshake(host, stderr, deadline):
    reads, wgl_notice, crlf_marker = 0, False, False
    reason = "preamble-limit"
    for _ in range(8):
        line = host.stdout.readline(1024)
        if line == b"AE01\n":
            return
        if not line:
            reason = "stdout-eof"
            break
        reads += 1
        wgl_notice |= line.startswith(b"surfman: Could not find the NVIDIA")
        crlf_marker |= line == b"AE01\r\n"
    details = host_failure(host, stderr, deadline, eof=reason == "stdout-eof")
    raise RuntimeError(
        f"Missing handshake (stage=ae01-handshake reason={reason} stdout_reads={reads} "
        f"stdout_wgl_notice={'yes' if wgl_notice else 'no'} "
        f"stdout_crlf_marker={'yes' if crlf_marker else 'no'}; {details})"
    )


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


def check_history_stream(host, address, packets, require_history):
    from urllib.parse import urlsplit

    origin = urlsplit(address)
    port = origin.port
    if (origin.scheme != "http" or port is None
            or origin.netloc != f"127.0.0.1:{port}"
            or origin.path != "/" or origin.query or origin.fragment):
        raise RuntimeError("--history-availability requires the owned loopback origin")

    prefix = b"AETHER_HISTORY="
    seen = []

    def record(value):
        if isinstance(value, bytes) and value.startswith(prefix):
            if not require_history:
                raise RuntimeError("Received a history marker in the legacy stream")
            seen.append(value[len(prefix):])

    def wait_events(*values):
        pending = set(values)
        for value in packets:
            record(value)
            if isinstance(value, bytes):
                pending.discard(value)
                if not pending:
                    return
        raise RuntimeError(f"History stream ended before {pending!r}")

    def wait_page(url, flags):
        event = f"AETHER_URL={url}".encode()
        if require_history:
            wait_events(event, prefix + flags)
        else:
            wait_events(event)

    def send(frame):
        host.stdin.write(frame)
        host.stdin.flush()

    if require_history:
        wait_events(b"AETHER_LOAD=Complete", prefix + b"00")
    else:
        wait_events(b"AETHER_LOAD=Complete")
    about = address + "about"
    target = about.encode()
    send(b"N" + struct.pack("<I", len(target)) + target)
    wait_page(about, b"10")
    send(b"b" + bytes(12))
    wait_page(address, b"01")
    send(b"f" + bytes(12))
    wait_page(about, b"10")
    if require_history:
        send(b"h" + bytes(12))
        wait_events(prefix + b"?")
        send(b"s" + bytes(12))
        wait_events(prefix + b"10")

    host.stdin.close()
    host.stdin = None
    for value in packets:
        record(value)
    host.communicate(timeout=5)
    if host.returncode != 0:
        raise RuntimeError(f"Shutdown failed: {host.returncode}")
    if require_history:
        expected = [b"00", b"10", b"01", b"10", b"?", b"10"]
        if seen != expected:
            raise RuntimeError(f"Unexpected history snapshots: {seen!r}")
        print("Opt-in history: 00 → 10 → 01 → 10 → ? → 10; clean EOF")
    else:
        print("Legacy stream: no history markers; clean EOF")


def check(edit_keys=False, error_history=False, *, request_history=False, require_history=None):
    command = [binary, "--stream"]
    if request_history:
        command.append("--history-availability")
    with spawn_host(command) as host:
        def packet():
            while True:
                tag = host.stdout.read(1)
                if not tag and require_history is not None:
                    return
                if tag not in (b"E", b"F"):
                    details = host_failure(host, stderr, deadline, eof=not tag)
                    reason = "invalid-tag" if tag else "stdout-eof"
                    raise RuntimeError(f"Unexpected end of Servo stream (reason={reason}; {details})")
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

        with monitor_host(host) as (stderr, deadline):
            read_handshake(host, stderr, deadline)
            address = wait_for(b"AETHER_URL=").decode().split("=", 1)[1]
            if require_history is not None:
                check_history_stream(host, address, packets, require_history)
                return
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



if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--edit-keys", action="store_true", help="check caret movement and Delete in the fixture")
    parser.add_argument("--error-history", action="store_true",
                        help="check the built-in 404 page and back/forward in engine-host")
    parser.add_argument("--history-availability", action="store_true",
                        help="compare legacy and opted-in engine-host history events locally")
    args = parser.parse_args()
    if args.edit_keys and binary.name not in ("fixture", "fixture.exe"):
        parser.error("--edit-keys requires the fixture example")
    if args.error_history and not binary.name.startswith("aether-engine-host"):
        parser.error("--error-history requires the engine-host binary")
    if args.history_availability:
        if not binary.name.startswith("aether-engine-host"):
            parser.error("--history-availability requires the engine-host binary")
        if args.edit_keys or args.error_history:
            parser.error("--history-availability is a separate smoke mode")
        check(require_history=False)
        check(request_history=True, require_history=True)
    else:
        check(edit_keys=args.edit_keys, error_history=args.error_history)
