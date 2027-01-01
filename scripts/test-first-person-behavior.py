#!/usr/bin/env python3
"""Targeted native smoke harness for the built-in first-person sample.

Runs the sample through blockloom-shell with its real W and Space bindings and
checks the Player actor's world pose for real movement, jump and landing, and
floor collision. A look-only pass turns the view and must not count as body
movement. The built player also records its settled floor pose.

    python3 scripts/test-first-person-behavior.py [--shell PATH] [--keep]
"""

import argparse
import json
import math
import os
import pathlib
import shutil
import sys
import tempfile
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from corpus import record  # noqa: E402
from smoke import Failed, Shell, actors, check, errors, find_shell  # noqa: E402

# Plane collider half thickness (0.1 m) + capsule half height (1.0 m) +
# controller skin width (0.08 m).
FLOOR_REST_HEIGHT = 0.1 + 1.0 + 0.08
FLOOR_TOLERANCE = 0.08
MOVE_DISTANCE = 1.5
MOVE_THRESHOLD = 0.02


def preview_line(payload):
    return "preview-input input=" + json.dumps(payload, separators=(",", ":"))


def key(code, down):
    return preview_line({"kind": "key", "code": code, "down": down})


def send_input(shell, payload, ok=True):
    return shell.run(preview_line(payload), ok=ok)


def read_state(shell):
    state = shell.run("sync-status")["state"]
    problems = errors(state)
    check(not problems, f"runtime logged errors: {problems[:3]}")
    return state, state.get("status") or {}


def player_pose(state, actor_id):
    status = state.get("status") or {}
    for actor in status.get("actors") or []:
        if actor.get("id") == actor_id:
            return {
                "position": list(actor["position"]),
                "rotation": list(actor["rotation"]),
            }
    return None


def status_time(state):
    return float((state.get("status") or {}).get("time") or 0.0)


def distance(first, second):
    return math.dist(first["position"], second["position"])


def horizontal_distance(first, second):
    return math.hypot(
        first["position"][0] - second["position"][0],
        first["position"][2] - second["position"][2],
    )


def rotation_delta(first, second):
    def wrapped(a, b):
        return abs((a - b + 180.0) % 360.0 - 180.0)

    return max(wrapped(a, b) for a, b in zip(first["rotation"], second["rotation"]))


def real_movement(before, after, threshold=MOVE_THRESHOLD):
    """Body translation only; yaw, rotation and camera look do not count."""
    return distance(before, after) > threshold


def wait_settled(shell, actor_id, timeout, what):
    """Wait for the body to hold its world pose for 0.35 s of game time."""
    deadline = time.monotonic() + timeout
    anchor = None
    since = None
    last_time = None
    last_pose = None
    while time.monotonic() < deadline:
        state, status = read_state(shell)
        pose = player_pose(state, actor_id)
        now = status_time(state)
        last_pose = pose
        if (
            pose
            and state.get("running")
            and not status.get("paused", state.get("paused"))
            and now > 0.05
            and pose["position"][1] < 2.5
        ):
            if last_time is not None and now < last_time:
                anchor = None
            if anchor is None:
                anchor, since, last_time = pose, now, now
            elif now > last_time:
                last_time = now
                if distance(anchor, pose) > 0.01:
                    anchor, since = pose, now
                elif now - since >= 0.35:
                    return pose
        else:
            anchor = None
        time.sleep(0.04)
    raise Failed(f"timed out waiting for {what}; last player pose: {last_pose}")


def poll_until(shell, actor_id, timeout, what, ready, observe=None):
    deadline = time.monotonic() + timeout
    last_pose = None
    while time.monotonic() < deadline:
        state, _status = read_state(shell)
        pose = player_pose(state, actor_id)
        check(pose is not None, f"{what}: Player is missing from runtime status")
        last_pose = pose
        now = status_time(state)
        if observe is not None:
            observe(pose, now)
        if ready(pose, now):
            return pose
        time.sleep(0.03)
    raise Failed(f"timed out waiting for {what}; last player pose: {last_pose}")


def check_player_record(shell, work, player_id, ticks, env, timeout):
    snapshot = record(shell, work, "first-person", ticks, env, timeout)
    by_id = {actor["id"]: actor for actor in snapshot.get("actors") or []}
    player = by_id.get(player_id)
    check(player is not None, f"built player snapshot lost Player: {sorted(by_id)}")
    rest_y = player["position"][1]
    check(
        abs(rest_y - FLOOR_REST_HEIGHT) <= FLOOR_TOLERANCE,
        f"built player did not rest on the floor: y={rest_y:.4f}, expected {FLOOR_REST_HEIGHT:.4f}",
    )
    check(
        abs(player["position"][0]) < 0.05 and abs(player["position"][2]) < 0.05,
        f"built player drifted off its spawn: {player['position']}",
    )
    print(
        f"ok   built player: {len(snapshot.get('actors') or [])} actors, "
        f"Player settled at y={rest_y:.4f} after {snapshot.get('ticks')} ticks"
    )
    return rest_y


def check_negative_look(shell, player_id, timeout):
    look_before = find_pose_or_fail(shell, player_id, "before look")
    send_input(shell, {"kind": "focus", "focused": True})
    turned = None
    try:
        deadline = time.monotonic() + min(timeout, 15.0)
        sent = 0
        while time.monotonic() < deadline:
            if sent < 16:
                send_input(shell, {"kind": "mouse_delta", "dx": 25.0, "dy": 0.0})
                sent += 1
                time.sleep(0.03)
            state, _status = read_state(shell)
            pose = player_pose(state, player_id)
            if pose is not None and rotation_delta(look_before, pose) >= 5.0:
                turned = pose
                break
            time.sleep(0.03)
    finally:
        send_input(shell, {"kind": "focus", "focused": False}, ok=False)
    check(turned is not None, "mouse look did not turn the first-person view")
    time.sleep(0.15)
    state, _status = read_state(shell)
    look_after = player_pose(state, player_id)
    check(look_after is not None, "Player disappeared during the look test")
    turn = rotation_delta(look_before, look_after)
    drift = distance(look_before, look_after)
    check(turn >= 5.0, f"look test turned less than 5 degrees: {turn:.2f}")
    check(drift <= 0.02, f"look-only input moved the Player body {drift:.4f} m")
    check(not real_movement(look_before, look_after), "camera-only look counted as movement")
    rotation_only = {
        "position": list(look_before["position"]),
        "rotation": [
            look_before["rotation"][0],
            look_before["rotation"][1] + 45.0,
            look_before["rotation"][2],
        ],
    }
    check(not real_movement(look_before, rotation_only), "rotation-only pose counted as movement")
    print(
        f"ok   negative camera-only look: turned {turn:.1f} deg, "
        f"body moved {drift:.4f} m (not movement)"
    )


def find_pose_or_fail(shell, player_id, when):
    state, _status = read_state(shell)
    pose = player_pose(state, player_id)
    check(pose is not None, f"Player is missing from runtime status {when}")
    return pose


def run_checks(shell, work, env, args):
    shell.run(
        f'create-project name="First Person Behavior" location="{work}" '
        "mode=ThreeD sample=first-person"
    )
    state = shell.run("sync-status")["state"]
    player = next((a for a in actors(state) if a.get("name") == "Player"), None)
    check(player is not None, "the first-person sample has no Player actor")
    player_id = player["id"]
    components = {
        part.get("component")
        for part in player.get("components") or []
        if isinstance(part, dict)
    }
    expected = {"CharacterController", "CharacterMotor", "Camera", "PlayerCamera"}
    check(
        expected <= components,
        f"the first-person sample lost player components: {sorted(expected - components)}",
    )

    recorded_y = check_player_record(
        shell, work, player_id, args.ticks, env, args.timeout
    )

    shell.run("run-project")
    rest_pose = wait_settled(shell, player_id, args.timeout, "initial floor settle")
    rest_y = rest_pose["position"][1]
    check(
        abs(rest_y - FLOOR_REST_HEIGHT) <= FLOOR_TOLERANCE,
        f"player did not settle on the floor: y={rest_y:.4f}, expected {FLOOR_REST_HEIGHT:.4f}",
    )
    check(
        abs(rest_y - recorded_y) <= 0.15,
        f"shell rest height {rest_y:.4f} differs from built player {recorded_y:.4f}",
    )
    print(f"ok   floor collision: settled at y={rest_y:.4f}")

    start = rest_pose
    shell.run(key("KeyW", True))
    try:
        poll_until(
            shell,
            player_id,
            args.timeout,
            "W to move the Player body",
            lambda pose, _now: horizontal_distance(start, pose) >= MOVE_DISTANCE,
        )
    finally:
        shell.run(key("KeyW", False), ok=False)
    walked = wait_settled(shell, player_id, args.timeout, "player to stop after W")
    moved_distance = distance(start, walked)
    check(
        moved_distance >= MOVE_DISTANCE,
        f"W moved the Player body only {moved_distance:.3f} m",
    )
    check(
        abs(walked["position"][1] - rest_y) <= 0.12,
        f"walking left the floor: y={walked['position'][1]:.4f}",
    )
    check(
        horizontal_distance(start, walked) >= MOVE_DISTANCE,
        f"W did not translate horizontally: {moved_distance:.3f} m",
    )
    check(real_movement(start, walked), "real movement check rejected W movement")
    print(f"ok   real movement: W moved the body {moved_distance:.3f} m")

    floor_y = walked["position"][1]
    jump = {"max_y": floor_y, "min_y": floor_y, "risen": False}
    shell.run(key("Space", True))
    try:

        def observe(pose, _now):
            y = pose["position"][1]
            if y > floor_y + 0.25:
                jump["risen"] = True
            if jump["risen"]:
                jump["max_y"] = max(jump["max_y"], y)
                jump["min_y"] = min(jump["min_y"], y)

        poll_until(
            shell,
            player_id,
            args.timeout,
            "jump and landing",
            lambda pose, _now: jump["risen"] and pose["position"][1] <= floor_y + 0.08,
            observe,
        )
    finally:
        shell.run(key("Space", False), ok=False)
    landed = wait_settled(shell, player_id, args.timeout, "player to settle after landing")
    rise = jump["max_y"] - floor_y
    check(jump["risen"] and rise >= 0.45, f"jump rose only {rise:.3f} m")
    check(
        abs(landed["position"][1] - floor_y) <= FLOOR_TOLERANCE
        and abs(landed["position"][1] - rest_y) <= 0.12,
        f"jump did not land on the floor: y={landed['position'][1]:.4f}",
    )
    check(
        jump["min_y"] >= floor_y - FLOOR_TOLERANCE,
        f"jump fell through the floor to y={jump['min_y']:.4f}",
    )
    print(
        f"ok   jump/landing: rose {rise:.3f} m, peak y={jump['max_y']:.4f}, "
        f"landed y={landed['position'][1]:.4f}"
    )

    check_negative_look(shell, player_id, args.timeout)
    shell.run("stop-project")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--shell", type=pathlib.Path, default=None)
    parser.add_argument("--timeout", type=float, default=180.0)
    parser.add_argument("--ticks", type=int, default=240)
    parser.add_argument("--keep", action="store_true", help="keep the work folder")
    args = parser.parse_args()

    exe = args.shell.resolve() if args.shell else find_shell()
    if exe is None:
        sys.exit("No blockloom-shell; build the workspace or pass --shell.")
    work = pathlib.Path(tempfile.mkdtemp(prefix="blockloom-first-person-"))
    env = dict(os.environ)
    env["BLOCKLOOM_DATA_DIR"] = str(work / "data")
    env["BLOCKLOOM_RUNTIME"] = "process"
    shell = Shell(exe, False, env)
    failure = None
    try:
        run_checks(shell, work, env, args)
    except (Failed, json.JSONDecodeError) as error:
        failure = error
        print(f"FAIL {error}")
    finally:
        try:
            shell.run("stop-project", ok=False)
        except Exception:
            pass
        try:
            shell.run("close-project", ok=False)
        except Exception:
            pass
        shell.close()
    if failure is None and not args.keep:
        shutil.rmtree(work, ignore_errors=True)
    else:
        print(f"work folder: {work}")
    sys.exit(1 if failure else 0)


if __name__ == "__main__":
    main()
