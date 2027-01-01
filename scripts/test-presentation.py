"""Check the desktop timing report without a display."""

from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from presentation import presentation_time, report, settled


TRACE = """092 adapter Vulkan DiscreteGpu Test
092 rtt 1000000 600
092 ready
092 draw 40 10000000 0 93 0.08
092 key 41 25000000 space
092 draw 41 26000000 1 93.07 0.08
092 submit 41 28000000
092 draw 42 42000000 2 101 0.08
092 submit 42 45000000
092 rtt 49000000 99
092 draw 43 58000000 3 108 0.08
092 submit 43 64000000
092 rtt 200000000 350
"""


class PresentationTest(unittest.TestCase):
    def measure(self, trace=TRACE, **kwargs):
        pulse = dict(kind="jump", key="space", start=20_000_000, release=70_000_000,
                     presented=55_000_000, visible=60_000_000,
                     samples=[[44_000_000, 480, -267, 39_000_000],
                              [60_000_000, 481, -259, 55_000_000]])
        pulse.update(kwargs)
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / "probe.log"
            log.write_text(trace)
            return report(log, [pulse])

    def test_matches_submission_by_frame_and_excludes_warmup(self):
        result = self.measure()
        self.assertEqual(result["rtt_ms"], [99, 99])
        self.assertEqual(result["capture_gap_ms"], [16, 16])
        self.assertEqual(result["jump"], dict(n=1, frames=[2, 2], keyboard_ms=[5, 5],
                                              draw_ms=[22, 22], submit_ms=[25, 25],
                                              presented_ms=[35, 35], visible_ms=[40, 40],
                                              input_to_draw_ms=[17, 17], draw_to_submit_ms=[3, 3],
                                              submit_to_present_ms=[10, 10], capture_ms=[5, 5]))
        self.assertEqual(result["frame_gap_ms"], [16, 16])

    def test_editor_requires_one_forwarded_key_before_the_runtime_press(self):
        trace = TRACE + "092 editor native\n092 pipe 23000000 Space\n"
        self.assertEqual(self.measure(trace)["jump"]["pipe_ms"], [3, 3])
        for bad in (trace.replace("Space", "KeyA"), trace.replace("23000000", "27000000"),
                    trace + "092 pipe 23500000 Space\n", trace + "092 editor mjpeg\n",
                    TRACE + "092 editor native\n"):
            with self.assertRaises(RuntimeError):
                self.measure(bad)

    def test_stream_wait_is_for_the_frame_that_was_sent(self):
        trace = TRACE + """092 editor mjpeg
092 pipe 23000000 Space
092 request 24000000
092 request 44000000
092 stream 51000000 39000000
"""
        result = self.measure(trace)
        self.assertEqual(result["capture_interval_ms"], [20, 20])
        self.assertEqual(result["encoded_to_stream_ms"], [12, 12])
        for bad in (trace.replace("39000000", "55000000"), trace.replace("stream", "other")):
            with self.assertRaises(RuntimeError):
                self.measure(bad)

    def test_compositor_clock(self):
        for event in (b"ext_image_copy_capture_frame_v1#8.presentation_time",
                      b"zwlr_screencopy_frame_v1@2.ready"):
            stamp = event + b"(0, 20, 100)"
            self.assertEqual(presentation_time(stamp, 20_000_000_200), 20_000_000_100)
            for bad in (b"", stamp + stamp, event + b"(1, 20, 100)"):
                with self.assertRaises(RuntimeError):
                    presentation_time(bad, 20_000_000_200)

    def test_rejects_stale_pixels_and_mismatched_events(self):
        with self.assertRaises(RuntimeError):
            self.measure(presented=44_000_000)
        with self.assertRaises(RuntimeError):
            self.measure(key="d")
        with self.assertRaises(RuntimeError):
            self.measure(TRACE.replace("DiscreteGpu", "Cpu"))

    def test_dropped_frame_does_not_supply_display_evidence(self):
        without_submit = TRACE.replace("092 submit 41 28000000\n", "")
        self.assertEqual(self.measure(without_submit), self.measure())
        unsubmitted = TRACE.replace("092 submit 42 45000000\n", "")
        with self.assertRaisesRegex(KeyError, "^42$"):
            self.measure(unsubmitted)
        without_change = (TRACE.replace("092 draw 42 42000000 2 101 0.08\n", "")
                          .replace("092 submit 42 45000000\n", ""))
        result = self.measure(without_change, presented=70_000_000, visible=75_000_000)
        self.assertEqual(result["jump"]["frames"], [3, 3])
        self.assertEqual(result["jump"]["draw_ms"], [38, 38])
        self.assertEqual(result["jump"]["submit_ms"], [44, 44])

    def test_delayed_submission_cannot_explain_presented_pixels(self):
        at_present = TRACE.replace("092 submit 42 45000000", "092 submit 42 55000000")
        self.assertEqual(self.measure(at_present)["jump"]["submit_ms"], [35, 35])
        delayed = TRACE.replace("092 submit 42 45000000", "092 submit 42 55000001")
        with self.assertRaisesRegex(RuntimeError, "before the matching frame"):
            self.measure(delayed)

    def test_out_of_order_submissions_match_by_frame_number(self):
        trace = TRACE.replace("092 submit 42 45000000\n", "")
        trace = trace.replace("092 submit 43 64000000\n",
                              "092 submit 43 64000000\n092 submit 42 45000000\n")
        self.assertNotEqual(trace, TRACE)
        result = self.measure(trace)
        self.assertEqual(result, self.measure())
        self.assertEqual(result["jump"]["frames"], [2, 2])
        self.assertEqual(result["jump"]["submit_ms"], [25, 25])

    def test_a_stall_does_not_make_braking_a_baseline(self):
        with tempfile.TemporaryDirectory() as folder:
            log = Path(folder) / "probe.log"
            log.write_text("092 draw 1 10 5 93 0.08\n" + "092 draw 2 20 0 93 0.08\n" * 5)

            def captures():
                yield 0, 480, -267, 0
                with log.open("a") as stream:
                    stream.write("092 draw 7 70 0 93 0.08\n")
                yield 1, 485, -267, 0
                yield 2, 480, -267, 0

            with patch("presentation.capture", side_effect=captures()) as read:
                self.assertEqual(settled({}, log, False), (480, -267))
                self.assertEqual(read.call_count, 3)

    def test_stationary_deck_does_not_count(self):
        with self.assertRaises(RuntimeError):
            self.measure(kind="deck")


if __name__ == "__main__":
    unittest.main()
