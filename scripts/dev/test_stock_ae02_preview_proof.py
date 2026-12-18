import unittest

from stock_ae02_preview_proof import PHASES, Receipt, x11_b_crop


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
