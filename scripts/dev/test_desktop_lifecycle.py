import io
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import desktop_lifecycle as probe


class DesktopLifecycleTest(unittest.TestCase):
    def test_proc_stat_uses_birth_time_after_the_last_parenthesis(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            process = root / "47"
            process.mkdir()
            (process / "stat").write_text(
                "47 (Servo ) test) S " + " ".join(["0"] * 18 + ["781", "0"]),
                encoding="ascii",
            )
            self.assertEqual(probe.birth_ticks(47, root), 781)
            self.assertIsNone(probe.birth_ticks(48, root))

    def test_engine_record_cannot_be_missing_extra_or_invalid(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "engine"
            with self.assertRaises((OSError, ValueError)):
                probe.read_engine(path)
            for record in ("0 123\n", "89 -1\n", "89 123\n90 124\n"):
                path.write_text(record, encoding="ascii")
                with self.assertRaises(ValueError):
                    probe.read_engine(path)
            path.write_text("89 123\n", encoding="ascii")
            self.assertEqual(probe.read_engine(path), (89, 123))

    def test_disappearance_or_pid_reuse_means_original_engine_is_gone(self):
        for later_ticks in (None, 127):
            with patch.object(probe, "birth_ticks", return_value=later_ticks):
                probe.check_engine_exit(33, 123, timeout=0)

    def test_same_process_at_deadline_fails(self):
        with patch.object(probe, "birth_ticks", return_value=123):
            with self.assertRaisesRegex(RuntimeError, r"Servo .* still"):
                probe.check_engine_exit(33, 123, timeout=0)

    def test_write_once_guards_the_own_process_identity(self):
        pid, ticks = os.getpid(), 781
        with (
            tempfile.TemporaryDirectory() as directory,
            patch.object(probe, "birth_ticks", return_value=ticks) as birth,
            patch.object(probe.os, "execv") as execute,
        ):
            marker = Path(directory) / "engine"

            def check_record_before_exec(*_):
                self.assertEqual(probe.read_engine(marker), (pid, ticks))

            execute.side_effect = check_record_before_exec
            with self.subTest(identity="exact"):
                self.assertEqual(probe.record_and_exec(marker, "/engine", ["--stream"]), 125)
                birth.assert_called_once_with(pid)
                execute.assert_called_once_with("/engine", ["/engine", "--stream"])

            with self.subTest(identity="already recorded with different ticks"):
                birth.return_value = ticks + 1
                with self.assertRaises(FileExistsError):
                    probe.record_and_exec(marker, "/engine", ["--stream"])
                self.assertEqual(probe.read_engine(marker), (pid, ticks))
                execute.assert_called_once()

            rejected = Path(directory) / "rejected"
            with self.subTest(identity="missing"):
                birth.reset_mock()
                birth.return_value = None
                with self.assertRaisesRegex(RuntimeError, "Could not record the starting Servo process"):
                    probe.record_and_exec(rejected, "/engine", ["--stream"])
                birth.assert_called_once_with(pid)
                self.assertFalse(rejected.exists())
                execute.assert_called_once()

            with self.subTest(command="not --stream"):
                birth.reset_mock()
                with self.assertRaises(ValueError):
                    probe.record_and_exec(rejected, "/engine", ["--other"])
                birth.assert_not_called()
                self.assertFalse(rejected.exists())
                execute.assert_called_once()

    def test_clean_probe_requires_its_exact_success_marker(self):
        for flag, marker in probe.MODES:
            probe.check_toolbar(0, io.BytesIO(marker + b"\n"), io.BytesIO(), marker)
            with self.assertRaises(RuntimeError, msg=flag):
                probe.check_toolbar(0, io.BytesIO(b"fake " + marker), io.BytesIO(), marker)
            with self.assertRaises(RuntimeError, msg=flag):
                probe.check_toolbar(1, io.BytesIO(marker), io.BytesIO(), marker)
            with self.assertRaises(RuntimeError, msg=flag):
                probe.check_toolbar(0, io.BytesIO(marker), io.BytesIO(b"thread panicked at"), marker)


    def test_trace_summary_is_opt_in_and_does_not_replace_lifecycle_checks(self):
        flag, expected = probe.MODES[0]
        with tempfile.TemporaryDirectory() as directory:
            with patch.dict(os.environ, {"AETHER_FRAME_TRACE": "already-exported"}):
                with patch.object(probe, "read_engine", return_value=(41, 79)), patch.object(
                    probe, "check_engine_exit"
                ) as engine_exit:
                    with patch.object(probe.subprocess, "Popen") as popen:
                        app = popen.return_value
                        app.wait.return_value = 0

                        def fixture(argv, *, env, stdout, stderr):
                            self.assertEqual(argv, [Path("/toolbar"), flag])
                            stdout.write(expected + b"\n")
                            stderr.write(b"WebContent received 1x1 frame (4 bytes) seq=1\n")
                            stderr.write(b"WebContent presented seq=1 stage=gpui_next_frame receive_to_callback_us=19\n")
                            return app

                        popen.side_effect = fixture
                        common = (Path("/toolbar"), Path("/engine"), Path(directory), flag, expected)
                        self.assertIsNone(probe.run_once(*common))
                        self.assertNotIn("AETHER_FRAME_TRACE", popen.call_args.kwargs["env"])
                        report = probe.run_once(*common, with_frame_trace=True)
                        self.assertEqual(popen.call_args.kwargs["env"]["AETHER_FRAME_TRACE"], "1")
                        self.assertEqual((report.callbacks, report.p95_us), (1, 19))
                        self.assertEqual(engine_exit.call_count, 2)
                        engine_exit.assert_called_with(41, 79)

    def test_timeout_reports_only_its_pid_and_does_not_send_signals(self):
        flag, expected = probe.MODES[0]
        with tempfile.TemporaryDirectory() as directory:
            with patch.object(probe.subprocess, "Popen") as popen:
                app = popen.return_value
                app.pid = 42
                app.wait.side_effect = subprocess.TimeoutExpired(flag, 15)
                with self.assertRaisesRegex(RuntimeError, r"PID 42.*no signal sent"):
                    probe.run_once(Path("/toolbar"), Path("/engine"), Path(directory), flag, expected)
                app.wait.assert_called_once_with(timeout=15)
                app.send_signal.assert_not_called()
                app.terminate.assert_not_called()
                app.kill.assert_not_called()


if __name__ == "__main__":
    unittest.main()
