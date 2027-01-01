#!/usr/bin/env python3
"""Makes the round trip: leave a friend, go down to the hole, come back.

    just relativity-plugin
    python3 plugins/relativity/samples/voyage/setup.py ~/Blockloom/projects

Mara stays at the station with a clock, a garden, a mill and a lamp, each
running on the station's time. The ship is yours. Nothing here sets a clock:
what both read at the end comes from the way you flew.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from flight import *  # noqa: E402,F403

LIGHT, HOLE, THRUST = 25, 12, 120
HOME = (240, 0, 0)
DOCK = (240, 1.5, 12)


def here(x, y, z):
    return (HOME[0] + x, HOME[1] + y, HOME[2] + z)


def main():
    game = Game("There and back", sys.argv[1:])
    sh = game.sh
    game.install()
    space(game, signal_speed=LIGHT, model="hole", hole_size=HOLE, edge=1500, reach=16, slow=0.08, slot="there-and-back")
    me = ship(game, DOCK, name="Ship", thrust=THRUST)

    station = game.actor("Station", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.2, 0.2]}, HOME, visible=False)
    part(game, station, "place", name="Station", pulse=2)

    def runs(name, kind, **more):
        at = game.actor(f"{name} clockwork", {"shape": "Cuboid", "color": "#39415A", "size": [0.1, 0.1, 0.1]}, here(0, -3, 0), visible=False)
        part(game, at, "process", name=name, on=station, kind=kind, **more)
        return at

    stages = lambda *pairs: [{"name": n, "seconds": s} for n, s in pairs]
    garden = runs("Garden", "grows", stages=stages(("seed", 25), ("sprout", 35), ("bush", 40), ("ripe", 0)))
    day = runs("Mara", "repeats", stages=stages(("tending the garden", 20), ("minding the mill", 20), ("reading the clock", 15)))
    mill = runs("Mill", "makes", seconds=10, most=16)
    cell = runs("Lamp cell", "drains", seconds=110, most=100)
    hand = runs("Clock hand", "repeats", stages=stages(*[(f"{i}", 1) for i in range(8)]))

    look = lambda name, *args, **more: seen(game, name, station, *args, **more)
    look("Deck", here(0, -2, -2), (18, 0.6, 11), "#5D6784", stripes=False)
    look("Tower", here(7, 3.6, -5), (1.6, 11, 1.6), "#C8CFDF", stripes=True)
    look("Beacon", here(7, 10, -5), (1.6, 1.6, 1.6), "#FF6A4D", shape="Sphere", glow=14, blink=2, lit=0.35)
    look("Dial", here(0, 3.4, -6.2), (7.6, 7.6, 0.2), "#27407A")
    around = [(0, 3), (2.1, 2.1), (3, 0), (2.1, -2.1), (0, -3), (-2.1, -2.1), (-3, 0), (-2.1, 2.1)]
    look("Dial hand", here(0, 3.4, -5.9), (1, 1, 1), "#FFE08A", shape="Sphere", glow=8, follows=hand,
         spots=[{"x": x, "y": y, "z": 0} for x, y in around])
    look("Bed", here(-6, -1.5, -2), (3.4, 0.5, 3.4), "#6B4A35")
    plant = look("Plant", here(-6, 0.05, -2), (2.6, 2.6, 2.6), "#9C7A4D", shape="Sphere", follows=garden, grows=True,
                 colors=["#9C7A4D", "#8BD36B", "#2F9E4F", "#F2557A"])
    look("Mara", here(0, -0.8, 0.6), (0.9, 1.9, 0.9), "#F4C38A", shape="Capsule", glow=1.3, follows=day,
         spots=[{"x": -3.4, "y": 0, "z": 0}, {"x": 3.0, "y": 0, "z": 0.4}, {"x": 0, "y": 0, "z": -3.4}])
    look("Mill house", here(5.2, -0.4, 0.4), (1.8, 2.6, 1.8), "#7C5BD9")
    stack = look("Stack", here(5.2, 1.6, -2.4), (1.4, 6.4, 1.4), "#E8A33D", follows=mill, grows=True)
    lamp = look("Lamp", here(-2.5, 0.2, 2.6), (0.9, 0.9, 0.9), "#FFF1B0", shape="Sphere", follows=cell,
                colors=["#FFF1B0", "#A65A1E", "#15161C"], glow=5)

    # Two marks far from home: one behind the hole, one on a free round of it.
    far = game.actor("Old light", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.2, 0.2]}, (-170, 26, -20), visible=False)
    part(game, far, "place", name="Old light", known=4)
    seen(game, "Old light spire", far, (-170, 26, -20), (9, 40, 9), "#5CE1C6", stripes=True, glow=2)
    moon = game.actor("Drifter", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.2, 0.2]}, (0, 0, 70), visible=False)
    part(game, moon, "place", name="Drifter", moves="circles")
    seen(game, "Drifter rock", moon, (0, 0, 70), (7, 7, 7), "#D98B5F", shape="Sphere", stripes=True)

    game.look(here(0, 10, 34), HOME)
    game.clear_starters()
    extra = [words("home title", "notes", text="At the station", tall=13, color=SOFT, shown="home"),
             key("pick", "Pick the garden", "notes", 332, shown="home", tip="G"),
             key("crates", "Take the mill's crates", "notes", 332, shown="home", tip="C"),
             key("charge", "Charge the lamp", "notes", 332, shown="home", tip="V")]
    w = flight_screen(extra)
    for name, text, tip in (("down", "Fly me down", "J"), ("home", "Fly me home", "U"), ("hold", "Hold still", "H"),
                            ("fall", "Let go", "F"), ("hail", "Hail Mara", "M"), ("save", "Save", "K"), ("open", "Open", "L"),
                            ("replay", "Replay", "R"), ("again", "Start again", "B")):
        w.append(key(name, text, "bar", 0, tip=tip))
    sh("set-interface", document=document(w))
    game.variables("throttle", "was flying", "ahead", "right", "up", "home", "before", "after", *SCREEN)

    fly(game, me)
    blocks(game, me, station, dict(plant=plant, stack=stack, lamp=lamp))
    tests(game, station)
    game.done()


def blocks(game, me, station, things):
    depth = op("Mul", read("ship_depth"), HOLE)
    game.strand(station, {"type": "WhenStarted"}, put("note", ""), put("why", "Mara stays. You go. Both clocks read 0 now."), forever(
        *readings("Station"),
        put("weight", join("Depth ", tenth(read("ship_depth"), 2), " of the hole's size.  Weight ", tenth(read("ship_weight")))),
        put("home", read("is_with", "Station")),
        check(yes(var("home")), put("place clock", join("Mara's clock  ", tenth(read("own_clock", "Station")), " s, right here"))),
        # Said once: a return's words are already on the card.
        put("note", read("trip_message")), check(op("Eq", var("note"), var("why")), put("note", "")),
        *feed(), wait(0.1)))

    # Up close the actors show what the light shows from afar.
    grow = lambda share: {"type": "SetScale", "factor": op("Add", 0.15, op("Mul", 0.85, share))}
    plant = things["plant"]
    game.strand(plant, {"type": "WhenStarted"}, forever(
        check(op("Eq", read("stage_of", "Garden"), "seed"), grow(op("Div", read("part_of", "Garden"), 3))),
        check(op("Eq", read("stage_of", "Garden"), "sprout"), grow(op("Div", op("Add", 1, read("part_of", "Garden")), 3))),
        check(op("Eq", read("stage_of", "Garden"), "bush"), grow(op("Div", op("Add", 2, read("part_of", "Garden")), 3))),
        check(op("Eq", read("stage_of", "Garden"), "ripe"), grow(1)), wait(0.2)))
    for stage, color in zip(("seed", "sprout", "bush", "ripe"), ("#9C7A4D", "#8BD36B", "#2F9E4F", "#F2557A")):
        game.strand(plant, when("when_stage", "stage", "Garden", stage), {"type": "SetColor", "color": slot(color)}, column=1)
    game.strand(things["stack"], {"type": "WhenStarted"}, forever(grow(op("Div", read("amount_in", "Mill"), 16)), wait(0.2)))
    for stage, color in zip(("charged", "low", "empty"), ("#FFF1B0", "#A65A1E", "#15161C")):
        game.strand(things["lamp"], when("when_stage", "stage", "Lamp cell", stage), {"type": "SetColor", "color": slot(color)})

    game.strand(station, when("when_ship_met", "ship_met", "Station"), put("why", read("why_clocks", "Station")), column=1)
    game.strand(station, when("when_ship_left", "ship_left", "Station"),
                put("why", "Away. What you see of the station is old light: it isn't the station as it is."), column=1)
    game.strand(station, when("when_signal", "signal", "Station"),
                do("send_signal", join("Mara at ", tenth(read("own_clock", "Station")), " s: the garden is at ", read("stage_of", "Garden")), "Station", ""), column=1)
    game.strand(station, when("when_signal", "signal", "Ship"), put("why", read("last_signal", "")), column=1)

    # An autopilot out of the same blocks the keys use. It flies along the
    # line from the hole to the dock: stops once stopping takes all that's left.
    def pilot(message, yaw, pitch, *steps):
        game.strand(me, {"type": "WhenMessage", "name": message}, do("ship_point", yaw, pitch), *steps, column=2)

    until = lambda condition: {"type": "WaitUntil", "condition": condition}
    from math import atan2, degrees, hypot
    out = (degrees(atan2(-DOCK[0], -DOCK[2])) % 360, degrees(atan2(DOCK[1], hypot(DOCK[0], DOCK[2]))))
    level = hypot(hypot(DOCK[0], DOCK[1]), DOCK[2])
    pilot("go down", (out[0] + 180) % 360, -out[1],
          do("ship_fly", 1, 0, 0), until(op("Gt", read("ship_speed"), 0.55)), do("ship_coast"),
          until(op("Lt", op("Sub", depth, 15), stop_gap(70, LIGHT))), do("ship_hold"),
          # The pull makes the first stop short. Once still, drop the rest.
          until(op("Lt", read("ship_speed"), 0.01)), do("ship_coast"),
          until(op("Lt", op("Sub", depth, 14.5), stop_gap(70, LIGHT))), do("ship_hold"),
          do("ship_point", *out))
    pilot("go home", out[0], out[1],
          do("ship_fly", 1, 0, 0), until(op("Or", op("Gt", read("ship_speed"), 0.95), op("Gt", depth, 120))), do("ship_coast"),
          until(op("Lt", op("Sub", level - 1.5, depth), stop_gap(THRUST, LIGHT))), do("ship_hold"),
          do("ship_point", 0, 0))

    def control(button, key_, *body):
        for hat in press(button, key_):
            game.strand(station, hat, *body, column=2)

    control("down", "j", say("go down"))
    control("home", "u", say("go home"))
    control("hold", "h", do("ship_hold"))
    control("fall", "f", do("ship_coast"))
    control("hail", "m", do("send_signal", "How are you?", "", "Station"))
    control("save", "k", do("trip_save", ""))
    control("open", "l", do("trip_load", ""))
    control("replay", "r", check(yes(read("trip_replaying")), do("trip_end_replay"), other=[do("trip_replay")]))
    control("again", "b", do("trip_restart"), put("why", "Mara stays. You go. Both clocks read 0 now."))
    control("pick", "g", do("take_from", "Garden"))
    control("crates", "c", do("take_from", "Mill"))
    control("charge", "v", do("take_from", "Lamp cell"))


def tests(game, on):
    """Each flies for real, through the blocks a player's keys go through."""
    until = lambda condition, most=60: {"type": "WaitUntil", "condition": condition}
    test = lambda name, *body: game.strand(on, {"type": "WhenTestRuns", "name": name}, *body, verb("pass_test"), column=3)
    near = lambda a, b, off: op("Lt", op("Math", "Abs", op("Sub", a, b)), off)
    test("the friend's clock runs ahead and the garden changed while away",
         wait(0.5), expect(near(read("own_clock", ""), read("own_clock", "Station"), 0.001), "the clocks start together"),
         say("go down"), until(op("Lt", read("ship_depth"), 1.5)), wait(12),
         expect(op("Lt", read("clock_rate", ""), 0.6), join("deep down the ship's clock is slow: ", read("clock_rate", ""))),
         expect(op("Lt", read("clock_in_light", "Station"), op("Sub", read("own_clock", "Station"), 4)), "the station is seen late"),
         do("take_from", "Garden"), wait(0.1), expect(op("Eq", read("taken_from", "Garden"), 0), "nothing is picked from afar"),
         say("go home"), until(yes(read("is_with", "Station"))), wait(2),
         expect(op("Gt", read("clock_gap", "Station"), 15), join("the gap is ", read("clock_gap", "Station"))),
         until(op("Eq", read("stage_of", "Garden"), "ripe")),
         do("take_from", "Garden"), do("take_from", "Garden"), wait(0.1),
         expect(op("Eq", read("taken_from", "Garden"), 1), "it is picked once"))
    test("a save in the middle goes on to the same numbers",
         say("go down"), wait(4), do("trip_save", "mid"), wait(3), put("before", read("trip_mark")),
         wait(1), do("trip_load", "mid"), wait(3), put("after", read("trip_mark")), do("trip_erase", "mid"),
         expect(op("Eq", var("before"), var("after")), "the marks differ"))
    test("looking elsewhere changes nothing",
         do("trip_restart"), do("ship_fly", 0.2, 0, 0), wait(3), put("before", read("trip_mark")),
         do("trip_restart"), do("ship_fly", 0.2, 0, 0), do("view_from", "Drifter"), {"type": "SetCameraFov", "fov": slot(20)}, wait(1),
         do("view_from", "Station"), {"type": "SetCameraPitch", "degrees": slot(40)}, wait(1), do("view_from", ""), wait(1),
         put("after", read("trip_mark")),
         expect(op("Eq", var("before"), var("after")), "the marks differ"))
    test("a replay leaves the trip alone",
         do("ship_fly", 0.3, 0.1, 0), wait(2), do("ship_hold"), wait(1), do("trip_replay"), wait(0.2), put("before", read("trip_mark")),
         expect(yes(read("trip_replaying")), "it plays"), wait(1), put("after", read("trip_mark")),
         expect(op("Eq", var("before"), var("after")), "the trip stood still"),
         until(op("Eq", read("trip_replaying"), op("False"))), wait(0.5),
         expect(op("Not", op("Eq", read("trip_mark"), var("before"))), "it goes on after"))


if __name__ == "__main__":
    main()
