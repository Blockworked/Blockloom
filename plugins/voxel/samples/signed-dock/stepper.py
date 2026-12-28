"""A five-body walker. Its gait is made of regular blocks in the project."""

import json
import uuid

from stock_project import PLUGIN, op, run, slot

PILOT_CONTROLS = {
    "Sit on walker": "north", "Leave walker": "rightthumb",
    "Step forward": "righttrigger2", "Step back": "lefttrigger2",
}
CREW_CONTROLS = {"Build walker": "select", "Block runner": "righttrigger", "Clear runner": "lefttrigger"}


def column(action):
    # Give each of the long stacks a separate column on the block canvas.
    return {"Build walker": 1900, "Step forward": 4400, "Step back": 7800,
            "Restore support": 11200}.get(action, 0)


def floor():
    return {
        "min_cell": [0, 0, 0], "size": [32, 16, 32], "streamed": False,
        "save_slot": "stepper",
        "edits": [
            "fill 0 0 0 22 0 8 stone",
            "fill 2 6 3 8 6 5 wood",
            "fill 2 4 3 4 5 5 stone",
            "fill 6 4 3 8 5 5 stone",
            "fill 0 1 0 10 1 0 wood",
            "fill 0 1 6 10 1 6 wood",
            "set 3 2 0 stone", "set 3 2 6 stone",
            "fill 3 3 0 3 3 6 stone",
        ],
    }


def read(name, *args):
    return op("PluginRead", PLUGIN, name, *args)


def body(*steps):
    return [{"id": uuid.uuid4().hex, "kind": step} for step in steps]


def when(condition, *steps):
    return {"type": "If", "condition": condition, "body": body(*steps)}


def machine(chassis):
    def joint(name):
        return read("voxel_joint_id", name)

    steps = [run("assemble_voxels", 2, 6, 3, 8, 6, 5, "chassis", "kinematic")]
    links = [
        run("set_voxel_assembly_authority", chassis, "dynamic"),
        run("voxel_face_socket", chassis, "travel_a", "bottom", 1, 0, 1, 1, 0, 0),
        run("voxel_face_socket", chassis, "travel_b", "bottom", 5, 0, 1, 1, 0, 0),
    ]
    drives = []
    for x, z, travel, rise in [(3, 0, "travel_a", "rise_a"), (7, 2, "travel_b", "rise_b")]:
        # The short rear guide keeps the chassis over its foot without motor power.
        reach = 0.9 if z == 0 else 0.025
        carriage = read("voxel_assembly_id", travel)
        foot = read("voxel_assembly_id", rise)
        if z == 2:
            # The two runners overlap in empty space. Extract one before placing the other.
            for side in (2, 8):
                steps.extend([
                    run("fill_voxels", 0, 1, side, 10, 1, side, "wood"),
                    run("set_voxel", x, 2, side, "stone"),
                ])
            steps.append(run("fill_voxels", x, 3, z, x, 3, z + 6, "stone"))
        steps.extend([
            run("assemble_voxels", x - 1, 4, 3, x + 1, 5, 5, travel, "kinematic"),
            run("assemble_voxels", 0, 1, z, 10, 3, z + 6, rise, "kinematic"),
        ])
        links.extend([
            run("set_voxel_assembly_authority", carriage, "dynamic"),
            run("set_voxel_assembly_authority", foot, "dynamic"),
            run("voxel_face_socket", carriage, travel, "top", 1, 1, 1, 1, 0, 0),
            run("voxel_face_socket", carriage, rise, "bottom", 1, 0, 1, 0, 1, 0),
            run("voxel_face_socket", foot, rise, "top", x, 2, 4 - z, 0, 1, 0),
            run("join_voxel_assembly", carriage, travel, chassis, travel, travel, "slider", -reach, reach),
            run("join_voxel_assembly", foot, rise, carriage, rise, rise, "slider", -0.25, 0.7),
        ])
        drives.append(run("drive_voxel_joint", joint(travel), "off", 0,
                          195000, 4000000, 1350000, op("True")))
        drives.append(run("drive_voxel_joint", joint(rise), "off", 0,
                          950000, 64000000, 10000000, op("True")))
    drives.append(run("add_voxel_group_seat", chassis, "driver", 3, 0, 1, joint("travel_a"),
                      json.dumps(["rise_a", "travel_b", "rise_b"]), 0, 0.25, 3.2))
    # ID reporters read the last published members and joints.
    def publish():
        return {"type": "Wait", "duration": slot(0.1)}

    return when(op("Eq", chassis, 0), *steps, publish(), *links, publish(), *drives)


def var(name):
    return {"kind": "Var", "name": name}


def remember(name, value):
    return {"type": "SetVariable", "name": name, "value": slot(value)}


def field(record, key):
    return op("RecordField", key, var(record))


def all_of(*terms):
    if len(terms) == 1:
        return terms[0]
    return op("And", terms[0], all_of(*terms[1:]))


def planted(foot):
    return all_of(field(foot, "ready"), op("Gt", field(foot, "ny"), 0.8),
                  op("Gt", field(foot, "impulse"), 0))


def near(value, target, slack=0.075):
    return op("And", op("Gt", value, target - slack), op("Lt", value, target + slack))


def stop(reason):
    return [remember("Result", reason), remember("Phase", -1)]


def repair(floor):
    # Retract the hanging foot before placing terrain. Both runners share a level chassis.
    a, b = "Foot A", "Foot B"
    aboard = op("Not", op("Eq", read("voxel_pilot_status"), "none"))
    high = all_of(planted(a), field(b, "ready"), op("Eq", field(b, "support"), ""),
                  op("Gt", op("Sub", field(b, "position"), field(a, "position")), 0.2))
    raise_foot = {
        "type": "While",
        "condition": all_of(aboard, op("Lt", var("Pulses"), 48), op("Eq", var("Phase"), 0)),
        "body": body(
            run("drive_voxel_pilot_group", "[0,0,0,0.285]"),
            {"type": "Wait", "duration": slot(0.033)},
            remember(a, read("voxel_joint_state", "rise_a", "a")),
            remember(b, read("voxel_joint_state", "rise_b", "a")),
            remember("Pulses", op("Add", var("Pulses"), 1)),
            when(all_of(op("Gte", var("Pulses"), 6), high), remember("Phase", 1)),
        ),
    }
    return when(op("Eq", var("Walking"), 0),
                remember("Walking", 1), remember("Phase", 0), remember("Pulses", 0),
                remember("Result", "No clearance: sit down and check the front foot"),
                raise_foot,
                when(all_of(aboard, op("Eq", var("Phase"), 1)), *floor, remember("Result", "Floor restored")),
                when(aboard, run("drive_voxel_pilot", "off", 0)),
                remember("Walking", 0), {"type": "Say", "text": var("Result")})


def walk(name, key, stride, suffix):
    phase, pulses = var("Phase"), var("Pulses")
    first, second = "Foot A", "Foot B"
    height = 0.285

    def stage(n, targets, done, loaded=None, plant=None):
        checks = []
        if loaded:
            valid = all_of(planted(loaded), op("Eq", field(loaded, "support"), field("Plant", "support")))
            side = "Front" if loaded == first else "Rear"
            checks.append(when(op("Not", valid), *stop(f"{side} lost support: check the floor")))
        change = [remember("Phase", (n + 1) % 7), remember("Pulses", 0), remember("Contacts", 0)]
        if plant:
            # Do not raise the other foot on the first impact of a landing.
            checks.append(when(done, remember("Contacts", op("Add", var("Contacts"), 1))))
            checks.append(when(op("Not", done), remember("Contacts", 0)))
            done = op("Gte", var("Contacts"), 3)
            # Retain the solved local point, normal, incarnation and shape revision together.
            change.append(remember("Plant", var(plant)))
        if n == 2:
            checks.append(when(all_of(op("Gte", pulses, 7), near(horizontal, 0, 0.028)),
                               *stop("Blocked: clear the stop or reverse")))
        timeout = ["Both feet", "Front lift", "Front slide", "Front landing",
                   "Rear lift", "Rear slide", "Rear landing"][n]
        checks.extend([
            when(op("Gt", pulses, 50), *stop(f"{timeout} stalled: check clearance and footing")),
            when(op("Gte", phase, 0),
                 run("drive_voxel_pilot_group", json.dumps(targets)),
                 when(all_of(op("Gte", pulses, 6), done), *change)),
        ])
        return when(op("Eq", phase, n), *checks)

    def lifted(foot):
        return all_of(op("Gt", field(foot, "position"), 0.18),
                      op("Eq", field(foot, "support"), ""))

    horizontal = op("Sub", field("Travel A", "position"), field("Travel B", "position"))
    stages = [
        stage(0, [0, 0, 0, 0], all_of(planted(first), planted(second)), plant=second),
        stage(1, [0, height, 0, 0], lifted(first), second),
        stage(2, [stride, height, 0, 0], all_of(lifted(first), near(horizontal, stride)), second),
        stage(3, [stride, 0, 0, 0], planted(first), second, first),
        stage(4, [stride, 0, 0, height], lifted(second), first),
        stage(5, [0, 0, 0, height], all_of(lifted(second), near(horizontal, 0)), first),
        stage(6, [0, 0, 0, 0], planted(second), first, second),
    ]
    cycle = [
        remember(first, read("voxel_joint_state", "rise_a", "a")),
        remember(second, read("voxel_joint_state", "rise_b", "a")),
        remember("Travel A", read("voxel_joint_state", "travel_a", "a")),
        remember("Travel B", read("voxel_joint_state", "travel_b", "a")),
        remember("Pulses", op("Add", pulses, 1)),
        when(op("Eq", read("voxel_pilot_status"), "none"), *stop("No pilot: sit down first")),
        # Descend so a transition only affects the next observation.
        *reversed(stages),
        {"type": "Wait", "duration": slot(0.033)},
    ]
    loop = {"type": "While", "condition": all_of(op("ActionDown", name + suffix), op("Gte", phase, 0)),
            "body": body(*cycle)}
    drive = when(op("Eq", var("Walking"), 0),
                 remember("Walking", 1), remember("Phase", 0), remember("Pulses", 0), remember("Contacts", 0),
                 remember("Result", "Stopped"), loop,
                 when(op("Not", op("Eq", read("voxel_pilot_status"), "none")),
                      run("drive_voxel_pilot", "off", 0)),
                 remember("Walking", 0),
                 when(op("Lt", phase, 0), {"type": "Say", "text": var("Result")}))
    return name, key, [drive]


def actions(sh):
    for variable in ["Walking", "Phase", "Pulses", "Contacts", "Foot A", "Foot B",
                     "Travel A", "Travel B", "Plant", "Result"]:
        sh("create-variable", name=variable, scope="actor")
    return bindings()


def bindings(suffix=""):
    chassis = read("voxel_assembly_id", "chassis")

    def rails(x, y, end, height, z, material):
        return [run("fill_voxels", x, y, side, end, height, side, material) for side in (z, z + 6)]

    def trenches(material):
        # Allow for small yaw errors so a rail cannot balance on a neighbouring cell.
        return [run("fill_voxels", 0, 0, lo, 22, 0, hi, material) for lo, hi in [(1, 3), (7, 8)]]

    return [
        ("Build walker", "G", [machine(chassis)]),
        ("Sit on walker", "P", [run("mount_voxel_pilot", chassis, "driver")]),
        ("Leave walker", "O", [run("dismount_voxel_pilot")]),
        walk("Step forward", "I", 0.65, suffix),
        walk("Step back", "J", -0.65, suffix),
        ("Block runner", "F", rails(11, 1, 11, 2, 0, "glow")),
        ("Clear runner", "K", rails(11, 1, 11, 2, 0, "air")),
        ("Cut support", "T", trenches("air")),
        ("Restore support", "U", [repair(trenches("stone"))]),
        ("Check walker", "M", [{"type": "Say", "text": var("Result")}]),
    ]
