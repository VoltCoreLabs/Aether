import io
import queue
import subprocess
import struct
import unittest
from unittest.mock import Mock, patch

from host_resize_evidence import SIZES, check_frames, layout_rows, run_probe

CANVAS = bytes((247, 243, 243, 255))
WHITE = bytes((255, 255, 255, 255))


def event(payload):
    return struct.pack("<cI", b"E", len(payload)) + payload


def frame(width, height, margin=None, painted_width=None):
    if margin is None:
        margin = {240: 16, 320: 16, 768: 104}[width]
    painted_width = width if painted_width is None else painted_width
    row = (
        CANVAS * margin
        + WHITE * (painted_width - 2 * margin)
        + CANVAS * (margin + width - painted_width)
    )
    return struct.pack("<cIII", b"F", 8 + width * height * 4, width, height) + row * height


def ready():
    return b"software renderer\nAE01\n" + b"".join(map(event, (
        b"AETHER_URL=http://127.0.0.1:8000/",
        b"AETHER_TITLE=Aether",
        b"AETHER_LOAD=Complete",
    )))


def good_sequence():
    return ready() + b"".join(frame(*size) for size in SIZES)


class HostResizeEvidenceTest(unittest.TestCase):
    def test_exact_sizes_and_responsive_layout_in_order(self):
        rows = []
        check_frames(io.BytesIO(good_sequence()), rows.append)
        self.assertEqual([(row["width"], row["height"]) for row in rows], list(SIZES))
        self.assertTrue(all(row["matching_rows"] >= 3 for row in rows))

    def test_stretched_old_layout_fails_at_all_three_transitions(self):
        for (old_width, _), (width, height) in zip(SIZES, SIZES[1:]):
            old_margin = {240: 16, 320: 16, 768: 104}[old_width]
            stretched = round(old_margin * width / old_width)
            with self.subTest(width=width, old=old_width):
                self.assertEqual(layout_rows(frame(width, height, margin=stretched)[13:], width, height), 0)

    def test_same_size_stale_layout_and_padding_do_not_get_counted(self):
        rows = []
        payload = (
            ready()
            + frame(320, 180)
            + frame(768, 360, margin=38)
            + frame(768, 360, margin=16, painted_width=320)
            + frame(768, 360)
            + frame(240, 300) + frame(320, 180)
        )
        check_frames(io.BytesIO(payload), rows.append)
        self.assertEqual([row["skipped_frames"] for row in rows], [0, 2, 0, 0])

    def test_title_and_completion_are_required(self):
        for missing in (b"AETHER_TITLE=Aether", b"AETHER_LOAD=Complete"):
            payload = good_sequence().replace(missing, b"X" * len(missing))
            with self.subTest(missing=missing), self.assertRaises(ValueError):
                check_frames(io.BytesIO(payload), self.fail)

    def test_rejects_bad_frame_lengths_and_partial_output(self):
        for payload in (
            b"x" * 8192,
            ready() + frame(320, 180)[:-1],
            ready() + struct.pack("<cIII", b"F", 12, 320, 180) + WHITE,
        ):
            with self.assertRaises(ValueError):
                check_frames(io.BytesIO(payload), self.fail)

    def test_orders_resize_commands_and_waits_for_clean_owned_exit(self):
        host = Mock(stdout=io.BytesIO(good_sequence()), stdin=Mock())
        host.poll.return_value = host.wait.return_value = 0
        with patch("host_resize_evidence.subprocess.Popen", return_value=host):
            rows = run_probe("synthetic-exe", "empty-fixture")
        self.assertEqual(len(rows), 4)
        self.assertEqual([args[0] for args, _ in host.stdin.write.call_args_list], [
            struct.pack("<cIIf", b"R", w, h, 1.0) for w, h in SIZES[1:]
        ])
        host.stdin.close.assert_called()
        host.wait.assert_called_once_with(timeout=10)
        host.kill.assert_not_called()

    def test_stage_timeout_is_bounded_and_reaps_only_owned_process(self):
        host = Mock(stdout=io.BytesIO(b""), stdin=io.BytesIO())
        host.poll.return_value = None
        with (
            patch("host_resize_evidence.subprocess.Popen", return_value=host),
            patch("host_resize_evidence.queue.Queue.get", side_effect=queue.Empty) as receive,
            self.assertRaisesRegex(ValueError, r"Timed out waiting for layout at 320x180"),
        ):
            run_probe("synthetic-exe", "empty-fixture")
        receive.assert_called_once_with(timeout=20)
        host.kill.assert_called_once()
        host.wait.assert_called_once_with(timeout=3)
        self.assertTrue(host.stdout.closed)
        self.assertTrue(host.stdin.closed)

    def test_subsequent_layout_timeout_waits_only_ten_seconds(self):
        host = Mock(stdout=io.BytesIO(b""), stdin=Mock())
        host.poll.return_value = None
        first = {"width": 320, "height": 180, "matching_rows": 15, "skipped_frames": 0}
        with (
            patch("host_resize_evidence.subprocess.Popen", return_value=host),
            patch("host_resize_evidence.queue.Queue.get", side_effect=[first, queue.Empty]) as receive,
            self.assertRaisesRegex(ValueError, r"Timed out waiting for layout at 768x360"),
        ):
            run_probe("synthetic-exe", "empty-fixture")
        self.assertEqual([kw["timeout"] for _, kw in receive.call_args_list], [20, 10])
        host.stdin.write.assert_called_once_with(struct.pack("<cIIf", b"R", 768, 360, 1.0))
        host.kill.assert_called_once()
        host.wait.assert_called_once_with(timeout=3)

    def test_perfect_layout_is_not_success_when_eof_does_not_stop_host(self):
        host = Mock(stdout=io.BytesIO(good_sequence()), stdin=Mock())
        host.poll.return_value = None
        host.wait.side_effect = [subprocess.TimeoutExpired("synthetic-exe", 10), 0]
        with (
            patch("host_resize_evidence.subprocess.Popen", return_value=host),
            self.assertRaisesRegex(ValueError, "did not exit after stdin EOF"),
        ):
            run_probe("synthetic-exe", "empty-fixture")
        self.assertEqual([kw["timeout"] for _, kw in host.wait.call_args_list], [10, 3])
        host.kill.assert_called_once()


if __name__ == "__main__":
    unittest.main()
