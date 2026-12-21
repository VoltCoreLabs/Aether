from contextlib import redirect_stderr
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

import stock_ae02_preview_proof as stock_proof
from stock_ae02_preview_proof import (
    PHASES, Receipt, close_owned_after_failure, failure_cleanup_reaped, parse_wheel_receipt,
    readiness_phase, scratch_directory, wgc_client_placement, x11_b_crop,
)


def receipt(phase, a_sequence=4, pid=42):
    line = f"stock-ae02-v1 {pid} 7 {phase} 960 640 20 100 {a_sequence} 360 100 2 f3f3f7\n"
    return line.encode("ascii")


class StockPreviewProofTest(unittest.TestCase):
    def test_receipt_fails_for_wrong_owner_phase_or_nonstock_geometry(self):
        before = receipt(PHASES[0])
        rec = Receipt.parse(before, 42, PHASES[0])
        self.assertEqual(rec.panes, ((20, 100), (360, 100)))
        for raw, pid, phase in (
            (before, 41, PHASES[0]),
            (before, 42, PHASES[1]),
            (before.replace(b"960 640", b"736 320"), 42, PHASES[0]),
            (before.replace(b"360 100", b"330 100"), 42, PHASES[0]),
            (before.replace(b" 7 ", b" 0 "), 42, PHASES[0]),
            (before + b"x", 42, PHASES[0]),
        ):
            with self.subTest(raw=raw, phase=phase):
                with self.assertRaises(RuntimeError):
                    Receipt.parse(raw, pid, phase)

    def test_after_must_keep_the_owner_geometry_and_advance_a(self):
        before = Receipt.parse(receipt(PHASES[0]), 42, PHASES[0])
        same_sequence = Receipt.parse(receipt(PHASES[1]), 42, PHASES[1])
        new_frame = receipt(PHASES[1], a_sequence=5)
        self.assertFalse(same_sequence.follows(before))
        self.assertTrue(Receipt.parse(new_frame, 42, PHASES[1]).follows(before))
        self.assertFalse(Receipt.parse(new_frame.replace(b" 7 ", b" 8 "), 42, PHASES[1]).follows(before))
        self.assertFalse(Receipt.parse(new_frame.replace(b"360 100", b"365 100"), 42, PHASES[1]).follows(before))

    def test_wheel_receipt_distinguishes_skipped_from_owned_fresh_a_frame(self):
        before = Receipt.parse(receipt(PHASES[0]), 42, PHASES[0])
        prefix = b"stock-ae02-wheel-v1 42 7 "
        self.assertEqual(parse_wheel_receipt(prefix + b"not_needed\n", 42, before),
                         {"status": "not_needed"})
        self.assertEqual(parse_wheel_receipt(prefix + b"sent_and_observed 3 4\n", 42, before), {
            "status": "sent_and_observed",
            "a_sequence_before_wheel": 3,
            "a_sequence_observed": 4,
            "b_installed_image_hash_unchanged": True,
        })
        for bad in (
            b"stock-ae02-wheel-v1 41 7 sent_and_observed 3 4\n",
            b"stock-ae02-wheel-v1 42 8 sent_and_observed 3 4\n",
            prefix + b"sent_and_observed 4 4\n",
            prefix + b"sent_and_observed 3 5\n",
            prefix + b"sent_and_observed 0 4\n",
            prefix + b"not_needed 3 4\n",
            prefix + b"sent\n",
        ):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                parse_wheel_receipt(bad, 42, before)

    def test_readiness_reports_only_existing_allowlisted_phases(self):
        with tempfile.TemporaryDirectory() as directory:
            proof = Path(directory)
            (proof / "phase-other").touch()
            self.assertEqual(readiness_phase(proof), "not-observed")
            for phase in ("pair", "focus", "scrolled"):
                (proof / ("phase-" + phase)).touch()
                self.assertEqual(readiness_phase(proof), phase)

    def test_failure_requests_graceful_close_then_falls_back_only_on_timeout(self):
        for timeout in (False, True):
            with self.subTest(timeout=timeout), tempfile.TemporaryDirectory() as directory:
                proof = Path(directory)
                child = Mock()
                child.poll.return_value = None

                def wait(timeout):
                    self.assertTrue((proof / "stop.request").is_dir())
                    if timeout == 5 and should_fall_back:
                        raise subprocess.TimeoutExpired("own child", timeout)

                should_fall_back = timeout
                child.wait.side_effect = wait
                close_owned_after_failure(child, proof)
                expected = [5, 3] if timeout else [5]
                self.assertEqual([c.kwargs["timeout"] for c in child.wait.call_args_list], expected)
                self.assertEqual(child.kill.call_count, int(timeout))

    def test_failure_reap_requires_the_exact_owned_cleanup_marker(self):
        with tempfile.TemporaryDirectory() as directory:
            report = Path(directory) / "owned.log"
            marker = b"Aether stock AE02 failure cleanup Reaped pid=42 session=7\n"
            self.assertFalse(failure_cleanup_reaped(report, 42))
            for contents in (b"Aether stock AE02 Reaped pid=42 session=7\n", marker * 2,
                             marker.replace(b"pid=42", b"pid=41")):
                report.write_bytes(contents)
                self.assertFalse(failure_cleanup_reaped(report, 42))
            report.write_bytes(b"some proof warning\n" + marker)
            self.assertTrue(failure_cleanup_reaped(report, 42))

    def test_producer_failure_reports_first_exact_owned_reason_without_raw_text(self):
        with tempfile.TemporaryDirectory() as directory:
            report = Path(directory) / "owned.log"
            child = Mock()
            child.poll.return_value = 1
            wheel = b"Owned stock AE02 capture: GPUI wheel was not queued for A"
            peer = b"Owned stock AE02 capture: stock AE02 wheel in A changed B's installed pixels"
            private = b"private fixture path and URL: C:/example/private http://example.invalid/"
            report.write_bytes(private + b"\n" + b"prefix " + peer + b"\n" + peer + b" suffix\n"
                               + wheel + b"\r\n" + peer + b"\n")
            log = io.StringIO()
            with redirect_stderr(log):
                stock_proof.report_producer_failure(child, report)
            self.assertEqual(log.getvalue(), "Aether stock AE02 producer failure: status=wheel-not-queued\n")

    def test_producer_failure_never_reads_live_or_reports_partial_oversized_log(self):
        with tempfile.TemporaryDirectory() as directory:
            report = Path(directory) / "owned.log"
            child = Mock()
            child.poll.return_value = None
            log = io.StringIO()
            with patch.object(stock_proof, "bounded_file") as read, redirect_stderr(log):
                stock_proof.report_producer_failure(child, report)
            read.assert_not_called()
            self.assertEqual(log.getvalue(), "")

            child.poll.return_value = 1
            reason = b"Owned stock AE02 capture: GPUI wheel was not queued for A"
            for raw in (reason, reason + b"\n" + b"!" * 131072):
                with self.subTest(length=len(raw)):
                    report.write_bytes(raw)
                    log = io.StringIO()
                    with redirect_stderr(log):
                        stock_proof.report_producer_failure(child, report)
                    self.assertEqual(log.getvalue(), "Aether stock AE02 producer failure: status=unknown\n")

    def test_scratch_cleanup_cannot_replace_first_failure(self):
        initial = RuntimeError("stock before readiness")
        with tempfile.TemporaryDirectory() as directory:
            scratch = Mock(name="owned scratch", **{"cleanup.side_effect": PermissionError(13, "cleanup")})
            scratch.name = directory
            with patch("stock_ae02_preview_proof.tempfile.TemporaryDirectory", return_value=scratch):
                log = io.StringIO()
                with redirect_stderr(log), self.assertRaises(RuntimeError) as caught:
                    with scratch_directory(Path(directory)):
                        raise initial
                self.assertIs(caught.exception, initial)
                self.assertIn("secondary cleanup: observer=proof-scratch", log.getvalue())
                self.assertNotIn(directory, log.getvalue())

    def test_stock_wgc_uses_physical_origin_and_rejects_bad_geometry(self):
        frame = (-920, 100, 48, 764)
        client = (0, 0, 960, 640)
        origin = (-916, 112)
        viewport = (960, 640)
        self.assertEqual(wgc_client_placement(frame, client, origin, 96, viewport),
                         (frame, (968, 664, 4, 12)))

        for bad in (
            (frame, client, origin, 120, viewport),
            (frame, client, origin, 96, (959, 640)),
            (frame, client, (-921, 112), 96, viewport),
            (frame, client, (-911, 112), 96, viewport),
            (frame, client, (-916, 125), 96, viewport),
            ((-920, 100, 80, 764), client, origin, 96, viewport),
            ((-920, 100, 48, 739), client, origin, 96, viewport),
        ):
            with self.subTest(bad=bad), self.assertRaises(RuntimeError):
                wgc_client_placement(*bad)

        # A move alone changes the captured geometry pin, even though its
        # crop offset and extent would still be arithmetically possible.
        shifted = wgc_client_placement((-910, 100, 58, 764), client, (-906, 112), 96, viewport)
        self.assertNotEqual(shifted, wgc_client_placement(frame, client, origin, 96, viewport))

    def test_sample_actual_a_state_and_keep_b_crop_raw(self):
        width, height = 960, 640
        pixels = bytearray(bytes((243, 243, 247)) * (width * height))
        first = Receipt.parse(receipt(PHASES[0]), 42, PHASES[0])
        last = Receipt.parse(receipt(PHASES[1], a_sequence=5), 42, PHASES[1])

        def paint(x, y, rgb):
            i = (y * width + x) * 3
            pixels[i:i + 3] = bytes(rgb)

        self.assertIsNone(x11_b_crop(width, height, pixels, first, PHASES[0]))
        for i in range(200):
            paint(396 + i, 128, (255, 255, 255))
        for i in range(8):
            paint(398 + i, 130, (37, 36, 44))
        for i in range(40):
            paint(60 + i, 220, (105, 74, 176))
        b = x11_b_crop(width, height, pixels, first, PHASES[0])
        self.assertEqual(len(b), 304 * 164 * 3)
        self.assertIsNone(x11_b_crop(width, height, pixels, last, PHASES[1]))
        for i in range(24):
            paint(56 + i, 128, (232, 225, 250))
        self.assertEqual(x11_b_crop(width, height, pixels, last, PHASES[1]), b)
        paint(460, 180, (243, 243, 246))
        self.assertNotEqual(x11_b_crop(width, height, pixels, last, PHASES[1]), b)


if __name__ == "__main__":
    unittest.main()
