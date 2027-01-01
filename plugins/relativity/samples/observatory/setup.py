#!/usr/bin/env python3
"""Makes the observatory: a clock gallery run by the relativity plugin.

    just relativity-plugin
    python3 plugins/relativity/samples/observatory/setup.py ~/Blockloom/projects

Three lamps, three observers and five questions, each a component on an
ordinary actor. Move an actor, change a flash or a leg, and it is another
puzzle: the blocks below know nothing about this one in particular.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from kit import *  # noqa: E402,F403

LAMPS = [
    # name, color, shape, tiles from the exhibit, flash
    ("Amber", "#F2A93B", "circle", -6, 1),
    ("Fern", "#4CC38A", "triangle", -2, 4),
    ("Cobalt", "#5B8CFF", "square", 6, 2),
]
OBSERVERS = [
    # name, color, tiles, legs, where its record starts
    ("Bell", "#F4E3B2", 1, [], 0),
    ("Ferry", "#FF8FA3", 1, [(5, 3), (5, -3)], 0),
    ("Vault", "#B9A5FF", -4, [], 5),
]
TILE = 0.9
# Where the player sits to look from each.
SEAT = 2.4
SEATS = {"Bell": 0.3, "Ferry": 0.9, "Vault": -0.9}


def main():
    game = Game("Relativity observatory", sys.argv[1:])
    sh = game.sh
    game.install()
    hall_room(game)

    def part(actor, kind, **payload):
        sh("add-plugin-component", actorId=actor, component=f"{PLUGIN}/{kind}", payload=payload)

    exhibit = game.actor("Exhibit", {"shape": "Cuboid", "color": "#2A3142", "size": [0.5, 0.08, 0.3]}, (0, 0, 0))
    lamps, observers = {}, {}
    for name, color, shape, x, flash in LAMPS:
        at = game.actor(f"{name} lamp", {"shape": "Cuboid", "color": color, "size": [0.36, 0.12, 0.3]}, (x * TILE, 0.06, -0.67))
        part(at, "lamp", name=name, color=color, glyph=shape, flash=flash)
        lamps[name] = at
    for name, color, x, legs, start in OBSERVERS:
        at = game.actor(f"{name} stand", {"shape": "Cuboid", "color": color, "size": [0.3, 0.06, 0.16]}, (x * TILE, 0.03, -1.05))
        part(at, "observer", name=name, color=color, log_from=start,
             legs=[{"beats": beats, "tiles": tiles} for beats, tiles in legs])
        observers[name] = at
    part(exhibit, "exhibit", tile=TILE, length=16, pace=1, beat_depth=0.42, start_view=observers["Bell"], slot="observatory")
    questions = [
        ("1 First to come", dict(ask="arrived_first", at=observers["Bell"])),
        ("2 First to flash", dict(ask="sent_first", at=observers["Bell"])),
        ("3 First for Ferry", dict(ask="sent_first", at=observers["Ferry"], chart=observers["Ferry"], leg=1,
                                  about=[lamps["Amber"], lamps["Cobalt"]])),
        ("4 Two clocks", dict(ask="clock_ahead", at=observers["Bell"], other=observers["Ferry"])),
        ("5 The late record", dict(ask="sent_first", at=observers["Vault"], about=[lamps["Amber"], lamps["Cobalt"]])),
    ]
    for i, (title, what) in enumerate(questions):
        card_at = game.actor(f"Question {title}", {"shape": "Cuboid", "color": "#39415A", "size": [0.3, 0.02, 0.2]},
                             (-1.0 + i * 0.5, 0.01, -2.1), visible=False)
        part(card_at, "question", title=title, **what)

    seat = game.actor("Seat", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.02, 0.2]}, (SEATS["Bell"], 0.0, SEAT), visible=False)
    sh("add-component", actorId=seat, type="Camera")
    sh("set-property", target=f"actor:{seat}/Camera", path="camera.view", value="Follow")
    sh("set-property", target=f"actor:{seat}/Camera", path="camera.fov", value=46)
    game.look((0, 12.4, 15.2), (0, 0, 0))
    desk = game.actor("Desk", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.02, 0.2]}, (0, 0.0, -2.4), visible=False)
    game.clear_starters()
    sh("set-interface", document=screen([o[0] for o in OBSERVERS]))
    game.variables("question", "asked by", "looking from", *SHOWN)

    script(game, desk, seat)
    tests(game, desk)
    game.done()


def script(game, desk, seat):
    """Reads the plugin's own reporters, so it fits any exhibit."""
    q = var("question")
    answers = []
    for i in range(1, ANSWERS + 1):
        answers += [put(f"answer {i}", read("option", i, q)),
                    put(f"has answer {i}", op("And", op("Not", op("Eq", var(f"answer {i}"), "")),
                                              op("Eq", var("asked by"), var("looking from"))))]
    refresh = [
        put("looking from", read("looking_from")),
        put("replaying", read("replaying")),
        put("status", join("From ", var("looking from"), ", beat ", op("Div", op("Round", op("Mul", read("beat"), 10)), 10),
                           " of ", read("length"))),
        check(op("Eq", read("running"), op("True")), put("run label", "Pause"), other=[put("run label", "Run")]),
        put("record", read("transcript", "")),
        put("asked by", read("question_observer", q)),
        put("asking elsewhere", op("Not", op("Eq", var("asked by"), var("looking from")))),
        put("go label", join("Look from ", var("asked by"), " to answer")),
        put("question place", join(read("question_title", q), "  (", read("solved"), "/", read("questions"), " solved)")),
        put("question words", read("question_text", q)),
        put("question state", read("question_state", q)),
        *answers,
    ]
    game.strand(desk, {"type": "WhenStarted"}, put("question", 1), put("said", ""), forever(*refresh, *feed(), wait(0.1)))

    def control(button, keys, *blocks):
        for hat in press(button, *keys):
            game.strand(desk, hat, *blocks, column=1)

    for i in range(1, 4):
        control(f"look {i}", [], do("look_from", str(i)))
    game.strand(desk, {"type": "WhenKeyPressed", "key": "tab"}, do("look_next"), column=1)
    control("go there", [], do("look_from", var("asked by")))
    control("run", ["p"], check(op("Eq", read("running"), op("True")), do("pause"), other=[do("run")]))
    control("next", ["x"], do("next_arrival"))
    control("bit", ["h"], do("advance", 0.5))
    control("replay", [], do("replay"))
    control("now", [], do("end_replay"))
    game.strand(desk, {"type": "WhenKeyPressed", "key": "r"},
                check(op("Eq", read("replaying"), op("True")), do("end_replay"), other=[do("replay")]), column=1)
    control("again", ["b"], do("restart"), put("said", ""))
    # The plugin answers on the next step.
    told = (wait(0.05), put("said", read("message")))
    control("save", ["k"], do("save", ""), *told)
    control("open", ["l"], do("load", ""), *told)
    control("new", ["n"], do("set_puzzle", op("Add", read("variant_number"), 1)), put("question", 1), put("said", ""))
    for i in range(1, ANSWERS + 1):
        control(f"answer {i}", [str(i)], do("answer", q, i), *told)
    control("question back", ["q"], check(op("Gt", q, 1), add("question", -1), put("said", "")))
    control("question on", ["e"], check(op("Lt", q, read("questions")), add("question", 1), put("said", "")))
    # The seat is only where the player sits. Nothing on the rail hears of it.
    for name, x in SEATS.items():
        game.strand(seat, when("when_view_changed", "view_changed", name),
                    {"type": "GoTo", "x": slot(x), "y": slot(0), "z": slot(SEAT)})
    game.strand(desk, when("when_all_solved", "all_solved"),
                {"type": "Say", "text": slot("Every question is solved. New puzzle makes another.")}, column=2)


def tests(game, desk):
    """Run with `blockloom-runtime --test <project>`. The numbers are worked
    out by hand from the setup above, not read from the plugin."""
    def test(name, *blocks):
        game.strand(desk, {"type": "WhenTestRuns", "name": name}, wait(0.2), *blocks,
                    verb("pass_test"), column=3)

    def near(value, number):
        return op("Lt", op("Math", "Abs", op("Sub", value, number)), 0.000002)

    def same(value, number, what):
        close = near(value, number) if isinstance(number, (int, float)) else op("Eq", value, number)
        said = number if isinstance(number, (int, float, str)) else join(number)
        return expect(close, join(what, " is ", value, ", not ", said))

    def go(block, *args):
        # A reporter reads the new state on the step after.
        return [do(block, *args), wait(0.05)]

    def answer(question, number, want, what):
        return [*go("answer", question, number), same(read("question_state", question), want, what)]

    def came(lamp, observer):
        return read("arrival", lamp, observer)

    game.strand(desk, when("when_together", "together", "Bell"), add("came together", 1), column=3)
    game.strand(desk, when("when_received", "received", "Bell", "Amber"), add("amber came", 1), column=3)
    game.variables("came together", "amber came", "kept", "kept too", "turn", "choice", "puzzle")

    test("two signals arrive together",
         *go("advance", 6.999), same(came("Fern", "Bell"), -1, "Fern before 7"),
         *go("advance", 0.001),
         same(came("Fern", "Bell"), 7, "Fern"), same(came("Cobalt", "Bell"), 7, "Cobalt"),
         wait(0.3), same(var("came together"), 1, "The together hat"), same(var("amber came"), 0, "Amber"),
         *answer(1, 1, "wrong", "Amber"), *answer(1, 4, "solved", "Together"))
    test("the last to arrive can be the first sent",
         *go("advance", 7.5), *answer(2, 1, "open", "An answer too soon"),
         *go("next_arrival"), same(read("beat"), 8, "The next arrival"), same(var("amber came"), 1, "Amber"),
         *answer(2, 1, "solved", "Amber"))
    test("an observer on the move orders them the other way",
         *go("look_from", "Ferry"), *go("advance", 8.75),
         same(came("Cobalt", "Ferry"), 4.375, "Cobalt"), same(came("Fern", "Ferry"), 8.125, "Fern"),
         same(came("Amber", "Ferry"), 8.75, "Amber"),
         *answer(3, 1, "wrong", "Amber"), *answer(3, 2, "solved", "Cobalt"),
         *go("look_from", "Bell"), *answer(2, 1, "solved", "Amber for the hall"))
    test("two clocks part and meet with different counts",
         *go("advance", 10), same(read("clock", "Bell"), 10, "Bell's clock"), same(read("clock", "Ferry"), 8, "Ferry's clock"),
         same(read("clock_seen", "Ferry", "Bell"), 8, "Ferry's clock seen from Bell"),
         same(read("clock_seen", "Vault", "Bell"), 5, "Vault's clock seen from Bell"),
         *answer(4, 1, "solved", "Bell"))
    test("a record that starts late can't tell",
         *go("look_from", "Vault"), *go("advance", 3.5), same(came("Amber", "Vault"), -1, "Amber, which came at 3"),
         *go("advance", 8), *answer(5, 4, "open", "Too soon to say so"),
         *go("advance", 0.5), same(came("Cobalt", "Vault"), 12, "Cobalt"),
         *answer(5, 1, "wrong", "Amber"), *answer(5, 4, "solved", "No record can tell"))
    test("looking around changes nothing",
         *go("advance", 7.25), *go("answer", 1, 4),
         put("kept", read("transcript", "Bell")), put("kept too", read("solved")),
         {"type": "Repeat", "count": slot(20), "body": [do("look_next"), wait(0.02)]},
         {"type": "Repeat", "count": slot(20), "body": [do("look_from", "Ferry"), do("look_from", "Vault"), do("compare_by", "Ferry"), do("look_from", "Bell")]},
         wait(0.05), same(read("looking_from"), "Bell", "The view"),
         same(read("beat"), 7.25, "The beat"), same(read("solved"), var("kept too"), "Solved"),
         same(read("transcript", "Bell"), var("kept"), "Bell's record"))
    test("a save with signals on their way opens as it was",
         *go("advance", 6.5), put("kept", read("transcript", "Bell")), *go("save", "test"),
         *go("advance", 5), *go("load", "test"),
         same(read("beat"), 6.5, "The opened beat"), same(read("transcript", "Bell"), var("kept"), "Bell's record"),
         same(came("Fern", "Bell"), -1, "Fern, still on its way"),
         *go("advance", 9.5), same(came("Amber", "Bell"), 8, "Amber"), same(came("Cobalt", "Vault"), 12, "Cobalt at Vault"),
         do("erase", "test"))
    test("a replay only looks",
         *go("advance", 12), *go("answer", 1, 4), put("kept", read("transcript", "Bell")),
         *go("replay"), wait(0.5), expect(op("Lt", read("beat"), 1), "The replay starts from the first beat"),
         *go("replay_to", 7), same(came("Amber", "Bell"), -1, "Amber at 7"),
         *answer(2, 1, "open", "An answer during a replay"),
         *go("end_replay"), same(read("beat"), 12, "Now"), same(read("transcript", "Bell"), var("kept"), "Bell's record"))
    test("it runs, pauses and goes on by steps",
         *go("run"), wait(0.5), *go("pause"), put("kept", read("beat")), expect(op("Gt", var("kept"), 0.3), "It ran"),
         wait(0.3), same(read("beat"), var("kept"), "Paused"),
         *go("restart"), *go("advance", 0.5), same(read("beat"), 0.5, "Half a beat"))
    solve = {"type": "Repeat", "count": slot(5), "body": [
        add("turn", 1), put("choice", 0), *go("look_from", read("question_observer", var("turn"))),
        {"type": "Repeat", "count": slot(ANSWERS), "body": [add("choice", 1), *go("answer", var("turn"), var("choice"))]}]}
    test("made puzzles can be solved",
         {"type": "Repeat", "count": slot(4), "body": [
             add("puzzle", 3), *go("set_puzzle", var("puzzle")), put("turn", 0),
             *go("advance", 16), same(read("solved"), 0, "Solved before answering"), solve,
             same(read("solved"), 5, join("Solved in puzzle ", var("puzzle")))]})


if __name__ == "__main__":
    main()
