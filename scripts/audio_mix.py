"""Check three cue mixes and eight layered machine loops in the editor and Linux player."""

import json
import re
import shutil
import struct
import wave

from audio_game import instruction, package, value


def prepare(root, project):
    out = root / "Pumps"
    if any(f.is_symlink() for f in project.rglob("*")):
        raise ValueError("Linked test project: regenerate the Pumps fixture")
    shutil.copytree(project, out)
    stereo = "assets/sounds/pair.wav"
    mono = "assets/sounds/centred.wav"
    # One 20 ms cue in the middle of a one-second signal has opposite polarity.
    with wave.open(str(out / stereo), "wb") as wav:
        wav.setparams((2, 2, 48000, 48000, "NONE", ""))
        same = struct.pack("<hh", 4096, 4096) * 23520
        wav.writeframes(same + struct.pack("<hh", 4096, -4096) * 960 + same)
    with wave.open(str(out / mono), "wb") as wav:
        wav.setparams((1, 2, 48000, 48000, "NONE", ""))
        wav.writeframes(struct.pack("<h", 4096) * 48000)
    scene = next((out / "assets/scenes").glob("*.blockscene"))
    data = json.loads(scene.read_bytes())
    actor, other = data["actors"]
    mix = next(c["soundscape"] for c in data["components"] if c["component"] == "Soundscape")
    mix["occlusion"] = dict(enabled=True)
    steps = [instruction("WhenStarted")]
    for path, positional in [(stereo, False), (stereo, True), (mono, True)]:
        opts = dict(sound=value(path), volume=value(50), pitch=value(1), loop=False, bus="Sfx")
        steps.append(instruction("Wait", duration=value(1.5)))
        if positional:
            steps.append(instruction("PlaySoundAt", target=value(actor["name"]), **opts))
        else:
            steps.append(instruction("PlaySound", **opts))
    # Four sounds per actor share one direct path. Stopping A leaves four at B.
    steps.append(instruction("Wait", duration=value(1.5)))
    for pump in [actor, other]:
        for i in range(4):
            steps.append(instruction(
                "PlaySoundAt", target=value(pump["name"]), sound=value("assets/sounds/hum.wav"),
                volume=value(10), pitch=value(1 + i * 0.25), loop=True, bus="Sfx",
            ))
    steps.extend([
        instruction("Wait", duration=value(1.5)),
        instruction("StopEmitterSound", target=value(actor["name"]), sound=value("")),
        instruction("Wait", duration=value(1.5)),
        instruction("StopSound", sound=value("")),
    ])
    actor["strands"][0]["instructions"] = steps
    scene.write_text(json.dumps(data), encoding="utf-8")
    return out


def verify(samples, mode):
    left, right = samples[::2], samples[1::2]
    active = [i for i, (l, r) in enumerate(zip(left, right)) if max(abs(l), abs(r)) > 0.001]
    starts = [i for i, prev in zip(active, [-48000] + active) if i - prev > 2400]
    levels = [0.0625, 0.125 * (1 - 250 / 900), 0.0625 * (1 - 250 / 900)]
    if len(starts) != 4:
        raise ValueError(f"Found {len(starts)} onsets: check the three cues and the loop bank")
    for play, (start, gain) in enumerate(zip(starts, levels)):
        end = start + 48000
        if end >= len(left):
            raise ValueError("Missing cue samples: check the test duration")
        for i in range(64, 48000 - 64):
            if abs(abs(i - 24000) - 480) < 64:
                continue
            cue = abs(i - 24000) < 480
            if play == 0:
                expected = (gain, -gain if cue else gain)
            elif play == 1 and cue:
                expected = (0, 0)
            else:
                expected = (gain, gain / 2)
            actual = (left[start + i], right[start + i])
            if any(abs(a - b) > 0.0002 for a, b in zip(actual, expected)):
                raise ValueError(f"Voice {play} at {i} gave {actual}: check source sum and pan against {expected}")
    print(f"Verified {mode} stereo cue, positional cancellation and mono replacement")


def probes(root, mode):
    log = root / ("editor.log" if mode == "editor" else "player.log")
    plain = re.sub(r"\x1b\[[0-9;]*m", "", log.read_text(errors="replace"))
    rows = re.findall(r"sources=(\d+) solves=(\d+) rays=(\d+)", plain)
    if not rows:
        raise ValueError("Missing path diagnostics: build the matching player with debug tracing")
    counts = [tuple(map(int, row)) for row in rows]
    for expected in [(8, 2, 2), (4, 1, 1)]:
        if counts.count(expected) < 3:
            raise ValueError(f"Expected {expected} in {set(counts)}: check per-probe path reuse on {mode}")
    print(f"Verified {mode} eight voices on two paths, then four on one")


def check(capture, shell, root, project):
    scene = prepare(root, project)
    launcher = package(shell, root, "Pumps")
    def check_mode(mode):
        def inspect(samples, logs):
            verify(samples, mode)
            probes(logs, mode)
        return inspect

    for server in ("integrated", "direct"):
        capture(launcher, "--game", server=server, check=check_mode(server))
    capture(shell.with_name("blockloom"), "--pumps", project=scene, check=check_mode("editor"))
