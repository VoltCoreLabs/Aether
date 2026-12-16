import unittest
from pathlib import Path
from unittest.mock import patch

from drm_engine_usage import DrmSample, EngineUsage, ProcessPeaks, parse_fdinfo


class ProcessPeaksTest(unittest.TestCase):
    def test_tracks_each_counter_independently_across_status_reads(self):
        peaks = ProcessPeaks()
        peaks.observe("VmRSS:\t4096 kB\nVmHWM: 5120 kB\nThreads: 5\n")
        peaks.observe("VmRSS: 4608 kB\nVmHWM: 6144 kB\nThreads: 3\n")
        peaks.observe("VmRSS: 3000 kB\nThreads: 7\n")
        report = peaks.summary()
        self.assertIn("3 status samples", report)
        self.assertIn("sampled VmRSS peak: 4608 kB", report)
        self.assertIn("highest VmHWM read: 6144 kB", report)
        self.assertIn("sampled Threads peak: 7", report)

    def test_unknown_units_missing_data_and_zero_are_distinct(self):
        peaks = ProcessPeaks()
        peaks.observe("Name: unrelated\nVmSize: 12345 kB\nVmRSS: 1 MB\nVmHWM: -2 kB\nThreads: 4 kB\n")
        self.assertIn("0 status samples", peaks.summary())
        self.assertEqual(peaks.summary().count("not measured"), 3)
        peaks.observe("VmRSS: 0 kB\n")
        report = peaks.summary()
        self.assertIn("1 status sample", report)
        self.assertIn("sampled VmRSS peak: 0 kB", report)
        self.assertEqual(report.count("not measured"), 2)
        self.assertNotIn("unrelated", report)

    def test_restricted_or_exited_child_does_not_invent_a_measurement(self):
        peaks = ProcessPeaks()
        for error in (PermissionError, FileNotFoundError):
            with patch.object(Path, "read_text", autospec=True, side_effect=error) as read:
                peaks.sample(1234)
                self.assertEqual(read.call_args.args[0], Path("/proc/1234/status"))
        self.assertIn("0 status samples", peaks.summary())


class EngineUsageTest(unittest.TestCase):
    def test_reads_busy_time_without_capacity_other_units_or_malformed_fields(self):
        actual = parse_fdinfo(
            "pos:\t0\n"
            "drm-driver:\ti915\n"
            "drm-pdev:\t0000:00:02.0\n"
            "drm-client-id:\t12\n"
            "drm-engine-render:\t240 ns\n"
            "drm-engine-copy:\t10 ns\n"
            "drm-engine-capacity-render:\t1\n"
            "drm-engine-video:\t10 cycles\n"
            "drm-engine-other:\tabc ns\n"
        )
        self.assertEqual(
            actual,
            DrmSample(("i915", "0000:00:02.0", "12"), {"render": 240, "copy": 10}),
        )
        self.assertIsNone(parse_fdinfo("pos:\t0\ndrivers: unrelated"))
        self.assertIsNone(parse_fdinfo("drm-driver: i915\ndrm-client-id: 12"))

    def test_sums_distinct_device_clients_but_not_duplicated_descriptors(self):
        tracker = EngineUsage()
        first = ("i915", "0000:00:02.0", "7")
        second = ("i915", "0000:01:00.0", "7")
        tracker.observe(DrmSample(first, {"render": 100}))
        tracker.observe(DrmSample(second, {"render": 120}))
        tracker.observe(DrmSample(first, {"render": 230}))
        tracker.observe(DrmSample(first, {"render": 230}))
        tracker.observe(DrmSample(second, {"render": 200}))
        self.assertEqual(tracker.delta_ns(), {"render": 210})

    def test_small_reads_do_not_reduce_the_baseline_or_high_water_mark(self):
        tracker = EngineUsage()
        identity = ("i915", "", "7")
        for value in (100, 150, 90, 130, 180, 130):
            tracker.observe(DrmSample(identity, {"render": value}))
        self.assertEqual(tracker.delta_ns(), {"render": 80})
        self.assertEqual(EngineUsage().delta_ns(), {})


if __name__ == "__main__":
    unittest.main()
