"""Controls for the independent Linux lab silhouette checks."""

import math
import unittest

import numpy as np

from check_capture import contours, edge_samples, mismatch, pair


class CoverageTests(unittest.TestCase):
    def test_single_sample_is_visible_even_between_pixel_centers(self):
        angle = math.radians(13)
        for w, part, x, y, sample in [(117, 1, 630, 360, 3), (-124, 0, 730, 338, 0)]:
            with self.subTest(offset=w):
                prediction = tuple(pair()(w, angle))[part]
                actual = prediction.copy()
                actual[y - 230, x - 582] = True

                def coverage(cols, rows):
                    rays = edge_samples(582 + cols, rows)
                    return tuple(pair(rays)(w, angle))[part]

                covered = coverage(np.array([x - 582]), np.array([y]))
                np.testing.assert_array_equal(np.flatnonzero(covered), [sample])
                self.assertEqual(mismatch(prediction, actual), (0, 1))
                self.assertEqual(mismatch(prediction, actual, coverage), (0, 0))
                # A second pixel clear of every ray must still fail.
                actual[20, 20] = True
                self.assertEqual(mismatch(prediction, actual, coverage), (0, 1))

    def test_hole_and_stale_geometry_are_failures(self):
        boxes = pair()
        violet, _ = boxes(-72, 0)
        empty, _ = boxes(72, 0)
        self.assertFalse(empty.any())
        inside, _ = contours(violet)
        y, x = np.argwhere(inside)[0]
        with_hole = violet.copy()
        with_hole[y, x] = False
        self.assertEqual(mismatch(violet, with_hole), (1, 0))

        def coverage(cols, rows):
            return next(pair(edge_samples(582 + cols, rows))(72, 0))

        self.assertEqual(mismatch(empty, violet, coverage), (0, violet.sum()))


if __name__ == "__main__":
    unittest.main()
