#!/usr/bin/env python3
"""Makes the same gallery out of ordinary blocks, with no plugin.

    python3 plugins/relativity/samples/authored/setup.py ~/Blockloom/projects

This is the strong simple version the observatory is held against. It doesn't
play back a fixed animation: the flashes, the lamps' places, how far Ferry
goes and when Vault's record starts are variables and actors, and everything
else is worked out from them. `../compare.py` edits both and says where this
one is as good and where it stops.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from kit import *  # noqa: E402,F403

TILE, DEPTH, FRONT = 0.9, 0.42, 0.9
LAMPS = [("Amber", "#F2A93B", -6, 1), ("Fern", "#4CC38A", -2, 4), ("Cobalt", "#5B8CFF", 6, 2)]
PEOPLE = [("Bell", "#F4E3B2", 1), ("Ferry", "#FF8FA3", 1), ("Vault", "#B9A5FF", -4)]
DOTS = 9


def plus(a, b): return op("Add", a, b)
def less(a, b): return op("Sub", a, b)
def times(a, b): return op("Mul", a, b)
def over(a, b): return op("Div", a, b)
def size_of(a): return op("Math", "Abs", a)
def both(a, b): return op("And", a, b)
def same(a, b): return op("Lt", size_of(less(a, b)), 0.0001)
def before(a, b): return op("Lt", a, less(b, 0.0001))
def by(a, b): return op("Gte", a, less(b, 0.0001))


BEAT, SEEN_BEAT = var("beat"), var("shown beat")


def flash(lamp): return var(f"flash {lamp}")
def place(who): return var(f"place {who}")
def came(lamp, who): return var(f"{lamp} reaches {who}")


def work_out():
    """Everything that follows from the setup."""
    out = [{"type": "SetVariable", "name": f"place {who}",
            "value": over(op("ActorPosition", f"{who} {what}", "X"), TILE)}
           for who, what in [(l[0], "lamp") for l in LAMPS] + [(p[0], "stand") for p in PEOPLE]]
    speed, turn, far = var("speed"), var("ferry beats"), var("ferry tiles")
    out += [put("speed", over(far, turn)),
            put("ferry rate", op("Math", "Sqrt", less(1, times(speed, speed)))),
            put("home", times(2, turn))]
    for lamp, *_ in LAMPS:
        for who in ("Bell", "Vault"):
            out.append(put(f"{lamp} reaches {who}", plus(flash(lamp), size_of(less(place(lamp), place(who))))))
        # Out and back at one speed, so there are two stretches to try and
        # then a clock that stands still again.
        gap = less(place(lamp), place("Ferry"))
        side = var("side")
        first = var("try")
        out += [
            check(op("Gt", gap, 0), put("side", 1), other=[put("side", -1)]),
            put("try", over(plus(flash(lamp), size_of(gap)), plus(1, times(side, speed)))),
            check(op("Gt", first, turn), put("try", over(
                less(plus(flash(lamp), size_of(gap)), times(side, times(2, far))), less(1, times(side, speed))))),
            check(op("Gt", first, var("home")), put("try", plus(flash(lamp), size_of(gap)))),
            put(f"{lamp} reaches Ferry", first),
        ]
    return out


def first_of(name, pairs, ready):
    """Which of several comes first, by numbers already worked out."""
    out = [put("least", 1000000), put(name, "")]
    for label, number in pairs:
        out.append(check(same(number, var("least")), put(name, "Together"), other=[
            check(before(number, var("least")), put("least", number), put(name, label))]))
    return out + ready


def latest(name, numbers):
    out = [put(name, numbers[0])]
    return out + [check(op("Gt", n, var(name)), put(name, n)) for n in numbers[1:]]


def key_of(lamp): return less(flash(lamp), times(var("speed"), place(lamp)))


def answers():
    """The answer to each question, and the beat it can be told from."""
    names = [l[0] for l in LAMPS]
    out = first_of("key 1", [(n, came(n, "Bell")) for n in names], [put("from 1", var("least"))])
    out += first_of("key 2", [(n, flash(n)) for n in names], latest("from 2", [came(n, "Bell") for n in names]))
    out += first_of("key 3", [(n, key_of(n)) for n in ("Amber", "Cobalt")],
                    latest("from 3", [came(n, "Ferry") for n in ("Amber", "Cobalt")]))
    out += [check(op("Lt", var("ferry rate"), 1), put("key 4", "Bell"), other=[put("key 4", "The same")]),
            put("from 4", var("home"))]
    out += first_of("key 5", [(n, flash(n)) for n in ("Amber", "Cobalt")],
                    latest("from 5", [came(n, "Vault") for n in ("Amber", "Cobalt")]))
    for n in ("Amber", "Cobalt"):
        out.append(check(before(came(n, "Vault"), var("record starts")), put("key 5", "No record can tell")))
    return out


QUESTIONS = [
    ("1 First to come", "Bell", "Which signal reached Bell first?", ["Amber", "Fern", "Cobalt", "Together"]),
    ("2 First to flash", "Bell", "Which lamp flashed first, by the hall's clocks?", ["Amber", "Fern", "Cobalt", "Together"]),
    ("3 First for Ferry", "Ferry", "Which lamp flashed first, for Ferry on leg 1?", ["Amber", "Cobalt", "Together"]),
    ("4 Two clocks", "Bell", "When Bell and Ferry met again, whose clock had counted more?", ["Bell", "Ferry", "The same"]),
    ("5 The late record", "Vault", "Which lamp flashed first, by the hall's clocks?", ["Amber", "Cobalt", "Together", "No record can tell"]),
]


def main():
    game = Game("Authored clock gallery", sys.argv[1:])
    sh = game.sh
    hall_room(game)
    deep = 16 * DEPTH
    game.actor("Chart", {"shape": "Cuboid", "color": "#26365A", "size": [13.6, 0.02, deep + 0.5]}, (0, 0.01, FRONT + deep / 2))
    game.actor("Rail", {"shape": "Cuboid", "color": "#39415A", "size": [13.6, 0.12, 0.5]}, (0, 0.06, 0))
    for beat in range(17):
        game.actor(f"Beat {beat}", {"shape": "Cuboid", "color": "#55618A", "size": [13, 0.01, 0.03 if beat % 2 == 0 else 0.012]},
                   (0, 0.027, FRONT + beat * DEPTH))
    views = {}
    for name, color, x, when_ in LAMPS:
        shape = {"Amber": {"shape": "Sphere", "color": color, "radius": 0.38},
                 "Fern": {"shape": "Capsule", "color": color, "radius": 0.26, "height": 1.0},
                 "Cobalt": {"shape": "Cuboid", "color": color, "size": [0.62, 0.62, 0.62]}}[name]
        views[name] = game.actor(f"{name} lamp", shape, (x * TILE, 1.9, -0.6))
        views[name, "mark"] = game.actor(f"{name} flash", {"shape": "Cuboid", "color": color, "size": [0.26, 0.05, 0.26]}, (0, -3, 0))
        for i in range(DOTS):
            views[name, i] = game.actor(f"{name} trail {i + 1}", {"shape": "Cuboid", "color": color, "size": [0.15, 0.06, 0.15]}, (0, -3, 0))
    for name, color, x in PEOPLE:
        game.actor(f"{name} stand", {"shape": "Cuboid", "color": color, "size": [0.3, 0.06, 0.16]}, (x * TILE, 0.03, -1.05))
        views[name] = game.actor(f"{name} clock", {"shape": "Cuboid", "color": color, "size": [0.5, 0.5, 0.12]}, (x * TILE, 0.7, 0.2))
        for beat in range(1, 17):
            views[name, beat] = game.actor(f"{name} bead {beat}", {"shape": "Cuboid", "color": color, "size": [0.13, 0.05, 0.13]}, (0, -3, 0))
    seat = game.actor("Seat", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.02, 0.2]}, (0.3, 0.0, 2.4), visible=False)
    sh("add-component", actorId=seat, type="Camera")
    sh("set-property", target=f"actor:{seat}/Camera", path="camera.view", value="Follow")
    sh("set-property", target=f"actor:{seat}/Camera", path="camera.fov", value=46)
    game.look((0, 12.4, 15.2), (0, 0, 0))
    desk = game.actor("Desk", {"shape": "Cuboid", "color": "#39415A", "size": [0.2, 0.02, 0.2]}, (0, 0.0, -2.4), visible=False)
    game.clear_starters()

    document = screen([p[0] for p in PEOPLE])
    for name, *_ in LAMPS:
        document["widgets"].append({**widget(f"name {name}", "Label", name, paint={"text_color": INK, "text_size": 15}),
                                    "world_actor": views[name]})
    for name, *_ in PEOPLE:
        document["widgets"].append({**widget(f"reads {name}", "Label", "", bind=f"reads {name}",
                                             paint={"text_color": INK, "text_size": 15}), "world_actor": views[name]})
    sh("set-interface", document=document)
    game.variables(
        "question", "beat", "going", "view", "asked by", "length", "looking from", "replay beat", "shown beat", "solved",
        "ferry beats", "ferry tiles", "record starts", "speed", "ferry rate", "home", "side", "try", "least", "saved beat",
        *[f"flash {l[0]}" for l in LAMPS], *[f"place {w[0]}" for w in LAMPS + PEOPLE],
        *[f"{l[0]} reaches {p[0]}" for l in LAMPS for p in PEOPLE],
        *[f"{what} {i}" for i in range(1, 6) for what in ("key", "from", "state")],
        *[f"reads {p[0]}" for p in PEOPLE], *[f"seen {p[0]}" for p in PEOPLE], *SHOWN)
    script(game, desk, seat, views)
    game.done()


def script(game, desk, seat, views):
    setup = [put(f"flash {name}", when_) for name, _, _, when_ in LAMPS] + [
        put("ferry beats", 5), put("ferry tiles", 3), put("record starts", 5), put("length", 16)]
    reset = [put("beat", 0), put("going", 0), put("replay beat", -1), put("replaying", False), put("said", ""),
             put("solved", 0)] + [put(f"state {i}", "open") for i in range(1, 6)]
    game.strand(desk, {"type": "WhenStarted"}, *setup, put("view", 1), put("question", 1), *reset, *work_out(), *answers(),
                say("ready"))

    view = var("view")
    shown = []
    for i, (name, *_) in enumerate(PEOPLE, 1):
        shown.append(check(op("Eq", view, i), put("looking from", name)))
    # Which beat of each clock is on show: this one's own, or the one whose
    # light is just coming in.
    speed, home, turn = var("speed"), var("home"), var("ferry beats")
    here = var("try")
    shown += [
        put("try", place("Bell")),
        check(op("Eq", view, 3), put("try", place("Vault"))),
        check(op("Eq", view, 2), put("try", plus(place("Ferry"), ferry_place(SEEN_BEAT)))),
    ]
    for name in ("Bell", "Vault"):
        shown.append(put(f"seen {name}", less(SEEN_BEAT, size_of(less(here, place(name))))))
    # Ferry from someone who stays on its left: out, back, then at home.
    gap = less(place("Ferry"), here)
    shown += [
        put("seen Ferry", over(less(SEEN_BEAT, gap), plus(1, speed))),
        check(op("Gt", var("seen Ferry"), turn),
              put("seen Ferry", over(less(less(SEEN_BEAT, gap), times(2, var("ferry tiles"))), less(1, speed)))),
        check(op("Gt", var("seen Ferry"), home), put("seen Ferry", less(SEEN_BEAT, gap))),
        check(op("Eq", view, 2), put("seen Ferry", SEEN_BEAT)),
    ]
    tenth = lambda n: over(op("Round", times(n, 10)), 10)
    for name in ("Bell", "Vault"):
        shown.append(check(by(var(f"seen {name}"), 0), put(f"reads {name}", join(name, " ", tenth(var(f"seen {name}")))),
                           other=[put(f"reads {name}", join(name, " ?"))]))
    shown.append(put("reads Ferry", join("Ferry ", tenth(ferry_clock(var("seen Ferry"))))))
    q = var("question")
    record = [put("record", "")]
    for lamp, *_ in LAMPS:
        for i, (who, *_) in enumerate(PEOPLE, 1):
            line = put("record", join(var("record"), lamp, " came at beat ", over(op("Round", times(came(lamp, who), 100)), 100), ". "))
            kept = by(came(lamp, who), var("record starts")) if who == "Vault" else op("True")
            record.append(check(both(op("Eq", view, i), both(by(SEEN_BEAT, came(lamp, who)), kept)), line))
    facts = []
    for i, (title, who, text, options) in enumerate(QUESTIONS, 1):
        facts.append(check(op("Eq", q, i), put("asked by", who), put("question words", text),
                           put("question place", join(title, "  (", var("solved"), "/5 solved)")),
                           put("question state", var(f"state {i}")),
                           *[put(f"answer {n}", options[n - 1] if n <= len(options) else "") for n in range(1, ANSWERS + 1)]))
    for n in range(1, ANSWERS + 1):
        facts.append(put(f"has answer {n}", both(op("Not", op("Eq", var(f"answer {n}"), "")),
                                                op("Eq", var("asked by"), var("looking from")))))
    frame = [
        check(op("Gt", var("going"), 0),
              check(var("replaying"), add("replay beat", 0.1), check(by(var("replay beat"), BEAT), put("replaying", False), put("going", 0)),
                    other=[add("beat", 0.1), check(by(BEAT, var("length")), put("beat", var("length")), put("going", 0))])),
        check(var("replaying"), put("shown beat", var("replay beat")), other=[put("shown beat", BEAT)]),
        *shown,
        put("status", join("From ", var("looking from"), ", beat ", tenth(SEEN_BEAT), " of ", var("length"))),
        check(op("Gt", var("going"), 0), put("run label", "Pause"), other=[put("run label", "Run")]),
        *record, *facts,
        put("asking elsewhere", op("Not", op("Eq", var("asked by"), var("looking from")))),
        put("go label", join("Look from ", var("asked by"), " to answer")),
    ]
    game.strand(desk, {"type": "WhenMessage", "name": "ready"}, forever(*frame, *feed(), wait(0.1)), column=1)

    # Each dot finds its own place, from the numbers worked out above.
    def drawn(actor, lamp, share):
        x0, t0 = place(lamp), flash(lamp)
        body = []
        for i, (who, *_) in enumerate(PEOPLE, 1):
            t1 = came(lamp, who)
            x1 = plus(place(who), ferry_place(t1)) if who == "Ferry" else place(who)
            mid = lambda a, b: plus(a, times(share, less(b, a)))
            kept = by(t1, var("record starts")) if who == "Vault" else op("True")
            body.append(check(both(op("Eq", view, i), both(by(SEEN_BEAT, t1), kept)), {
                "type": "GoTo", "x": times(mid(x0, x1), TILE), "y": slot(0.06),
                "z": plus(FRONT, times(mid(t0, t1), DEPTH))}))
        hide = {"type": "GoTo", "x": slot(0), "y": slot(-3), "z": slot(0)}
        game.strand(actor, {"type": "WhenMessage", "name": "ready"}, forever(hide, *body, wait(0.05)))

    for lamp, *_ in LAMPS:
        drawn(views[lamp, "mark"], lamp, 0)
        for i in range(DOTS):
            drawn(views[lamp, i], lamp, (i + 1) / DOTS)
    for name, *_ in PEOPLE:
        x = lambda t: plus(place(name), ferry_place(t)) if name == "Ferry" else place(name)
        game.strand(views[name], {"type": "WhenMessage", "name": "ready"}, forever(
            {"type": "GoTo", "x": times(x(var(f"seen {name}")), TILE), "y": slot(0.7), "z": slot(0.2)}, wait(0)))
        for beat in range(1, 17):
            # Ferry's own clock ticks slower while it moves.
            t = beat
            if name == "Ferry":
                tick = over(beat, var("ferry rate"))
                t = var("t")
                setup_t = [put("t", tick), check(op("Gt", tick, home), put("t", plus(beat, less(home, times(home, var("ferry rate"))))))]
            else:
                setup_t = []
            game.sh("select-actor", actorId=views[name, beat])
            if name == "Ferry":
                game.sh("create-variable", name="t", scope="actor")
            game.strand(views[name, beat], {"type": "WhenMessage", "name": "ready"}, forever(
                *setup_t,
                check(by(var(f"seen {name}"), t), {"type": "GoTo", "x": times(x(t), TILE), "y": slot(0.05), "z": plus(FRONT, times(t, DEPTH))},
                      other=[{"type": "GoTo", "x": slot(0), "y": slot(-3), "z": slot(0)}]), wait(0.05)))

    def control(button, keys, *blocks):
        for hat in press(button, *keys):
            game.strand(desk, hat, *blocks, column=2)

    for i in range(1, 4):
        control(f"look {i}", [], put("view", i))
    game.strand(desk, {"type": "WhenKeyPressed", "key": "tab"},
                check(op("Gt", view, 2), put("view", 1), other=[add("view", 1)]), column=2)
    control("go there", [], *[check(op("Eq", var("asked by"), p[0]), put("view", i)) for i, p in enumerate(PEOPLE, 1)])
    control("run", ["p"], put("going", less(1, var("going"))))
    ahead = [put("try", var("length"))]
    for lamp, *_ in LAMPS:
        for i, (who, *_) in enumerate(PEOPLE, 1):
            ahead.append(check(both(op("Eq", view, i), both(op("Gt", came(lamp, who), plus(BEAT, 0.0001)), op("Lt", came(lamp, who), var("try")))),
                               put("try", came(lamp, who))))
    control("next", ["x"], *ahead, put("beat", var("try")), put("going", 0))
    control("bit", ["h"], add("beat", 0.5), check(op("Gt", BEAT, var("length")), put("beat", var("length"))))
    again = [put("replay beat", 0), put("replaying", True), put("going", 1)]
    control("replay", [], *again)
    control("now", [], put("replaying", False), put("going", 0))
    game.strand(desk, {"type": "WhenKeyPressed", "key": "r"},
                check(var("replaying"), put("replaying", False), put("going", 0), other=again), column=2)
    control("again", ["b"], *reset)
    keep = ["beat", "solved"] + [f"state {i}" for i in range(1, 6)]
    control("save", ["k"], *[{"type": "SaveVariable", "name": name} for name in keep], put("said", "Saved"))
    # Nothing to vary the flashes but a list of numbers known to work.
    control("new", ["n"], put("flash Amber", 3), put("flash Fern", 1), put("flash Cobalt", 5),
            *reset, *work_out(), *answers(), put("question", 1))
    control("question back", ["q"], check(op("Gt", q, 1), add("question", -1), put("said", "")))
    control("question on", ["e"], check(op("Lt", q, 5), add("question", 1), put("said", "")))
    for n in range(1, ANSWERS + 1):
        body = []
        for i in range(1, 6):
            body.append(check(both(op("Eq", q, i), both(op("Not", op("Eq", var(f"state {i}"), "solved")), var(f"has answer {n}"))),
                              check(op("Not", by(BEAT, var(f"from {i}"))), put("said", "Nothing that has come settles that yet"), other=[
                                  check(op("Eq", var(f"answer {n}"), var(f"key {i}")),
                                        put(f"state {i}", "solved"), add("solved", 1), put("said", "Right."),
                                        other=[put(f"state {i}", "wrong"), put("said", "Not that.")])])))
        control(f"answer {n}", [str(n)], *body)
    for i, x in enumerate((0.3, 0.9, -0.9), 1):
        game.strand(seat, {"type": "WhenStarted"}, forever(
            {"type": "WaitUntil", "condition": op("Eq", view, i)}, {"type": "GoTo", "x": slot(x), "y": slot(0), "z": slot(2.4)}, wait(0.1)), column=i)
    for i, right in enumerate(("Together", "Amber", "Cobalt", "Bell", "No record can tell"), 1):
        game.strand(desk, {"type": "WhenTestRuns", "name": f"question {i} comes to {right}"}, wait(0.5),
                    expect(op("Eq", var(f"key {i}"), right), join("It came to ", var(f"key {i}"))), verb("pass_test"), column=3)


def ferry_place(beat):
    """How far right of home Ferry is at a beat: a tent, flat after it."""
    turn = var("ferry beats")
    near = less(turn, size_of(less(beat, turn)))
    return times(var("speed"), over(plus(near, size_of(near)), 2))


def ferry_clock(beat):
    """Slow until it is home, then like any other."""
    home = var("home")
    moving = over(less(plus(beat, home), size_of(less(beat, home))), 2)
    return plus(times(moving, var("ferry rate")), less(beat, moving))


if __name__ == "__main__":
    main()
