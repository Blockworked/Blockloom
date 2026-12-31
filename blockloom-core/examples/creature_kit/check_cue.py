"""Measure the keywing's crest in 960x720, 30 fps native seed 1 captures."""
import subprocess
import sys
import numpy as np


def measure(path):
    command = ["ffmpeg", "-loglevel", "error", "-i", path, "-vf", "crop=640:220:120:230",
               "-pix_fmt", "rgb24", "-f", "rawvideo", "-"]
    counts = []
    with subprocess.Popen(command, stdout=subprocess.PIPE) as video:
        while frame := video.stdout.read(640 * 220 * 3):
            pixels = np.frombuffer(frame, dtype=np.uint8).reshape(220, 640, 3).astype(int)
            red, green, blue = pixels.transpose(2, 0, 1)
            # Find scarlet body pixels. Stay above the body and exclude the key.
            y, x = np.where((red > 123) & (green < 105) & (blue > green * .95) & (red - blue > 40))
            lit = (green > 160) & (green - red > 40) & (blue > 130) & (red < 165)
            counts.append(0 if len(x) < 15 else int(lit[:int(np.median(y)) - 8,
                                                        :int(np.median(x)) + 50].sum()))
    active = np.where(np.array(counts) > 15)[0]
    if video.returncode or not 14 <= len(active) <= 18 or active[-1] - active[0] + 1 != len(active):
        raise RuntimeError(f"{path}: check the timing or framing of the crest {active}")
    print(path, "first", active[0], "frames", len(active), "peak pixels", max(counts))


if __name__ == "__main__":
    for capture in sys.argv[1:]:
        measure(capture)
