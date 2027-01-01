#!/usr/bin/env python3
"""Makes the long drop: a ledge over a hole, a lantern already falling, and
you, who may hold on or let go.

    just relativity-plugin
    python3 plugins/relativity/samples/freefall/setup.py ~/Blockloom/projects

A second scene from the same parts with other units: signals at 60, a hole of
30. From the ledge the lantern's light fades and its clock never quite gets
to the end. Let go and your own clock runs on at a second a second until the
horizon, where what this covers ends.
"""

import sys
from math import acos, sin, sqrt
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from flight import *  # noqa: E402,F403

LIGHT, HOLE, HIGH = 60, 30, 180
# A fall from rest lasts this long by the one who falls: a cycloid's share.
ANGLE = acos(2 * HOLE / HIGH - 1)
FALL = HIGH / 2 * sqrt(HIGH / HOLE) / LIGHT * (ANGLE + sin(ANGLE))


def main():
    game = Game("The long drop", sys.argv[1:])
    sh = game.sh
    game.install()
    space(game, signal_speed=LIGHT, model="hole", hole_size=HOLE, edge=1200, reach=14, slow=0.05, slot="long-drop", grid=True,
          seed=7, keeps=40)
    me = ship(game, (HIGH, 0, 0), name="You", thrust=90, yaw=90)
    ledge = game.actor("Ledge", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.2, 0.2]}, (HIGH, -4, -6), visible=False)
    part(game, ledge, "place", name="Ledge", pulse=1)
    seen(game, "Ledge slab", ledge, (HIGH, -3, 0), (7, 0.8, 16), "#8D97B5", stripes=True)
    seen(game, "Ledge lamp", ledge, (HIGH + 2, 1.4, -6), (1.4, 1.4, 1.4), "#7FE0FF", shape="Sphere", glow=8, blink=1, lit=0.5)
    lantern = game.actor("Lantern", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.2, 0.2]}, (HIGH - 24, 3, 4), visible=False)
    part(game, lantern, "place", name="Lantern", moves="falls", pulse=0.5, known=5)
    seen(game, "Lantern light", lantern, (HIGH - 24, 3, 4), (3, 3, 3), "#FFC76A", shape="Sphere", glow=6, blink=1, lit=0.6)
    # Something below on a free round, and something past the hole.
    ring = game.actor("Skimmer", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.2, 0.2]}, (0, 0, 110), visible=False)
    part(game, ring, "place", name="Skimmer", moves="circles")
    seen(game, "Skimmer hull", ring, (0, 0, 110), (10, 3, 5), "#E56BD0", stripes=True, glow=1.5)

    game.look((HIGH + 20, 10, 24), (0, 0, 0))
    game.clear_starters()
    w = flight_screen()
    for name, text, tip in (("fall", "Let go", "F"), ("hold", "Hold on", "H"), ("replay", "Replay", "R"), ("again", "Start again", "B")):
        w.append(key(name, text, "bar", 0, tip=tip))
    sh("set-interface", document=document(w))
    game.variables("throttle", "was flying", "ahead", "right", "up", "before", "pulses", *SCREEN)
    fly(game, me)

    start = "The lantern is falling. Watch it from here, or let go."
    game.strand(ledge, {"type": "WhenStarted"}, put("note", ""), put("pulses", 0), put("why", start), forever(
        *readings("Lantern"),
        put("weight", join("Depth ", tenth(read("ship_depth"), 2), " of the hole's size.  Weight ", tenth(read("ship_weight")),
                           ".  Lantern pulses ", var("pulses"))),
        put("note", read("trip_message")), *feed(), wait(0.1)))
    game.strand(ledge, when("when_pulse", "pulse", "Lantern"), add("pulses", 1), column=1)
    game.strand(ledge, when("when_trip_ended", "trip_ended", "horizon"),
                put("why", join("You reached the horizon after ", tenth(read("own_clock", ""), 2), " s of your own.")), column=1)

    def control(button, key_, *body):
        for hat in press(button, key_):
            game.strand(ledge, hat, *body, column=2)

    control("fall", "f", do("ship_coast"), wait(0.05), check(op("Eq", read("ship_doing"), "falling free"),
            put("why", "Falling free. You weigh nothing, and your clock runs as it always did.")))
    control("hold", "h", do("ship_hold"), wait(0.05), check(op("Eq", read("trip_ended"), ""),
            put("why", "Holding still here presses you down, and your clock falls behind.")))
    control("replay", "r", check(yes(read("trip_replaying")), do("trip_end_replay"), other=[do("trip_replay")]))
    control("again", "b", do("trip_restart"), put("pulses", 0), put("why", start))

    def test(name, *body):
        game.strand(ledge, {"type": "WhenTestRuns", "name": name}, *body, verb("pass_test"), column=3)

    near = lambda a, b, off: op("Lt", op("Math", "Abs", op("Sub", a, b)), off)
    test("a fall weighs nothing and ends on time by its own clock",
         wait(0.5), put("before", read("own_clock", "")), do("ship_coast"), wait(1),
         expect(op("Eq", read("ship_weight"), 0), "nothing presses"),
         {"type": "WaitUntil", "condition": op("Eq", read("trip_ended"), "horizon")},
         expect(near(op("Sub", read("own_clock", ""), var("before")), FALL, 0.05),
                join("it took ", op("Sub", read("own_clock", ""), var("before")), f" and not {FALL:.3f}")),
         expect(near(read("ship_depth"), 1, 0.0001), "it ends at the horizon"))
    test("from the ledge the lantern fades and never gets in",
         wait(17), expect(op("Lt", read("clock_in_light", "Lantern"), read("own_clock", "Lantern")), "its light is old"),
         expect(op("Lt", read("light_shift", "Lantern"), 0.1), join("it reddened to ", read("light_shift", "Lantern"))),
         expect(op("Gt", read("light_shift", "Lantern"), 0), "it is still seen"),
         expect(near(read("ship_depth"), HIGH / HOLE, 0.001), "the ship held on"))
    game.done()


if __name__ == "__main__":
    main()
