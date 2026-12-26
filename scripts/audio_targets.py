"""Compare a disappearing 3D source with a live source and an explicit UI click."""

import json
from statistics import median
from uuid import uuid4

from audio_game import instruction, levels, package, run, tone, value

CLICK = "assets/sounds/ui.wav"
TRAP = "assets/sounds/trap.wav"
TRIALS = 30


def build(shell, root, strict, view):
    run(shell, root,
        f'create-project name=Audio location="{root}" mode=ThreeD',
        "save-project", "close-project",
    )
    assets = root / "Audio/assets"
    (assets / "sounds").mkdir(exist_ok=True)
    tone(root / "Audio" / CLICK, 4)
    tone(root / "Audio" / TRAP, 1)

    scene = next((assets / "scenes").glob("*.blockscene"))
    doc = json.loads(scene.read_bytes())
    camera = next(c["camera"] for c in doc["components"] if c["component"] == "Camera")
    camera.update(position=[0, 1, 4], look_at=[0, 1, 8 if view == "reverse" else 0])
    mix = next(c["soundscape"] for c in doc["components"] if c["component"] == "Soundscape")
    mix["strict_emitters"] = strict
    x, y, z = 4, 1, -15 if view == "far" else 2
    controller, trap = doc["actors"]
    for actor, name, position in [(controller, "Controller", [-1, 1, 0]), (trap, "Trap", [x, y, z])]:
        actor["name"] = name
        parts = actor["components"] = [c for c in actor["components"] if c["component"] != "Body"]
        next(c["placement"] for c in parts if c["component"] == "Place")["position"] = position

    def play(path, follow=False, loop=False):
        opts = dict(sound=value(path), volume=value(100), pitch=value(1), loop=loop, bus="Sfx")
        if follow:
            return instruction("PlaySoundAt", target=value("Trap"), **opts)
        return instruction("PlaySound", **opts)

    def wait(seconds=0.3):
        return instruction("Wait", duration=value(seconds))

    steps = [
        instruction("WhenStarted"), wait(1),
        play(CLICK), wait(), play(TRAP), wait(), play(TRAP, follow=True), wait(),
        instruction("Repeat", count=value(TRIALS), body=[
            play(CLICK), play(TRAP, follow=True, loop=True),
            instruction("DeleteActor", target=value("Trap")),
            instruction("CreateActor", name=value("Trap"), x=value(x), y=value(y), z=value(z)),
            wait(0.24), instruction("StopSound", sound=value(TRAP)),
        ]),
        wait(), play(TRAP, follow=True), wait(),
        play(TRAP, follow=True, loop=True), wait(0.16),
        instruction("DeleteActor", target=value("Trap")), wait(0.48), play(CLICK),
    ]
    controller["strands"] = [dict(id=uuid4().hex, x=0, y=0, instructions=steps)]
    scene.write_text(json.dumps(doc), encoding="utf-8")
    return package(shell, root)


def verify(samples, strict, view, server):
    gains = []
    for channel in (samples[::2], samples[1::2]):
        click = levels(channel, 4)
        trap = levels(channel, 1)
        groups = []
        for i, level in enumerate(click):
            if level > 0.19:
                if not groups or i - groups[-1][-1] > 4:
                    groups.append([])
                groups[-1].append(i)
        if len(groups) != TRIALS + 2 or any(len(g) < 27 for g in groups):
            raise ValueError("Missing UI clicks: check the player frame rate and available output time")
        for group in groups[1:-1]:
            # Two independent players can start in adjacent output buffers.
            for i in group[11:-5]:
                if abs(click[i] - 0.25) > 0.0001 or abs(trap[i] - (0 if strict else 0.25)) > 0.0001:
                    raise ValueError(f"Wrong mix at frame {160 * i}: check actor binding and gain")
        control = trap[groups[0][-1] + 2:groups[1][0] - 2]
        full = [i for i, level in enumerate(control) if abs(level - 0.25) < 0.0001]
        if len(full) < 25:
            raise ValueError("Missing centered control: check the warm-up recording")
        following = [v for v in control[full[-1] + 5:] if v > 0.00003]
        later = [v for v in trap[groups[-2][-1] + 2:groups[-1][0] - 2] if v > 0.00003]
        if len(following) < 25 or len(later) < 50 or not 0 < median(following) < 0.1:
            raise ValueError("Missing positional control: check the camera, target and distance")
        if abs(median(later[-27:]) - median(following)) > 0.00001:
            raise ValueError("Wrong source after replacement: check the new actor's binding")
        before = trap[groups[-1][0] - 20:groups[-1][0] - 2]
        if max(before) > 0.00001 or any(channel[(groups[-1][-1] + 3) * 160:]):
            raise ValueError("Orphaned loop: check removal of a previously playing actor")
        gains.append(median(following))
    left, right = gains
    if (view == "near" and left >= right) or (view == "reverse" and right >= left):
        raise ValueError("Unexpected pan: check the listener orientation")
    if view == "far" and max(gains) >= 0.001:
        raise ValueError("Unexpected far gain: check distance attenuation")
    print(f"Verified {TRIALS} replacements, {server}, {view}, strict={strict}, positional gains {gains}")
