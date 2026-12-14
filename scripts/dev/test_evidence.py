import struct
import unittest
import zlib

from evidence import png


class EvidenceTest(unittest.TestCase):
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
