import unittest

from drm_engine_usage import DrmSample, EngineUsage, parse_fdinfo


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
