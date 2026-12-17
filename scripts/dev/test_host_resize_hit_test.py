import io
import queue
import struct
import unittest
from unittest.mock import Mock, patch

from host_resize_hit_test import SIZE, locate_link, run_probe, verify_click

CANVAS = bytes((247, 243, 243, 255))
ACCENT = bytes((176, 74, 105, 255))
SIZE_START = (320, 180)
BASE = b"AETHER_URL=http://127.0.0.1:32100/"
TITLE = b"AETHER_TITLE=Aether"
ABOUT_TITLE = "AETHER_TITLE=О проекте — Aether".encode()
COMPLETE = b"AETHER_LOAD=Complete"


def packet(tag, data):
    return struct.pack("<cI", tag, len(data)) + data


def event(data):
    return packet(b"E", data)


def pixels(size, accents=()):
    width, height = size
    result = bytearray(CANVAS * (width * height))
    if size == SIZE:
        # The white card stops 104 px before the new right edge.
        for y in range(height // 3, 4 * height // 5):
            offset = 4 * (y * width + width - 108)
            result[offset:offset + 4] = b"\xff" * 4
    for x, y, length in accents:
        offset = (y * width + x) * 4
        result[offset:offset + length * 4] = ACCENT * length
    return bytes(result)


def frame(size, accents=()):
    return packet(b"F", struct.pack("<II", *size) + pixels(size, accents))


def start():
    return b"software renderer\nAE01\n" + event(BASE) + event(TITLE) + event(COMPLETE) + frame(SIZE_START)


def about(address=BASE + b"about", title=ABOUT_TITLE, complete=True):
    return event(address) + event(title) + (event(COMPLETE) if complete else b"")


class ResizeHitTest(unittest.TestCase):
    def test_selects_observed_underline_not_fixed_text_coordinates(self):
        for x, y in ((149, 399), (175, 421)):
            with self.subTest(x=x, y=y):
                self.assertEqual(locate_link(pixels(SIZE, [(x, y, 65)])), (x + 32, y - 5))

    def test_rejects_empty_ambiguous_clipped_and_old_extent(self):
        for samples in (
            (), ((149, 399, 65), (149, 429, 65)),
            ((149, 160, 65),), ((149, 399, 18),), ((365, 399, 65),), ((110, 399, 66),),
        ):
            with self.subTest(samples=samples):
                self.assertIsNone(locate_link(pixels(SIZE, samples)))
        self.assertIsNone(locate_link(pixels(SIZE_START)))

    def test_requires_real_layout_before_one_click(self):
        commands, phases = io.BytesIO(), []
        stdout = io.BytesIO(start() + frame(SIZE) + frame(SIZE, [(149, 399, 65)]) + about())
        verify_click(stdout, commands, phases.append)
        self.assertEqual(phases, [None, (181, 394), None])
        self.assertEqual(commands.getvalue(), struct.pack("<cIIf", b"R", *SIZE, 1.0) + b"".join(
            struct.pack("<cfff", tag, 181, 394, 0.0) for tag in (b"M", b"D", b"U")
        ))

    def test_roundtrip_uses_back_then_clicks_coordinates_from_return_frame(self):
        commands, phases = io.BytesIO(), []
        stdout = io.BytesIO(
            start() + frame(SIZE, [(149, 399, 65)]) + about()
            + frame(SIZE, [(151, 405, 65)])  # Before Back is confirmed.
            + event(TITLE) + event(BASE) + frame(SIZE, [(175, 421, 65)])
            + about(complete=False)
        )
        verify_click(stdout, commands, phases.append, roundtrip=True)
        self.assertEqual(phases, [None, (181, 394), None, (207, 416), None])

        def click(x, y):
            return b"".join(struct.pack("<cfff", tag, x, y, 0.0) for tag in (b"M", b"D", b"U"))

        self.assertEqual(commands.getvalue(),
                         struct.pack("<cIIf", b"R", *SIZE, 1.0)
                         + click(181, 394) + b"b" + bytes(12) + click(207, 416))

    def test_roundtrip_requires_same_start_title_and_post_return_frame(self):
        for response in (
            event(b"AETHER_URL=http://127.0.0.1:32101/") + event(TITLE)
            + frame(SIZE, [(175, 421, 65)]),
            event(BASE) + event(ABOUT_TITLE) + frame(SIZE, [(175, 421, 65)]),
            frame(SIZE, [(175, 421, 65)]) + event(BASE) + event(TITLE),
        ):
            commands, phases = io.BytesIO(), []
            wire = start() + frame(SIZE, [(149, 399, 65)]) + about() + response
            with self.subTest(length=len(response)), self.assertRaises(ValueError):
                verify_click(io.BytesIO(wire), commands, phases.append, roundtrip=True)
            self.assertEqual(phases, [None, (181, 394), None])
            self.assertEqual(len(commands.getvalue()), 5 * 13)
            self.assertEqual(commands.getvalue()[-13:], b"b" + bytes(12))

    def test_roundtrip_requires_second_about_on_exact_same_origin(self):
        wire = (start() + frame(SIZE, [(149, 399, 65)]) + about()
                + event(BASE) + event(TITLE) + frame(SIZE, [(175, 421, 65)])
                + about(address=b"AETHER_URL=http://127.0.0.1:32101/about"))
        with self.assertRaisesRegex(ValueError, "Click reached an unexpected address"):
            verify_click(io.BytesIO(wire), io.BytesIO(), lambda _: None, roundtrip=True)

    def test_roundtrip_has_bounded_return_and_second_click_waits(self):
        for notifications, phase in (
            ([None, (181, 394), None], "the start page and a visible link after Back"),
            ([None, (181, 394), None, (207, 416)], "the local about page after the second click"),
        ):
            host = Mock(stdout=io.BytesIO(b""), stdin=io.BytesIO())
            host.poll.return_value = None
            with (
                self.subTest(phase=phase),
                patch("host_resize_hit_test.subprocess.Popen", return_value=host),
                patch("host_resize_hit_test.queue.Queue.get",
                      side_effect=[*notifications, queue.Empty]) as receive,
                self.assertRaisesRegex(ValueError, "Timed out waiting for " + phase),
            ):
                run_probe("synthetic-exe", "fixture", roundtrip=True)
            self.assertEqual([kw["timeout"] for _, kw in receive.call_args_list],
                             [20] + [10] * len(notifications))
            host.kill.assert_called_once()
            host.wait.assert_called_once_with(timeout=3)
            self.assertTrue(host.stdout.closed)
            self.assertTrue(host.stdin.closed)

    def test_no_click_on_ambiguous_frame_and_no_untrusted_origin_at_start(self):
        for payload, resized in (
            (start() + frame(SIZE, [(149, 399, 65), (149, 429, 65)]), True),
            (start().replace(BASE, b"AETHER_URL=http://localhost:32100/"), False),
        ):
            commands = io.BytesIO()
            with self.subTest(resized=resized), self.assertRaises(ValueError):
                verify_click(io.BytesIO(payload), commands, lambda _: None)
            self.assertEqual(commands.getvalue(), struct.pack("<cIIf", b"R", *SIZE, 1.0) if resized else b"")

    def test_requires_about_title_complete_and_exact_same_origin(self):
        for payload in (
            about(address=b"AETHER_URL=http://127.0.0.1:32101/about"),
            about(title=TITLE),
            about(complete=False),
            event(COMPLETE) + event(BASE + b"about") + event(ABOUT_TITLE),
        ):
            wire = start() + frame(SIZE, [(149, 399, 65)]) + payload
            with self.subTest(payload=payload), self.assertRaises(ValueError):
                verify_click(io.BytesIO(wire), io.BytesIO(), lambda _: None)

    def test_owned_exit_still_required_after_hit(self):
        wire = io.BytesIO(start() + frame(SIZE, [(149, 399, 65)]) + about())
        host = Mock(stdout=wire, stdin=Mock())
        host.poll.return_value = host.wait.return_value = 23
        with (
            patch("host_resize_hit_test.subprocess.Popen", return_value=host),
            self.assertRaisesRegex(ValueError, "exited with code 23"),
        ):
            run_probe("synthetic-exe", "fixture")
        host.stdin.close.assert_called()
        host.wait.assert_called_once_with(timeout=10)
        host.kill.assert_not_called()

    def test_incomplete_packets_do_not_get_clicked(self):
        for wire in (
            start() + frame(SIZE, [(149, 399, 65)])[:-1],
            start() + struct.pack("<cIII", b"F", 12, *SIZE) + CANVAS,
        ):
            commands = io.BytesIO()
            with self.assertRaises(ValueError):
                verify_click(io.BytesIO(wire), commands, lambda _: None)
            self.assertEqual(commands.getvalue(), struct.pack("<cIIf", b"R", *SIZE, 1.0))

    def test_each_phase_has_a_bounded_wait_and_owns_its_cleanup(self):
        for notifications, phase, deadlines in (
            ([], "the initial local page", [20]),
            ([None], "a visible link after resize", [20, 10]),
            ([None, (182, 394)], "the local about page after click", [20, 10, 10]),
        ):
            with self.subTest(phase=phase):
                host = Mock(stdout=io.BytesIO(b""), stdin=io.BytesIO())
                host.poll.return_value = None
                with (
                    patch("host_resize_hit_test.subprocess.Popen", return_value=host),
                    patch("host_resize_hit_test.queue.Queue.get",
                          side_effect=[*notifications, queue.Empty]) as receive,
                    self.assertRaisesRegex(ValueError, "Timed out waiting for " + phase),
                ):
                    run_probe("synthetic-exe", "fixture")
                self.assertEqual([kw["timeout"] for _, kw in receive.call_args_list], deadlines)
                host.kill.assert_called_once()
                host.wait.assert_called_once_with(timeout=3)
                self.assertTrue(host.stdout.closed)
                self.assertTrue(host.stdin.closed)


if __name__ == "__main__":
    unittest.main()
