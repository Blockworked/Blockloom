"""Check the station's audio measurements without an output device."""

from array import array
from pathlib import Path
import tempfile
import unittest

from audio_acoustics import check_recipients, check_travel, ordinary


class Station(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        (self.root / "player.log").touch()


class DryStation(Station):
    def setUp(self):
        super().setUp()
        # The first pulse overlaps the previous strike by 4,290 frames.
        self.samples = array("f", [0.0]) * (2 * 270_000)
        bell = array("f", [0.25, 0.125]) * 2000 + array("f", [8e-6, -4e-6]) * 41_200
        for at in (0, 60_000, 120_000, 198_000):
            self.samples[2 * at:2 * at + len(bell)] = bell
        self.pulses = (158_910, 258_000)
        for at in self.pulses:
            self.samples[2 * at] += 0.4

    def test_overlapping_and_isolated_pulses(self):
        ordinary(self.samples, self.root)

    def test_neither_pulse_can_hide_a_faint_echo_in_either_ear(self):
        for pulse in self.pulses:
            for channel in (0, 1):
                with self.subTest(pulse=pulse, channel=channel):
                    samples = self.samples[:]
                    samples[2 * (pulse + 1661) + channel] += 2e-7
                    with self.assertRaisesRegex(ValueError, "Echo after"):
                        ordinary(samples, self.root)

    def test_missing_wall_cannot_leave_the_bell_wet(self):
        self.samples[2 * 62_550] += 0.31
        with self.assertRaisesRegex(ValueError, "change in the bell"):
            ordinary(self.samples, self.root)


class TravelTime(Station):
    def setUp(self):
        super().setUp()
        self.samples = array("f", [0.0]) * 120_000
        for i, delay in enumerate((289, 695) * 3):
            for frame in (10_000 * i, 10_000 * i + delay):
                self.samples[2 * frame + i % 2] = 0.4

    def test_both_sides_and_distances(self):
        check_travel(self.samples, self.root)

    def shift(self, offset, amount):
        self.samples[2 * (offset + 289)] = 0.0
        self.samples[2 * (offset + 289 + amount)] = 0.4

    def test_one_initial_frame_of_mixer_skew(self):
        self.shift(0, -1)
        check_travel(self.samples, self.root)

    def test_repeated_one_frame_error(self):
        self.shift(0, 1)
        self.shift(20_000, 1)
        with self.assertRaisesRegex(ValueError, "travel time"):
            check_travel(self.samples, self.root)

    def test_two_frames_late_once(self):
        self.shift(0, 2)
        with self.assertRaisesRegex(ValueError, "travel time"):
            check_travel(self.samples, self.root)

    def test_second_pan(self):
        self.samples[2 * 289] = 0.2
        with self.assertRaisesRegex(ValueError, "Direct gains"):
            check_travel(self.samples, self.root)

    def test_wrong_side(self):
        for frame in (10_000, 10_695):
            self.samples[2 * frame] = 0.4
            self.samples[2 * frame + 1] = 0.0
        with self.assertRaisesRegex(ValueError, "wrong side"):
            check_travel(self.samples, self.root)


class Hearing(unittest.TestCase):
    def setUp(self):
        self.events = [
            f'hearing: tick={i} id={i} source="bell" observer="lamp" answer=Heard(...)'
            for i in range(1, 7)
        ] + [
            f'hearing: tick={i} id={i} source="bell" observer="Player" answer=OutOfRange'
            for i in range(3, 7)
        ]

    def test_each_cue_has_one_lamp_receipt(self):
        check_recipients("\n".join(self.events), "lamp")

    def test_reused_occurrence_cannot_hide_a_missing_receipt(self):
        self.events[0] = self.events[1]
        with self.assertRaisesRegex(ValueError, "recipient counts"):
            check_recipients("\n".join(self.events), "lamp")

    def test_player_admitted_to_a_denied_cue(self):
        self.events[-1] = self.events[-1].replace("OutOfRange", "Heard")
        with self.assertRaisesRegex(ValueError, "recipient counts"):
            check_recipients("\n".join(self.events), "lamp")


if __name__ == "__main__":
    unittest.main()
