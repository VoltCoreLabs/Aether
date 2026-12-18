from contextlib import redirect_stdout
import io
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from drm_engine_usage import DrmSample, EngineUsage, ProcessPeaks, parse_fdinfo, run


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


class ResizeRunTest(unittest.TestCase):
    frames = (
        "cycle=1 320x180 scale=1",
        "cycle=1 640x360 scale=2",
        "cycle=1 480x270 scale=1.5",
        "cycle=2 320x180 scale=1",
        "cycle=2 640x360 scale=2",
        "cycle=2 480x270 scale=1.5",
    )
    shutdown = "shutdown complete"

    def simulate(self, mode, markers):
        def launch(args, *, env, stdout, stderr):
            self.assertEqual(args, [Path("resize"), "--cycles", "2"])
            self.assertEqual(env["AETHER_GPU"], "1" if mode == "gpu" else "0")
            if mode == "gpu":
                stdout.write("Aether GPU renderer: test adapter\n")
            stdout.write("\n".join(markers) + "\n")
            child = Mock()
            child.poll.return_value = 0
            child.returncode = 0
            return child

        out = io.StringIO()
        with patch("drm_engine_usage.subprocess.Popen", side_effect=launch), redirect_stdout(out):
            run(Path("resize"), 2, mode)
        return out.getvalue()

    def test_exact_series_is_reported_separately_for_each_mode(self):
        markers = (*self.frames[:2], "unrelated diagnostic", *self.frames[2:], self.shutdown)
        for mode in ("software", "gpu"):
            with self.subTest(mode=mode):
                result = self.simulate(mode, markers)
                self.assertIn(f"{mode}: 6 frames, clean exit", result)
                self.assertNotIn("unrelated diagnostic", result)

    def test_rejects_wrong_fixture_even_with_the_expected_frame_count(self):
        f = self.frames
        cases = {
            "width": (*f[:1], "cycle=1 641x360 scale=2", *f[2:], self.shutdown),
            "scale": (*f[:2], "cycle=1 480x270 scale=2", *f[3:], self.shutdown),
            "cycle": (*f[:3], "cycle=3 320x180 scale=1", *f[4:], self.shutdown),
            "repeat": (*f[:2], f[1], *f[3:], self.shutdown),
            "order": (f[1], f[0], *f[2:], self.shutdown),
            "early shutdown": (*f[:4], self.shutdown, *f[4:]),
            "repeat shutdown": (*f, self.shutdown, self.shutdown),
        }
        for mode in ("software", "gpu"):
            for name, markers in cases.items():
                with self.subTest(mode=mode, case=name):
                    with self.assertRaisesRegex(RuntimeError, rf"^{mode}:"):
                        self.simulate(mode, markers)


if __name__ == "__main__":
    unittest.main()
