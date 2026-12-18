import unittest

from frame_trace_summary import TraceError, summarize


def received(seq, dimensions=b"320x180", size=b"230400"):
    return b"WebContent received " + dimensions + b" frame (" + size + b" bytes) seq=" + str(seq).encode()


def callback(seq, delay):
    return (
        b"WebContent presented seq=" + str(seq).encode()
        + b" stage=gpui_next_frame receive_to_callback_us=" + str(delay).encode()
    )


def skipped(seq, reason):
    return b"WebContent skipped seq=" + str(seq).encode() + b" reason=" + reason


def digest(*lines):
    return summarize(b"\n".join(lines))


class FrameTraceSummaryTest(unittest.TestCase):
    def test_counts_only_current_callback_and_never_echoes_noise(self):
        report = digest(
            b"Unrelated message https://example.invalid/?access=private-not-for-report",
            received(1), skipped(1, b"superseded"),
            received(2), callback(2, 14),
            received(3), skipped(3, b"closed"),
            received(4), skipped(4, b"hidden"),
            received(5), skipped(5, b"retired"),
            received(6),
        )
        self.assertEqual((report.received, report.callbacks, report.skipped, report.unresolved), (6, 1, 4, 1))
        self.assertEqual(report.skips, (("closed", 1), ("hidden", 1), ("retired", 1), ("superseded", 1)))
        self.assertEqual((report.p50_us, report.p95_us, report.p99_us), (14, 14, 14))
        self.assertNotIn("private-not-for-report", report.format())

    def test_nearest_rank_for_completed_callbacks_only(self):
        entries = [event for seq in range(1, 101) for event in (received(seq), callback(seq, 101 - seq))]
        entries.extend((received(101), skipped(101, b"closed")))
        report = digest(*entries)
        self.assertEqual((report.p50_us, report.p95_us, report.p99_us), (50, 95, 99))
        self.assertEqual(report.callbacks, 100)
        self.assertEqual(
            report.format(),
            "GPUI next-frame callbacks: received=101 callbacks=100 skipped=1 "
            "skip_reasons=closed:1 unresolved=0; receive_to_callback "
            "p50_us=50 p95_us=95 p99_us=99",
        )

    def test_no_completed_callbacks_is_not_a_zero_duration(self):
        report = digest(received(1), skipped(1, b"retired"), received(2))
        self.assertIsNone(report.p50_us)
        self.assertIsNone(report.p95_us)
        self.assertIsNone(report.p99_us)
        self.assertTrue(report.format().endswith("p50_us=n/a p95_us=n/a p99_us=n/a"))
        self.assertEqual(report.unresolved, 1)

    def test_zero_microseconds_is_a_valid_completed_measurement(self):
        report = digest(received(1), callback(1, 0))
        self.assertEqual((report.p50_us, report.p95_us, report.p99_us), (0, 0, 0))

    def test_duplicate_or_concatenated_streams_are_not_counted(self):
        with self.assertRaisesRegex(TraceError, "duplicate frame receipt"):
            digest(received(1), callback(1, 1), received(1))
        with self.assertRaisesRegex(TraceError, "duplicate frame disposition"):
            digest(received(1), callback(1, 9), skipped(1, b"retired"))

    def test_future_or_missing_marker_fails_instead_of_inventing_a_result(self):
        with self.assertRaisesRegex(TraceError, "disposition without receipt"):
            digest(received(1), callback(2, 1))
        with self.assertRaisesRegex(TraceError, "sequence gap"):
            digest(received(2))
        with self.assertRaisesRegex(TraceError, "prior frame unresolved"):
            digest(received(1), received(2))

    def test_legacy_and_malformed_diagnostics_do_not_echo_the_record(self):
        for line in (
            b"WebContent presented",
            b"WebContent presented seq=1 stage=other receive_to_callback_us=100",
            b"WebContent skipped seq=1 reason=private-not-for-report",
            received(1, size=b"42"),
            received(1, dimensions=b"4097x1", size=b"16388"),
        ):
            with self.subTest(line=line):
                with self.assertRaises(TraceError) as error:
                    digest(line)
                self.assertIn("malformed", str(error.exception))
                self.assertNotIn("private-not-for-report", str(error.exception))

    def test_missing_trace_is_not_a_successful_empty_summary(self):
        with self.assertRaisesRegex(TraceError, "no structured frame markers"):
            digest(b"unrelated compositor diagnostic")


if __name__ == "__main__":
    unittest.main()
