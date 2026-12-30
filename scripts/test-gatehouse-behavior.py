#!/usr/bin/env python3
"""Native headless behavior checks for the Gatehouse sample.

Drives the real Gate lever with `use_control` in the native runtime, checks
the physical Gate actor reaches the open stop, and checks a stone-blocked
gate and the one-gate-at-a-time rule do not falsely complete. Mocked predicate
checks are labelled `[mock]`; runtime results are labelled `[native]`.
"""

import argparse
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parent))
from smoke import Failed, Shell, actors, find_shell  # noqa: E402

MACHINE = "Gatehouse"
OPEN_STOP_X = 2.25
OPEN_TOLERANCE = 0.10
STONE_LIMIT_X = 1.40


def num(value):
    return {"kind": "Number", "value": value}


def text(value):
    return {"kind": "Text", "value": value}


def op(name, *args):
    return {"kind": "Op", "op": name, "args": list(args)}


def verb_read(name, *args):
    return op("Verb", text(name), *[a if isinstance(a, dict) else text(a) for a in args])


def part_state(root, part):
    return verb_read("part_state", part, root)


def part_why(root, part):
    return verb_read("part_why", part, root)


def actor_x(actor):
    return op("ActorPosition", text(actor), text("X"))


def expect(condition, message):
    return {
        "id": uuid.uuid4().hex,
        "type": "Verb",
        "verb": "expect",
        "args": [condition, text(message)],
    }


def use_control():
    return {"id": uuid.uuid4().hex, "type": "Verb", "verb": "use_control", "args": []}


def pass_test():
    return {"id": uuid.uuid4().hex, "type": "Verb", "verb": "pass_test", "args": []}


def go_to(x, y, z):
    return {"id": uuid.uuid4().hex, "type": "GoTo", "x": num(x), "y": num(y), "z": num(z)}


def wait(seconds):
    return {"id": uuid.uuid4().hex, "type": "Wait", "duration": num(seconds)}


def repeat(count, body):
    return {
        "id": uuid.uuid4().hex,
        "type": "Repeat",
        "count": num(count),
        "body": body,
    }


def eq(a, b):
    return op("Eq", a, b)


def neq(a, b):
    return op("Neq", a, b)


def gate_text_useful(why, needle):
    return op("Gt", op("IndexOf", text(needle), why), num(0))


def near_open(x):
    return op("And", op("Gte", x, num(OPEN_STOP_X - OPEN_TOLERANCE)),
              op("Lte", x, num(OPEN_STOP_X + OPEN_TOLERANCE)))


def accepts_open(part, x):
    """The accepted open stop needs both the machine word and the body there."""
    return part == "open" and abs(x - OPEN_STOP_X) <= OPEN_TOLERANCE


def blocked_falsely_completed(states, xs):
    return any(state == "open" or x >= STONE_LIMIT_X for state, x in zip(states, xs))


def forbidden_falsely_completed(states):
    return any(outer != "closed" and inner != "closed" for outer, inner in states)


def mocked_checks():
    """Check the acceptance predicates against fake observations, not the game."""
    if not accepts_open("open", OPEN_STOP_X):
        raise AssertionError("mocked acceptance predicate rejected the real open stop")
    if accepts_open("closed", OPEN_STOP_X):
        raise AssertionError("mocked acceptance predicate accepted closed as open")
    if accepts_open("open", 0.0):
        raise AssertionError("mocked acceptance predicate ignored a missing body move")
    if not blocked_falsely_completed(["closed", "open"], [0.0, OPEN_STOP_X]):
        raise AssertionError("mocked blocked predicate missed false completion")
    if blocked_falsely_completed(["closed", "moving"], [0.0, 0.5]):
        raise AssertionError("mocked blocked predicate called partial movement completion")
    if not forbidden_falsely_completed([("moving", "moving")]):
        raise AssertionError("mocked forbidden predicate missed both gates leaving closed")
    if forbidden_falsely_completed([("closed", "moving"), ("moving", "closed")]):
        raise AssertionError("mocked forbidden predicate rejected a single open gate")
    print("[mock] 7 verifier self-checks passed (fake observations only, not native evidence)")


def new_gatehouse(shell, work, name):
    shell.run(
        f'create-project name={json.dumps(name)} location={json.dumps(str(work))} '
        "mode=ThreeD sample=gatehouse"
    )
    state = shell.run("sync-status")["state"]
    cast = actors(state)
    ids = {actor["name"]: actor["id"] for actor in cast}
    root = next(
        actor["id"]
        for actor in cast
        if any(component.get("component") == "Machine" for component in actor.get("components", []))
    )
    return ids, root


def add_test(shell, actor, name, body):
    shell.run(f"select-actor actorId={actor}")
    hat = {"type": "WhenTestRuns", "name": name}
    made = shell.run(f"add-strand x=0 y=0 instruction={json.dumps(hat)}")["result"]
    strand = made["id"] if isinstance(made, dict) else made
    for index, instruction in enumerate(body, 1):
        path = json.dumps([{"index": index}])
        shell.run(
            f"add-instruction strandId={strand} path={path} "
            f"instruction={json.dumps(instruction)}"
        )


def run_native_test(shell, name, ticks):
    reply = shell.run(f"run-tests name={json.dumps(name)} ticks={ticks}")
    result = reply["result"]
    found = [row for row in result.get("tests", []) if row.get("name") == name]
    if len(found) != 1:
        raise Failed(f"{name}: expected one native test result, got {result}")
    row = found[0]
    if not row.get("passed"):
        raise Failed(f"{name}: {row.get('reason', 'failed without a reason')} (ticks {row.get('ticks')})")
    print(f"[native] {name}: passed in {row.get('ticks')} ticks")
    return row


def test_control_opens_gate(shell, work):
    ids, root = new_gatehouse(shell, work, "Gatehouse native open")
    name = "gate lever opens gate at the physical stop"
    body = [
        go_to(2.3, 0.9, 2.8),
        wait(0.2),
        use_control(),
        wait(0.2),
        expect(eq(part_state(root, "Gate lever"), text("on")), "Gate lever did not turn on"),
        wait(3.0),
        expect(eq(part_state(root, "Gate"), text("open")), "Gate did not report open"),
        expect(near_open(actor_x("Gate")), "Gate body did not reach the open stop"),
        pass_test(),
    ]
    add_test(shell, ids["Player"], name, body)
    return run_native_test(shell, name, 700)


def test_stone_blocks_gate(shell, work):
    ids, root = new_gatehouse(shell, work, "Gatehouse native stone")
    shell.run(
        f'set-actor-placement actorId={ids["Stone"]} '
        f'placement={json.dumps({"position": [2.7, 0.41, -0.7]})}'
    )
    name = "stone blocks the gate without false completion"
    watch = [
        wait(0.1),
        expect(neq(part_state(root, "Gate"), text("open")), "blocked Gate falsely reported open"),
        expect(op("Lt", actor_x("Gate"), num(STONE_LIMIT_X)), "blocked Gate passed the stone"),
    ]
    body = [
        go_to(2.3, 0.9, 2.8),
        wait(0.2),
        use_control(),
        wait(0.2),
        expect(eq(part_state(root, "Gate lever"), text("on")), "Gate lever did not turn on"),
        wait(0.8),
        expect(op("Gt", actor_x("Gate"), num(0.15)), "blocked Gate never tried to move"),
        wait(3.5),
        expect(gate_text_useful(part_why(root, "Gate"), "held up"), "Gate did not say it was held up"),
        repeat(60, watch),
        pass_test(),
    ]
    add_test(shell, ids["Player"], name, body)
    return run_native_test(shell, name, 1000)


def test_rule_forbids_both_gates(shell, work):
    ids, root = new_gatehouse(shell, work, "Gatehouse native rule")
    name = "one gate at a time rule holds the second gate"
    watch = [
        wait(0.05),
        expect(
            op(
                "Not",
                op(
                    "And",
                    neq(part_state(root, "Outer gate"), text("closed")),
                    neq(part_state(root, "Inner gate"), text("closed")),
                ),
            ),
            "both gates left closed at once",
        ),
    ]
    body = [
        go_to(2.0, 1.0, -14.5),
        wait(0.2),
        use_control(),
        wait(3.0),
        expect(eq(part_state(root, "Outer gate"), text("open")), "Outer gate did not open"),
        expect(near_open(actor_x("Outer gate")), "Outer gate body did not reach the open stop"),
        go_to(2.0, 1.0, -20.5),
        wait(0.2),
        use_control(),
        wait(0.5),
        expect(eq(part_state(root, "Inner gate"), text("closed")), "Inner gate started while Outer was closing"),
        expect(op("Lt", actor_x("Inner gate"), num(0.15)), "Inner gate body moved while forbidden"),
        expect(gate_text_useful(part_why(root, "Inner gate"), "One gate at a time"),
               "Inner gate did not name the rule that holds it"),
        repeat(60, watch),
        wait(3.0),
        expect(eq(part_state(root, "Outer gate"), text("closed")), "Outer gate did not close"),
        expect(eq(part_state(root, "Inner gate"), text("open")), "Inner gate did not open once allowed"),
        expect(op("Lt", actor_x("Outer gate"), num(0.10)), "Outer gate body did not return to closed"),
        expect(near_open(actor_x("Inner gate")), "Inner gate body did not reach the open stop"),
        pass_test(),
    ]
    add_test(shell, ids["Player"], name, body)
    return run_native_test(shell, name, 1200)


def test_out_of_reach_control_does_nothing(shell, work):
    ids, root = new_gatehouse(shell, work, "Gatehouse native reach")
    name = "control out of reach does not complete"
    body = [
        wait(0.3),
        use_control(),
        wait(0.5),
        expect(eq(part_state(root, "Gate lever"), text("off")), "Gate lever changed out of reach"),
        expect(eq(part_state(root, "Gate"), text("closed")), "Gate left closed out of reach"),
        expect(op("Lt", actor_x("Gate"), num(0.10)), "Gate body moved out of reach"),
        pass_test(),
    ]
    add_test(shell, ids["Player"], name, body)
    return run_native_test(shell, name, 300)


NATIVE_TESTS = [
    test_control_opens_gate,
    test_stone_blocks_gate,
    test_rule_forbids_both_gates,
    test_out_of_reach_control_does_nothing,
]


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--shell", type=Path, default=None, help="blockloom-shell executable")
    parser.add_argument("--keep", action="store_true", help="keep the temporary work folder")
    parser.add_argument("--mock-only", action="store_true", help="run only mocked verifier checks")
    args = parser.parse_args()

    mocked_checks()
    if args.mock_only:
        print("[mock] native checks skipped by --mock-only (no behavior evidence)")
        return 0

    exe = args.shell or find_shell()
    if exe is None:
        sys.exit("No blockloom-shell: build the workspace or pass --shell.")
    exe = exe.resolve()
    runtime = exe.with_name("blockloom-runtime.exe" if os.name == "nt" else "blockloom-runtime")
    if not runtime.is_file():
        sys.exit(f"Missing {runtime.name} beside {exe.name}: build the whole workspace.")

    work = Path(tempfile.mkdtemp(prefix="blockloom-gatehouse-"))
    env = dict(os.environ)
    env.setdefault("BLOCKLOOM_DATA_DIR", str(work / "data"))
    env.setdefault("BLOCKLOOM_RUNTIME", "process")
    failures = 0
    passed = 0
    try:
        for case in NATIVE_TESTS:
            shell = Shell(exe, False, env)
            try:
                case(shell, work)
                passed += 1
            except (Failed, json.JSONDecodeError) as error:
                failures += 1
                print(f"[native] FAIL {case.__name__}: {error}")
            finally:
                shell.close()
    finally:
        if args.keep or failures:
            print(f"work folder: {work}")
        else:
            shutil.rmtree(work, ignore_errors=True)
    print(f"[native] {passed}/{len(NATIVE_TESTS)} Gatehouse behavior checks passed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
