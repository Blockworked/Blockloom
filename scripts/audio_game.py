"""Build and check a Linux player with test pulses, a captioned cue and an ordinary effect."""

import array
import cmath
import json
import math
import os
from pathlib import Path
import struct
import subprocess
from uuid import uuid4
import wave


def run(shell: Path, root: Path, *lines):
    env = dict(
        os.environ,
        BLOCKLOOM_DATA_DIR=str(root / "editor"),
        XDG_CONFIG_HOME=str(root / "config"),
        XDG_DATA_HOME=str(root / "share"),
        XDG_CACHE_HOME=str(root / "cache"),
    )

    out = subprocess.run(
        [shell, "--no-state"], env=env, input="\n".join([*lines, "exit", ""]),
        capture_output=True, text=True, timeout=360,
    )
    replies = [json.loads(line) for line in out.stdout.splitlines()]
    for reply in replies:
        if not reply["ok"]:
            raise ValueError(reply["error"])
    if len(replies) != len(lines) or out.returncode:
        raise ValueError(f"Could not build the fixture: check the shell and runtime {out.stderr[-500:]}")


def instruction(kind, **slots):
    return {"id": uuid4().hex, "kind": {"type": kind, **slots}}


def value(v):
    return {"kind": "Text" if isinstance(v, str) else "Number", "value": v}


def tone(path, cycles):
    with wave.open(str(path), "wb") as wav:
        wav.setparams((1, 2, 48000, 4800, "NONE", ""))
        period = b"".join(
            struct.pack("<h", round(8192 * math.sin(math.tau * cycles * i / 160)))
            for i in range(160)
        )
        wav.writeframes(period * 30)


def levels(channel, cycles):
    # Each 160-frame window contains an integer number of tone periods.
    basis = [cmath.exp(-1j * math.tau * cycles * i / 160) / 80 for i in range(160)]
    return [
        abs(sum(x * w for x, w in zip(channel[i:i + 160], basis)))
        for i in range(0, len(channel) - 159, 160)
    ]


def package(shell, root, name="Audio"):
    run(shell, root,
        f'open-project path="{root / name}"',
        f'build-game path="{root / "Game"}" fast=true',
        "close-project",
    )
    launcher = next((root / "Game").glob(f"*/{name}"))
    if not (launcher.parent / "game/.blockloom/build/libblockloom_logic.so").is_file():
        raise ValueError("Missing native logic: install the project Rust toolchain")
    return launcher


def build(shell: Path, root: Path):
    assets = root / "Audio/assets"
    sound = "assets/sounds/Click/Click-1.wav"
    run(shell, root,
        f'create-project name=Audio location="{root}" mode=TwoD',
        "bake-sound-effects name=Click preset=landing seed=39",
        "save-project",
        "close-project",
    )
    scene = next((assets / "scenes").glob("*.blockscene"))
    doc = json.loads(scene.read_bytes())
    mix = next(c["soundscape"] for c in doc["components"] if c["component"] == "Soundscape")
    mix["strict_emitters"] = True
    mix["hearing"] = [dict(sound=sound, player="Player", listeners=["Ground"], message="Ring",
                           path="Direct", caption="Switch", radius=840)]
    mix["score"] = dict(base="assets/sounds/base.wav", layer="assets/sounds/layer.wav",
                        bpm=120, beats_per_bar=4, fade_ms=0, intensity=0)
    for stem, pulse in [("base", (4096, 0)), ("layer", (0, 2048))]:
        with wave.open(str(root / "Audio" / mix["score"][stem]), "wb") as wav:
            wav.setparams((2, 2, 48000, 96000, "NONE", ""))
            wav.writeframes((struct.pack("<hh", *pulse) * 64 + bytes(4 * (24000 - 64))) * 4)

    clip = dict(sound=value(sound), volume=value(50), pitch=value(1), loop=False, bus="Sfx")
    steps = [
        instruction("WhenStarted"),
        instruction("Wait", duration=value(0.7)),
        instruction("SetScoreIntensity", intensity=value(100)),
        instruction("Wait", duration=value(0.7)),
        instruction("PlaySoundAt", target=value("Player"), **clip),
        instruction("Wait", duration=value(1.2)),
        instruction("PlaySound", **clip),
    ]
    player = next(a for a in doc["actors"] if a["name"] == "Player")
    player["strands"] = [dict(id=uuid4().hex, x=0, y=0, instructions=steps)]
    scene.write_text(json.dumps(doc), encoding="utf-8")
    return package(shell, root), root / "Audio" / sound


def verify(samples, source):
    left, right = samples[::2], samples[1::2]
    base = next((i for i, x in enumerate(left) if x), None)
    layer = next((i for i, x in enumerate(right) if x), None)
    if base is None or layer is None or len(left) - base < 240000:
        raise ValueError("Missing score output: check the private display and the player log")
    if (layer - base) % 24000 or not 0 < layer - base <= 96000:
        raise ValueError("Unexpected layer onset: check the intensity block and beat alignment")
    # The monitor outlives the player. End at its last non-silent sample.
    end = next(i + 1 for i in reversed(range(len(left))) if left[i] or right[i])
    if len(left) - end > 48000:
        raise ValueError("Score ended during playback: check the player log")
    # Remove the known impulses before comparing overlapping effects.
    for start in range(base, end, 24000):
        for i in range(start, min(start + 64, end)):
            left[i] -= 0.0625
            if i >= layer:
                right[i] -= 0.03125
    with wave.open(str(source)) as wav:
        pcm = array.array("h", wav.readframes(wav.getnframes()))
        clip = array.array("f", (v / 65536 for v in pcm))
    frame = left.tobytes().find(clip.tobytes())
    offset = frame // left.itemsize
    if frame < 0 or frame % left.itemsize or right[offset:offset + len(clip)] != clip:
        raise ValueError("Changed or truncated global effect: verify both output channels")
    if any(left[offset + len(clip):]) or any(right[offset + len(clip):]):
        raise ValueError("Unexpected output after the effect: check beat timing and dropped buffers")
    active = [i for i in range(offset) if left[i] or right[i]]
    if not active or active[-1] - active[0] >= len(clip) or active[0] < layer:
        raise ValueError("Unexpected audio before the global effect: check the positional cue")
    if not all(max(map(abs, channel[active[0]:active[-1]])) > 0.1 for channel in [left, right]):
        raise ValueError("Missing positional effect: check the listener and hearing rule")
    print(f"Verified {len(range(base, end, 24000))} beats, layer entry on beat "
          f"{1 + (layer - base) // 24000}, a positional cue and {len(clip)} baked stereo frames")
