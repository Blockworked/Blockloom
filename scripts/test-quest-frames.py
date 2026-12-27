"""Check a Quest log without an Android device."""

from contextlib import redirect_stdout
from io import StringIO
import unittest

from quest_frames import measurements, report


def line(at, text, pid=33):
    return f"12-20 {at}  {pid}   51 I {text}"


def state(at, name):
    return line(at, f"event blockloom-runtime/src/android.rs:31: OpenXR session {name}")


def frame(at, fps, hz=120, pid=33):
    return line(at, f"VrApi   : FPS={fps}/{hz},Prd=0ms,Tear=1,Early=3,Stale=4,", pid)


class QuestFrames(unittest.TestCase):
    def test_focus_and_rate_changes(self):
        intervals, faults = measurements([
            frame("23:59:55.000", 12),
            state("23:59:56.500", "FOCUSED"),
            frame("23:59:57.000", 32),
            frame("23:59:58.000", 0, pid=45),
            frame("00:00:00.000", 119),
            frame("00:00:01.000", 90, 90),
            state("00:00:01.600", "STOPPING"),
            frame("00:00:02.000", 1),
            state("00:00:05.000", "FOCUSED"),
            frame("00:00:06.000", 5, 0),
            frame("00:00:09.000", 24),
        ])
        self.assertEqual(faults, 0)
        first, second = intervals
        self.assertEqual(first.groups, {
            ("first 3 s", 120): [(32, 1, 4)],
            ("after 3 s", 120): [(119, 1, 4)],
            ("after 3 s", 90): [(90, 1, 4)],
        })
        self.assertEqual(second.groups, {("after 3 s", 120): [(24, 1, 4)]})

    def test_missing_frames_and_device_faults_are_inconclusive(self):
        with redirect_stdout(StringIO()), self.assertRaisesRegex(SystemExit, "No focused frames"):
            report([state("09:00:01.000", "FOCUSED")])
        with redirect_stdout(StringIO()), self.assertRaisesRegex(SystemExit, "GPU fault"):
            report([line("09:00:02.000", "kernel: possible gpu syncpoint deadlock", 0)])

    def test_check_detects_stalls_across_rate_changes_but_not_sampling_gaps(self):
        startup = [state("09:00:00.000", "FOCUSED"), frame("09:00:01.000", 1)]
        slow = frame("09:00:04.000", 22, 90)
        stale = frame("09:00:05.000", 80, 80).replace("Stale=4,", "Stale=60,")
        with redirect_stdout(StringIO()):
            with self.assertRaisesRegex(SystemExit, "Only startup"):
                report(startup, check=True)
            with self.assertRaisesRegex(SystemExit, "Repeated stalls"):
                report([*startup, slow, stale], check=True)
            report([*startup, slow, frame("09:00:07.000", 21)], check=True)
            report([*startup, slow, frame("09:00:05.000", 90, 90)], check=True)
            report([*startup, slow, state("09:00:04.500", "VISIBLE"),
                    state("09:00:04.800", "FOCUSED"), stale], check=True)

    def test_stop_timing_belongs_to_the_session_that_lost_focus(self):
        end = "OpenXR_SessionImpl: ------------ xrEndSession [start] -----------"
        intervals, _ = measurements([
            state("23:59:55.000", "FOCUSED"),
            state("23:59:59.001", "VISIBLE"),
            state("23:59:59.002", "SYNCHRONIZED"),
            state("23:59:59.003", "STOPPING"),
            line("23:59:59.004", end, 44),
            line("00:00:01.003", end),
            state("00:00:05.000", "FOCUSED"),
            state("00:00:08.000", "STOPPING"),
            line("00:00:08.000", end),
        ])
        self.assertEqual([i.stop_delay_ms for i in intervals], [2000, 0])

    def test_begin_timing_excludes_focus_changes_and_abandoned_sessions(self):
        begin = "OpenXR_SessionImpl: ------------ xrBeginSession [start] -----------"
        intervals, _ = measurements([
            state("23:59:59.950", "READY"),
            line("23:59:59.960", begin, 44),
            line("00:00:00.200", begin),
            state("00:00:00.230", "SYNCHRONIZED"),
            state("00:00:00.245", "FOCUSED"),
            state("00:00:03.000", "VISIBLE"),
            state("00:00:04.000", "FOCUSED"),
            state("00:00:07.000", "STOPPING"),
            state("00:00:08.000", "READY"),
            line("00:00:08.010", begin),
            state("00:00:08.020", "LOSS_PENDING"),
            state("00:00:09.000", "FOCUSED"),
        ])
        self.assertEqual([i.begin_delay_ms for i in intervals], [250, None, None])

    def test_frame_submission_problems_only_count_for_the_focused_player(self):
        problem = "OpenXR_CompositionLayers: xrEndFrame frameTransaction failure detected"
        output = StringIO()
        with redirect_stdout(output):
            report([
                state("09:00:00.000", "FOCUSED"),
                line("09:00:00.003", problem, 44),
                line("09:00:00.006", problem),
                line("09:00:00.008", "RustStdoutStderr: " + problem),
                line("09:00:00.010", "event bevy_winit/Unable to ungrab cursor"),
                frame("09:00:03.500", 90, 90),
                state("09:00:04.000", "STOPPING"),
                line("09:00:04.100", problem),
            ])
        self.assertIn("fault messages in capture 0", output.getvalue())
        self.assertIn("Frame submission failures 1, cursor errors 1", output.getvalue())


if __name__ == "__main__":
    unittest.main()
