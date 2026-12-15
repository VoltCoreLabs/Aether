import struct
import unittest
import zlib

from io import BytesIO
from pathlib import Path
from tempfile import TemporaryDirectory

from evidence import capture, png


class EvidenceTest(unittest.TestCase):
    def test_duplicate_and_resize_are_not_animation(self):
        def packet(tag, payload):
            return struct.pack("<cI", tag, len(payload)) + payload

        def frame(w, h, value):
            pixels = bytes((18, 24, 39, 255)) * (w * h - 1) + bytes([value] * 4)
            return packet(b"F", struct.pack("<II", w, h) + pixels)

        start = (b"AE01\n"
                 + packet(b"E", b"AETHER_TITLE=Aether: Servo DOM ready")
                 + packet(b"E", b"AETHER_LOAD=Complete"))
        for w, h in [(320, 180), (640, 360)]:
            with self.subTest(width=w), TemporaryDirectory() as tmp:
                out = Path(tmp)
                original = frame(w, h, 1)
                resized = frame(w * 2, h, 1)
                stream = start + original * 2 + resized + frame(w * 2, h, 2)
                capture(BytesIO(stream), out)
                for name, value in [("first", 1), ("changed", 2)]:
                    expected = frame(w * 2, h, value)[13:]
                    self.assertEqual((out / (name + ".png")).read_bytes(),
                                     png(expected, w * 2, h))

    def test_bad_size(self):
        for size in (0, 127, 129):
            with self.assertRaises(ValueError):
                png(bytes(size), 4, 8)

    def test_lossless_rgba(self):
        pixels = bytes(range(256)) * 2
        data = png(pixels, 16, 8)
        self.assertEqual(data[:8], bytes.fromhex("89504e470d0a1a0a"))
        self.assertEqual(struct.unpack(">II", data[16:24]), (16, 8))
        self.assertEqual(data[37:41], b"IDAT")
        size = int.from_bytes(data[33:37], "big")
        raw = zlib.decompress(data[41:41 + size])
        self.assertEqual(raw, b"".join(bytes(1) + pixels[i:i + 64]
                                      for i in range(0, len(pixels), 64)))


if __name__ == "__main__":
    unittest.main()
