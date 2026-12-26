"""Check a player's bell and targeted guard replies across a removable wall."""

from copy import deepcopy
import json
from statistics import median
from uuid import uuid4

from audio_game import instruction, levels, package, run, tone, value

TONES = ["bell", "west", "east", "bystander", "marker"]


def sound(name):
    return f"assets/sounds/{name}.wav"


def build(shell, root):
    run(shell, root,
        f'create-project name=Audio location="{root}" mode=ThreeD',
        "save-project", "close-project",
    )
    assets = root / "Audio/assets"
    (assets / "sounds").mkdir(exist_ok=True)
    for cycles, name in enumerate(TONES, 1):
        tone(root / "Audio" / sound(name), cycles)

    scene = next((assets / "scenes").glob("*.blockscene"))
    doc = json.loads(scene.read_bytes())
    camera = next(c["camera"] for c in doc["components"] if c["component"] == "Camera")
    camera.update(position=[0, 1, 4], look_at=[0, 1, 0])
    mix = next(c["soundscape"] for c in doc["components"] if c["component"] == "Soundscape")
    mix["hearing"] = [dict(sound=sound("bell"), player="Player", listeners=["west", "east"],
                           message="Ring", path="Direct", radius=12, caption="Bell")]
    player, wall = doc["actors"]
    player["components"] = [c for c in player["components"] if c["component"] != "Body"]

    def place(actor, name, x):
        actor["name"] = name
        parts = actor["components"]
        next(c["placement"] for c in parts if c["component"] == "Place")["position"] = [x, 1, 0]

    place(player, "Player", -4)
    place(wall, "Wall", 0)
    visual = next(c for c in wall["components"] if c["component"] == "Look")
    visual["visual"] = dict(shape="Sphere", radius=1, color="#3E4A5B")

    def play(name, target=None):
        opts = dict(sound=value(sound(name)), volume=value(100), pitch=value(1), loop=False, bus="Sfx")
        if target:
            return instruction("PlaySoundAt", target=value(target), **opts)
        return instruction("PlaySound", **opts)

    def strand(*steps):
        return dict(id=uuid4().hex, x=0, y=0, instructions=steps)

    for name, x in [("west", -3), ("east", 3), ("bystander", -3), ("A", -2), ("B", 2)]:
        actor = deepcopy(player)
        actor["id"] = uuid4().hex
        place(actor, name, x)
        if name in TONES:
            actor["strands"] = [strand(instruction("WhenMessage", name="Ring"), play(name))]
        doc["actors"].append(actor)

    def wait(seconds):
        return instruction("Wait", duration=value(seconds))

    steps = [instruction("WhenStarted"), wait(1)]
    for trial, target in enumerate(["A", "B", "B"]):
        if trial == 2:
            steps.extend([instruction("DeleteActor", target=value("Wall")), wait(0.5)])
        steps.extend([play("marker"), wait(0.4), play("bell", target), wait(0.8)])
    # A normal broadcast proves the bystander has a working strand and an audible reply.
    steps.extend([play("marker"), wait(0.4), instruction("Broadcast", name="Ring"), wait(0.8)])
    player["strands"] = [strand(*steps, play("marker"))]
    scene.write_text(json.dumps(doc), encoding="utf-8")
    return package(shell, root)


def verify(samples, mode):
    expected = [
        {"bell", "west"},
        {"east"},
        {"bell", "west", "east"},
        {"west", "east", "bystander"},
    ]
    for channel in (samples[::2], samples[1::2]):
        bands = {name: levels(channel, cycles) for cycles, name in enumerate(TONES, 1)}
        marks = []
        for i, level in enumerate(bands.pop("marker")):
            if level > 0.20 and (not marks or i > marks[-1] + 60):
                marks.append(i)
        if len(marks) != len(expected) + 1:
            raise ValueError(f"Missing trial markers in {mode}: check the monitor and game log")
        for start, stop, want in zip(marks[:-1], marks[1:], expected, strict=True):
            for name, band in bands.items():
                # Each other voice can leak into this band at its two partial windows.
                block = band[start + 40:stop - 3]
                spill = 2 * len(want - {name})
                audible = sum(x > 0.001 for x in block)
                if name not in want:
                    if audible > spill:
                        raise ValueError(f"Unexpected {mode} {name}: check the route for {sorted(want)}")
                    continue
                # A 100 ms tone has 29 or 30 complete windows at its own gain.
                level = median(x for x in block if x > 0.001) if audible else 0.0
                if name == "bell":
                    if not 0.001 < level < 0.08:
                        raise ValueError(f"Wrong positional gain {level}: check the bell and camera")
                else:
                    level = 0.25
                clean = sum(abs(x - level) < 0.0001 for x in block)
                if not 29 - spill <= clean <= 31 or not 29 <= audible <= 31 + spill:
                    raise ValueError(
                        f"Wrong {mode} {name} signal ({clean} clean, {audible} audible): "
                        f"check gain and duration for {sorted(want)}"
                    )
    print(f"Verified {mode} bell, targeting across a wall and the broadcast control")
