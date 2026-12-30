"""Check the acoustic_station example through the packaged player's private stereo sink."""

from array import array
from copy import deepcopy
import json
import math
from pathlib import Path
import random
import re
import shutil
import sys
import tempfile
import wave


def detect(samples, root: Path):
    messages = (root / "player.log").read_text(errors="replace")
    if "panicked" in messages:
        raise ValueError("Acoustic station stopped: check the runtime log")
    # Group attacks, excluding the long ringing tail. Keep arrivals within
    # the 45 metre path limit in one event, even on slow software renderers.
    peak = max(map(abs, samples), default=0.0)
    threshold = peak * 0.001
    events = []
    for frame in range(len(samples) // 2):
        amplitude = max(abs(samples[2 * frame]), abs(samples[2 * frame + 1]))
        if amplitude <= peak * 0.06:
            continue
        if not events or frame - events[-1][-1] > 7200:
            events.append([])
        events[-1].append(frame)
    if not 0 < peak < 1:
        raise ValueError(f"Expected unclipped audio, got peak {peak}: check Play and R")
    return events, threshold


def verify(samples, root: Path, listening: Path | None = None):
    events, threshold = detect(samples, root)
    if len(events) != 6:
        raise ValueError(f"Expected six cues, got {len(events)}: check Play and R")
    for i in [0, 1, 2, 4]:
        if len(events[i]) < 1000:
            raise ValueError(f"Bell {i + 1} too short: inspect the player output")
    # Aligned onset must preserve both ear gains. Only Full adds the further paths.
    def difference(a, b, start_ms, end_ms):
        def section(i):
            start = 2 * events[i][0]
            return samples[start + start_ms * 96:start + end_ms * 96]
        left, right = section(a), section(b)
        return math.sqrt(sum((x-y)**2 for x, y in zip(left, right, strict=True))
                         / max(sum(x*x for x in left), 1e-24))

    onset = max(difference(0, i, 0, 30) for i in (1, 2, 4))
    first, later = difference(0, 1, 35, 50), difference(1, 2, 54, 79)
    print(f"Relative difference from dry at onset {onset:.5f}, first tap {first:.5f}, further taps {later:.5f}")
    if onset > 0.02 or min(first, later) < 0.015:
        raise ValueError("Unexpected bell response: check dry gain, Pilot and Full selections")

    for i in [3, 5]:
        start = events[i][0]
        # East wall on the right, west on the left, office at the back.
        # Delay is relative to the direct arrival. Allow small pose differences.
        def energy(ms):
            a = start + round(ms * 48) - 80
            return [math.sqrt(sum(x * x for x in samples[2 * a + c:2 * (a + 160):2]))
                    for c in (0, 1)]

        east, west, office = map(energy, [34.6, 53.1, 63.7])
        print(f"Pulse {i + 1}, frame {start}, stereo energy norm east {east}, west {west}, office {office}")
        if west[0] <= 2 * west[1] or west[0] < threshold:
            raise ValueError("Missing west reflection: check final-leg stereo direction")
        if i == 3:
            if east[1] <= 2 * east[0] or min(office) <= threshold:
                raise ValueError("Missing east or office reflection: check initial panel poses")
            hard, opened = east[1], max(office)
        else:
            felt = energy(32.85)
            print(f"Covered east wall, felt response {felt}")
            if felt[1] <= max(2 * felt[0], threshold) or felt[1] >= hard * 0.5:
                raise ValueError("Expected a quieter right reflection: check the curtain material")
            if east[1] >= hard * 0.5 or max(office) >= opened * 0.1:
                raise ValueError("Old echoes survived: check the moving curtain and shutter")
    if listening is not None:
        strikes = [events[i][0] for i in (0, 1, 2, 4)]
        spacing = min(events[i+1][0] - events[i][0] for i in (0, 1, 2, 4))
        write_listening_set(samples, strikes, listening, spacing)


def write_listening_set(samples, starts, directory, spacing):
    """Align four captured bell strikes, match stereo energy and hide the comparison key."""
    rate = 48_000
    frames = min(int(rate * 0.75), spacing - rate // 50)
    if frames < rate // 2:
        raise ValueError("Bell attacks overlap: let the renderer finish starting up and repeat")
    clips = []
    for start in starts:
        clip = samples[2 * start:2 * (start + frames)]
        if len(clip) != 2 * frames:
            raise ValueError("Truncated bell: keep the game open until playback finishes")
        for i in range(rate // 100):
            for channel in (0, 1):
                clip[-2 * i - 1 - channel] *= i / (rate // 100)
        rms = math.sqrt(sum(x * x for x in clip) / (2 * frames))
        if not math.isfinite(rms) or rms == 0:
            raise ValueError("Incomplete bell: repeat the guided comparison from the starting position")
        clips.append([x / rms for x in clip])

    # Shared headroom after energy matching. No per-channel scaling or limiter.
    gain = 0.1 * 32767 / max(abs(x) for clip in clips for x in clip)
    pcm = [array("h", (round(x * gain) for x in clip)) for clip in clips]
    if sys.byteorder != "little":
        for clip in pcm:
            clip.byteswap()
    directory.mkdir()

    def render(name, order):
        with wave.open(str(directory / name), "wb") as output:
            output.setparams((2, 2, rate, 0, "NONE", ""))
            output.writeframes(bytes(rate))
            for index in order:
                output.writeframes(pcm[index].tobytes())
                output.writeframes(bytes(rate * 2))

    render("hall.wav", range(4))
    # One unscored trial against the cheaper single-tap control.
    a, b = random.sample([1, 2], 2)
    x = random.choice([a, b])
    render("listen.wav", [a, b, x])
    labels = ["Stock", "Pilot", "Full", "Felt"]
    match = "A" if x == a else "B"
    (directory / "answer.txt").write_text(f"A is {labels[a]}. B is {labels[b]}. X matches {match}.\n")
    print(f"Wrote level-matched bells and one blind A/B/X trial to {directory}")


def walk(samples, root):
    """A single ongoing loop follows the listener through the shutter."""
    if "panicked" in (root / "player.log").read_text(errors="replace"):
        raise ValueError("The station stopped: inspect the player log")
    markers = (root / "walk.bytes").read_text().splitlines()
    stages = ["hall", "office", "sealed", "reopened", "stopped"]
    peaks = {}
    for stage, size in zip(stages, markers, strict=True):
        end = int(size) // samples.itemsize
        window = samples[end - 134_400:end]  # Last 1.4 seconds of each stage.
        if len(window) != 134_400:
            raise ValueError(f"Truncated stage {stage}: check the monitor clock")
        peaks[stage] = max(map(abs, window))
    print("Walking loop peaks", peaks)
    if not all(1e-5 < peaks[k] < 1 for k in ("hall", "office", "reopened")):
        raise ValueError("Missing loop: check the office route and L key")
    if max(peaks["sealed"], peaks["stopped"]) > 1e-7:
        raise ValueError("Loop leaked into silence: check shutter closure and stop")


def ordinary(samples, root):
    """A missing surface must leave the dry bell and both pulses unchanged."""
    events, _ = detect(samples, root)
    bells = (0, 1, 2, 4)
    if len(events) != 6 or any(len(events[i]) < 1000 for i in bells):
        raise ValueError("Expected four bells and two pulses: check the missing wall fallback")
    starts = [event[0] for event in events]
    dry = samples[2 * starts[0]:2 * starts[0] + 20_000]
    power = sum(x * x for x in dry)
    for i in bells[1:]:
        bell = samples[2 * starts[i]:2 * starts[i] + len(dry)]
        if len(bell) != len(dry) or sum((x - y)**2 for x, y in zip(bell, dry)) > 0.02**2 * power:
            raise ValueError("Unexpected change in the bell: check ordinary playback")

    # Simulation time can catch up while the 900 ms bell is still ringing.
    # Subtract its measured tail at the same offset from an isolated strike.
    for i in (3, 5):
        start = starts[i]
        after = samples[2 * (start + 480):2 * (start + 7200)]
        if len(after) != 13440:
            raise ValueError("Truncated pulse: keep the player running until both pulses finish")
        offset = start - starts[i - 1]
        if offset < 43_200:
            isolated = next(
                (starts[j] for j in bells if starts[j + 1] - starts[j] >= offset + 7200), None
            )
            if isolated is None:
                raise ValueError("No isolated bell: let the renderer warm up and repeat")
            reference = 2 * (isolated + offset + 480)
            tail = samples[reference:reference + len(after)]
            residual = max(abs(x - y) for x, y in zip(after, tail, strict=True))
        else:
            residual = max(map(abs, after))
        if residual > 1e-7:
            raise ValueError("Echo after a dry pulse: check missing coverage fallback")


def pair_impulses(root, project):
    """Play identical Pilot and Full pulses on one tick at two positions."""
    sounds = root / "assets/sounds"
    for file in ("pilot.wav", "full.wav"):
        shutil.copyfile(sounds / "impulse.wav", sounds / file)
    for scene in (project, project["scenes"][0]):
        actors = {actor["name"]: actor for actor in scene["actors"]}
        lamp = next(c for c in actors["Signal lamp"]["components"] if c["component"] == "Place")
        lamp["placement"]["position"] = [0.8, 1.75, -1.5]
        script = next(
            strand for strand in actors["Bell"]["strands"]
            if strand["instructions"][0]["kind"].get("name") == "Compare the bell"
        )
        steps = script["instructions"]
        play = next(s["kind"] for s in steps if s["kind"]["type"] == "PlaySoundAt")
        pause = next(s["kind"] for s in steps if s["kind"]["type"] == "Wait")
        # Keep the message hat and reuse the existing instruction IDs in the copy.
        for i, target in enumerate(("Bell", "Signal lamp") * 3):
            for j, name in enumerate(("pilot.wav", "full.wav")):
                cue = deepcopy(play)
                cue["sound"]["value"] = "assets/sounds/" + name
                cue["target"]["value"] = target
                steps[i * 3 + 1 + j]["kind"] = cue
            steps[i * 3 + 3]["kind"] = pause
        del steps[19:]


def check_travel(samples, root):
    events, _ = detect(samples, root)
    if len(events) != 6:
        raise ValueError(f"Expected six impulse pairs, got {len(events)}: check mixer startup")
    delays = []
    exact = [0, 0]
    for i, event in enumerate(events):
        # The two direct arrivals precede every reflection at these positions.
        start = event[0]
        early = [frame - start for frame in event if frame - start < 960]
        distance = math.hypot(0.8, (1.9, 4.9)[i % 2])
        expected = math.ceil(distance * 48_000 / 343)
        # Two separate players can enter the mixer one frame apart.
        # Require two exact pairs at each position and bound every pair.
        if len(early) != 2 or abs(early[1] - expected) > 1:
            raise ValueError(f"Expected offsets 0 and {expected}, got {early[:5]}: check travel time")
        exact[i % 2] += early[1] == expected
        delays.append(early[1])
        left, right = samples[2 * start:2 * start + 2]
        at = 2 * (start + early[1])
        if abs(left - samples[at]) > 1e-7 or abs(right - samples[at + 1]) > 1e-7:
            raise ValueError("Direct gains differ: check duplicate panning and distance gain")
        near, far = (left, right) if i % 2 == 0 else (right, left)
        if near <= far:
            raise ValueError("Direct sound arrived on the wrong side: check the listener basis")
    print(f"Direct travel in frames at 48 kHz {delays}")
    if min(exact) < 2:
        raise ValueError("Repeated timing offset: check travel time and voice startup")


def check_recipients(log, lamp_id):
    log = re.sub(r"\x1b\[[0-9;]*m", "", log)
    answers = re.findall(r'hearing: .*?id=(\d+) .*?observer="([^"]+)" answer=(\w+)', log)
    lamp = [cue for cue, actor, answer in answers if actor == lamp_id and answer == "Heard"]
    denied = [cue for cue, actor, answer in answers if actor == "Player" and answer == "OutOfRange"]
    if len(answers) != 10 or len(lamp) != 6 or len(set(lamp)) != 6 or denied != lamp[2:]:
        raise ValueError("Unexpected recipient counts: check hearing debug logs and the lamp position")


def controls(capture, binary, game):
    """Exercise coverage loss and local hearing denial on disposable packs."""

    def hall(samples, root):
        events, _ = detect(samples, root)
        if len(events) != 6:
            raise ValueError(f"Expected six room cues, got {len(events)}: check warmup and the Hall preset")
        for i in [3, 5]:
            # The stock mono room response shares the direct pan throughout
            # and still rings beyond the longest permitted early arrival.
            start = events[i][0] * 2
            left, right = samples[start:start + 2]
            late = samples[start + 160 * 96:start + 240 * 96]
            if len(late) != 80 * 96 or max(map(abs, late)) < 1e-6:
                raise ValueError("No late room response: check Sfx reverb")
            tail = samples[start:start + 240 * 96]
            if max(abs(l * right - r * left) for l, r in zip(tail[::2], tail[1::2])) > 1e-7:
                raise ValueError("Extra arrivals in a stock room: check reverb admission")

    def gated(samples, root):
        events, _ = detect(samples, root)
        check_recipients((root / "player.log").read_text(errors="replace"), lamp_id)
        if len(events) != 2 or any(len(e) < 1000 for e in events):
            raise ValueError("Expected only stock and Pilot: check local hearing admission")
        after = samples[2 * (events[-1][0] + 50_400):]
        if len(after) < 96_000 * 5 or max(map(abs, after)) > 1e-7:
            raise ValueError("Unexpected audio after Pilot: check denied cues and their tails")

    capture(binary, "--acoustic-walk", project=game, check=walk)
    with tempfile.TemporaryDirectory(prefix="hall-controls-") as tmp:
        root = Path(tmp)
        shutil.copytree(game / "assets", root / "assets")
        profile = root / "assets/acoustics.json"
        original = profile.read_bytes()
        missing = json.loads(original)
        missing["surfaces"][0]["actor"] = "missing-wall"
        profile.write_text(json.dumps(missing))
        pack = root / "game.pack"
        shutil.copyfile(game / "game.pack", pack)
        capture(binary, "--acoustics", project=root, check=ordinary)
        print("Missing wall kept all six ordinary cues with no extra arrivals")
        profile.write_bytes(original)
        original_pack = pack.read_bytes()
        data = json.loads(original_pack)
        stock = data["project"]
        for world in (stock["world"], stock["scenes"][0]["world"]):
            world["soundscape"].update(
                reverb_buses=["Sfx"],
                reverb=dict(mix=0.35, size=0.6, decay=2.2, damping=0.4, excursion=0.25),
            )
        pack.write_text(json.dumps(data))
        capture(binary, "--acoustics", project=root, check=hall)
        print("Stock Hall reverb retained the direct pan throughout both pulse tails")
        data = json.loads(original_pack)
        project = data["project"]
        for scene in (project, project["scenes"][0]):
            # The lamp must hear all six events while the player hears just two.
            lamp = next(a for a in scene["actors"] if a["name"] == "Signal lamp")
            lamp_id = lamp["id"]
            place = next(c for c in lamp["components"] if c["component"] == "Place")
            place["placement"]["position"] = [-0.7, 1.75, 1.5]
            for cue in scene["world"]["soundscape"]["hearing"]:
                if cue["sound"].endswith(("/full.wav", "/impulse.wav")):
                    cue.update(player="Player", radius=0.2, caption="Out of range")
        pack.write_text(json.dumps(data))
        for server in ("integrated", "direct"):
            capture(binary, "--acoustics", project=root, server=server, check=gated)
            print(f"Lamp heard six cues. Denied Full cues and their derivatives stayed silent on {server}")
        data = json.loads(original_pack)
        pair_impulses(root, data["project"])
        pack.write_text(json.dumps(data))
        for server in ("integrated", "direct"):
            print(f"Paired impulses on {server}")
            capture(binary, "--acoustics", project=root, server=server, check=check_travel)
