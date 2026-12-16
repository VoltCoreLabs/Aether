"""Check bounded, normal GPUI/Servo shutdown in two existing smoke modes."""
import argparse
import os
import shlex
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from frame_trace_summary import summarize

MODES = (
    ("--close-after-frame", b"Aether: live Servo frame displayed; app close requested"),
    ("--disconnect-after-frame", b"Aether: disconnected Servo view retired"),
)
FATAL_DIAGNOSTICS = (
    b"panicked at", b"segmentation fault", b"double free",
    b"memory corruption", b"corrupted size",
)
LOG_LIMIT = 128 * 1024


def birth_ticks(pid, proc=Path("/proc")):
    """Linux /proc/PID/stat field 22; the command can itself contain ') '."""
    try:
        raw = (proc / str(pid) / "stat").read_bytes()
    except (FileNotFoundError, ProcessLookupError):
        return None
    _, separator, fields = raw.rpartition(b") ")
    columns = fields.split()
    if not separator or len(columns) < 20:
        raise ValueError(f"Malformed process identity for PID {pid}")
    return int(columns[19])


def record_and_exec(marker, engine, args):
    if args != ["--stream"]:
        raise ValueError("The desktop lifecycle check expects Servo --stream")
    pid = os.getpid()
    # Record the current identity once, then replace this process in place.
    # No extra process keeps any end of the actual Servo pipes open.
    ticks = birth_ticks(pid)
    if ticks is None:
        raise RuntimeError("Could not record the starting Servo process")
    with marker.open("x", encoding="ascii") as output:
        output.write(f"{pid} {ticks}\n")
    os.execv(engine, [engine, *args])
    return 125


def read_engine(marker):
    pid, ticks = map(int, marker.read_text(encoding="ascii").split())
    if pid <= 0 or ticks < 0:
        raise ValueError("Invalid recorded Servo process identity")
    return pid, ticks


def check_engine_exit(pid, ticks, timeout=3.0):
    deadline = time.monotonic() + timeout
    while birth_ticks(pid) == ticks:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise RuntimeError(f"Servo PID {pid} is still present after the window exited")
        time.sleep(min(0.025, remaining))


def check_toolbar(code, stdout, stderr, marker):
    stdout.seek(0)
    stderr.seek(0)
    out, err = stdout.read(LOG_LIMIT + 1), stderr.read(LOG_LIMIT + 1)
    if len(out) > LOG_LIMIT or len(err) > LOG_LIMIT:
        raise RuntimeError("Unexpectedly verbose smoke check; stopping")
    diagnostics = err.lower()
    if any(phrase in diagnostics for phrase in FATAL_DIAGNOSTICS):
        raise RuntimeError("Fatal diagnostic from the GPUI/Servo smoke; stopping")
    if code != 0 or marker not in out.splitlines():
        raise RuntimeError(f"Toolbar smoke did not report success (exit={code})")
    return err


def run_once(toolbar, engine, target, flag, expected, *, with_frame_trace=False):
    with tempfile.TemporaryDirectory(prefix="desktop-lifecycle-", dir=target) as path:
        root = Path(path)
        marker = root / "engine"
        wrapper = root / "engine-record"
        launch = shlex.join([
            sys.executable, "-B", str(Path(__file__).resolve()), "--record-and-exec",
            str(marker), str(engine),
        ])
        wrapper.write_text(f'#!/bin/sh\nexec {launch} "$@"\n', encoding="utf-8")
        wrapper.chmod(0o700)
        env = os.environ.copy()
        env["AETHER_ENGINE_HOST"] = str(wrapper)
        if with_frame_trace:
            env["AETHER_FRAME_TRACE"] = "1"
        else:
            env.pop("AETHER_FRAME_TRACE", None)
        with tempfile.TemporaryFile(dir=root) as stdout, tempfile.TemporaryFile(dir=root) as stderr:
            # The toolbar smoke itself has a 10 s deadline. If it hangs,
            # report our own process, do not signal it or any other process.
            app = subprocess.Popen([toolbar, flag], env=env, stdout=stdout, stderr=stderr)
            try:
                code = app.wait(timeout=15)
            except subprocess.TimeoutExpired as error:
                raise RuntimeError(f"Toolbar smoke timed out (PID {app.pid}); no signal sent") from error
            trace_log = check_toolbar(code, stdout, stderr, expected)
        check_engine_exit(*read_engine(marker))
        return summarize(trace_log) if with_frame_trace else None


def executable(value):
    binary = Path(value).resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise argparse.ArgumentTypeError(f"Not an executable file: {value}")
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--toolbar", type=executable, required=True, help="built toolbar_smoke")
    parser.add_argument("--engine", type=executable, required=True, help="built aether-engine-host")
    parser.add_argument("--cycles", type=int, choices=range(1, 4), default=1)
    parser.add_argument("--frame-trace-summary", action="store_true",
                        help="report GPUI next-frame callback timings for each smoke process")
    args = parser.parse_args()
    if not sys.platform.startswith("linux") or not Path("/proc/self/stat").is_file():
        parser.exit(1, "desktop_lifecycle requires Linux /proc\n")
    target = Path(__file__).resolve().parents[2] / "target"
    target.mkdir(exist_ok=True)
    for cycle in range(1, args.cycles + 1):
        for flag, expected in MODES:
            try:
                trace = run_once(args.toolbar, args.engine, target, flag, expected,
                                 with_frame_trace=args.frame_trace_summary)
            except (OSError, RuntimeError, ValueError) as error:
                parser.exit(1, f"cycle {cycle}: {flag}: {error}\n")
            print(f"cycle {cycle}: {flag}: GPUI exited, own Servo process gone", flush=True)
            if trace is not None:
                print(f"cycle {cycle}: {flag}: {trace.format()}", flush=True)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--record-and-exec"]:
        sys.exit(record_and_exec(Path(sys.argv[2]), sys.argv[3], sys.argv[4:]))
    main()
