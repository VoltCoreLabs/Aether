"""Own child-process fixtures for the AE01 smoke diagnostics, not Servo tests."""
from contextlib import contextmanager
from pathlib import Path
import runpy
import sys
import unittest
from unittest.mock import patch

_smoke = runpy.run_path(str(Path(__file__).with_name("webview-smoke.py")))
spawn_host = _smoke["spawn_host"]
monitor_host = _smoke["monitor_host"]
read_handshake = _smoke["read_handshake"]


def child(source):
    return [sys.executable, "-B", "-c", source]


@contextmanager
def owned_host(command, *, timeout):
    with spawn_host(command) as host, monitor_host(host, timeout=timeout) as (stderr, deadline):
        yield host, stderr, deadline


class WebViewSmokeDiagnosticsTest(unittest.TestCase):
    def test_strict_success_and_communicate_with_a_busy_single_stderr_reader(self):
        command = child(
            "import sys; "
            "sys.stderr.buffer.write(b'ignored message\\n' * 32768); "
            "sys.stderr.buffer.flush(); "
            "sys.stdout.buffer.write(b'legacy notice\\nAE01\\nE'); "
            "sys.stdout.buffer.flush(); "
            "sys.stdin.buffer.read()"
        )
        with owned_host(command, timeout=5) as (host, stderr, deadline):
            read_handshake(host, stderr, deadline)
            self.assertEqual(host.stdout.read(1), b"E")
            stdout, captured = host.communicate(timeout=3)
            self.assertEqual(stdout, b"")
            self.assertIsNone(captured)
            self.assertEqual(host.returncode, 0)
            self.assertFalse(deadline.is_set())
            self.assertEqual(stderr.describe(wait=True), "unclassified")

    def test_early_exit_classifies_only_known_fragments_across_read_boundaries(self):
        command = child(
            "import sys; "
            "sys.stdout.buffer.write(b'surfman: Could not find the NVIDIA adapter private-stdout\\n'); "
            "sys.stderr.buffer.write(b'x' * 1017 + "
            "b'surface: RequiredExtensionUnavailable private-stderr\\n'); "
            "sys.exit(101)"
        )
        with owned_host(command, timeout=5) as (host, stderr, deadline):
            with self.assertRaises(RuntimeError) as error:
                read_handshake(host, stderr, deadline)
            report = str(error.exception)
            for detail in ("Missing handshake", "reason=stdout-eof", "exit=101",
                           "deadline_kill_requested=no", "stdout_wgl_notice=yes",
                           "software-surface-extension-unavailable"):
                self.assertIn(detail, report)
            self.assertNotIn("private-", report)

    def test_unknown_stderr_and_crlf_are_not_accepted_or_echoed(self):
        command = child(
            "import sys; sys.stdout.buffer.write(b'AE01\\r\\n'); "
            "sys.stderr.buffer.write(b'private-stderr\\n'); sys.exit(0)"
        )
        with owned_host(command, timeout=5) as (host, stderr, deadline):
            with self.assertRaises(RuntimeError) as error:
                read_handshake(host, stderr, deadline)
            report = str(error.exception)
            for detail in ("Missing handshake", "exit=0", "stdout_crlf_marker=yes",
                           "stderr=unclassified"):
                self.assertIn(detail, report)
            self.assertNotIn("private-stderr", report)

    def test_preamble_limit_reports_running_host_before_own_cleanup(self):
        command = child(
            "import sys; "
            "sys.stdout.buffer.write(b'verbose\\n' * 8 + b'AE01\\n'); "
            "sys.stdout.buffer.flush(); sys.stdin.buffer.read()"
        )
        with owned_host(command, timeout=5) as (host, stderr, deadline):
            with self.assertRaises(RuntimeError) as error:
                read_handshake(host, stderr, deadline)
            report = str(error.exception)
            for detail in ("Missing handshake", "reason=preamble-limit", "stdout_reads=8",
                           "exit=not-observed", "deadline_kill_requested=no"):
                self.assertIn(detail, report)
            self.assertIsNone(host.poll())
        self.assertIsNotNone(host.returncode)

    def test_packet_failure_does_not_wait_for_a_live_child_to_close_stderr(self):
        started = []

        def start_fixture(_command):
            command = child(
                "import sys; sys.stderr.buffer.write(b'private-stderr\\n'); "
                "sys.stderr.buffer.flush(); sys.stdout.buffer.write(b'AE01\\n?'); "
                "sys.stdout.buffer.flush(); sys.stdin.buffer.read()"
            )
            host = spawn_host(command)
            started.append(host)
            return host

        check = _smoke["check"]
        with patch.dict(check.__globals__, spawn_host=start_fixture):
            with self.assertRaises(RuntimeError) as error:
                check()
        report = str(error.exception)
        self.assertIn("Unexpected end of Servo stream (reason=invalid-tag", report)
        self.assertIn("exit=not-observed", report)
        self.assertIn("deadline_kill_requested=no", report)
        self.assertNotIn("private-stderr", report)
        self.assertIsNotNone(started[0].returncode)

    def test_watchdog_is_separate_from_cleanup(self):
        command = child("import sys; sys.stdin.buffer.read()")
        with owned_host(command, timeout=0.25) as (host, stderr, deadline):
            with self.assertRaises(RuntimeError) as error:
                read_handshake(host, stderr, deadline)
            self.assertIn("deadline_kill_requested=yes", str(error.exception))
            self.assertIsNotNone(host.poll())
        self.assertIsNotNone(host.returncode)


if __name__ == "__main__":
    unittest.main()
