import io
import queue
import struct
import unittest
from unittest.mock import Mock, patch

from host_startup import collect, run_once, summarize

LOCAL = b"AETHER_URL=http://127.0.0.1:12345/"
TITLE = b"AETHER_TITLE=Aether"
COMPLETE = b"AETHER_LOAD=Complete"
BGRA = bytes((247, 243, 243, 255))


def packet(tag, payload):
    return struct.pack("<cI", tag, len(payload)) + payload


def frame(pixel=BGRA, width=320, height=180):
    return packet(b"F", struct.pack("<II", width, height) + pixel * (width * height))


def stream(*items):
    return io.BytesIO(b"software renderer info\nAE01\n" + b"".join(items))


def event(payload):
    return packet(b"E", payload)


class StartupTest(unittest.TestCase):
    def measure(self, source):
        now = iter((1_000_000, 2_000_000, 3_000_000)).__next__
        return collect(source, 0, now)

    def test_waits_for_real_page_even_if_first_frame_is_blank(self):
        actual = self.measure(stream(
            frame(bytes((255, 255, 255, 255))),
            event(LOCAL), event(TITLE), event(COMPLETE), frame(),
        ))
        self.assertEqual(actual, {"ae01_ms": 1, "first_frame_ms": 2, "page_ready_ms": 3})

    def test_first_frame_may_be_the_ready_page(self):
        actual = self.measure(stream(event(LOCAL), event(TITLE), event(COMPLETE), frame()))
        self.assertEqual(actual, {"ae01_ms": 1, "first_frame_ms": 2, "page_ready_ms": 3})

    def test_page_requires_loopback_title_load_and_visible_content(self):
        cases = [
            (event(TITLE), event(COMPLETE), frame()),
            (event(LOCAL), event(b"AETHER_TITLE=Different"), event(COMPLETE), frame()),
            (event(LOCAL), event(TITLE), frame()),
            (event(LOCAL), event(TITLE), event(COMPLETE), frame(bytes(4))),
            (event(b"AETHER_URL=http://127.0.0.1:70000/"), event(TITLE), event(COMPLETE), frame()),
        ]
        for items in cases:
            with self.subTest(events=len(items)), self.assertRaises(ValueError):
                self.measure(stream(*items))

    def test_rejects_bad_packets_without_echoing_content(self):
        for source in (
            io.BytesIO(b"x" * 8192),
            stream(frame(width=160, height=90)),
            stream(frame(width=180, height=320)),
            stream(frame()[:-1]),
            stream(struct.pack("<cI", b"E", 4097)),
            stream(event(b"AETHER_ERROR=private-test-marker")),
        ):
            with self.assertRaises(ValueError) as caught:
                self.measure(source)
            self.assertNotIn("private-test-marker", str(caught.exception))

    def test_success_waits_for_clean_eof_without_terminating_host(self):
        host = Mock(stdout=stream(event(LOCAL), event(TITLE), event(COMPLETE), frame()))
        host.wait.return_value = host.poll.return_value = 0
        with patch("host_startup.subprocess.Popen", return_value=host):
            timings = run_once("synthetic-host", "empty-fixture")
        self.assertIn("page_ready_ms", timings)
        host.stdin.close.assert_called()
        host.wait.assert_called_once_with(timeout=10)
        host.kill.assert_not_called()

    def test_timeout_and_bad_stream_reap_only_the_owned_child(self):
        for timeout in (False, True):
            with self.subTest(timeout=timeout):
                host = Mock(stdout=io.BytesIO(b""), stdin=io.BytesIO())
                host.poll.return_value = None
                with patch("host_startup.subprocess.Popen", return_value=host), self.assertRaises(ValueError) as caught:
                    if timeout:
                        with patch("host_startup.queue.Queue.get", side_effect=queue.Empty):
                            run_once("synthetic-host", "empty-fixture")
                    else:
                        run_once("synthetic-host", "empty-fixture")
                self.assertIn("Timed out" if timeout else "Missing AE01", str(caught.exception))
                host.kill.assert_called_once()
                host.wait.assert_called_once_with(timeout=3)
                self.assertTrue(host.stdout.closed)
                self.assertTrue(host.stdin.closed)

    def test_keeps_first_measurement_out_of_repeated_percentiles(self):
        first = {"ae01_ms": 2000, "first_frame_ms": 3000, "page_ready_ms": 4000}
        repeated = [
            {"ae01_ms": n, "first_frame_ms": n + 100, "page_ready_ms": n + 200}
            for n in range(100, 0, -1)
        ]
        result = summarize([first, *repeated])
        self.assertEqual(result["first_process"], first)
        self.assertEqual(result["repeated_processes"]["runs"], 100)
        self.assertEqual(result["repeated_processes"]["page_ready_ms"],
                         {"p50": 250, "p95": 295, "p99": 299})
        self.assertIsNone(summarize([first])["repeated_processes"])


if __name__ == "__main__":
    unittest.main()
