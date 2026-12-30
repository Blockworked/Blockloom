#!/usr/bin/env python3
"""Make a first-person sluice with stock VOXEL and Living world blocks."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import uuid

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from stock_project import PLUGIN, add_script, command, create, op, player, run, slot


WET_AT = 500
LATENT = 250
HOT_AT = 1000 + LATENT
WORLD = {
    "min_cell": [-32, 0, 0], "size": [64, 32, 32], "origin": [0, 0, 0],
    "seed": 221, "preset": "empty", "surface": "cubes", "solid": True,
    "voxel_size": 1, "streamed": False, "persistent": False, "lighting": False,
    "ticks": False, "gpu_meshing": False, "visual_lod": False, "distant_chunks": 0,
    "palette_density": [1000, 1500, 1500, 1300, 1000],
    "palette_colors": ["#52667A", "#FF8235", "#2CD3AD", "#D0B678",
                       "#A57353", "#34827C", "#FFF085"],
    "edits": [
        "fill -8 0 0 16 0 22 stone", "fill -1 0 1 -1 0 19 wood",
        "fill -8 1 0 -8 3 22 stone", "fill 16 1 0 16 3 22 stone",
        "fill -7 1 0 15 3 0 stone", "fill -7 1 22 15 3 22 stone",
        "fill -7 1 6 -2 3 6 stone", "fill 1 1 6 15 3 6 stone",
        "fill -2 1 6 -2 4 6 sand", "fill 1 1 6 1 4 6 sand",
        "fill -1 3 6 0 3 6 wood", "fill 0 1 5 0 2 5 stone",
        "set -1 1 6 dirt", "set -1 4 6 glow", "set 0 4 6 glow",
        "fill -2 0 2 0 0 3 glow", "fill -2 1 1 -2 2 1 glow",
        "fill 0 1 1 0 2 1 glow", "fill -2 3 1 0 3 1 glow", "set -1 1 1 glow",
        "fill -7 4 6 -3 4 6 wood", "fill 2 4 6 5 4 6 wood",
        "fill -7 1 7 -7 4 7 sand", "fill 5 1 7 5 4 7 sand",
        "fill -2 0 8 -2 0 19 sand", "fill 0 0 8 0 0 19 sand",
        "fill -3 0 7 -3 0 14 wood", "set -3 1 9 dirt",
        "fill -4 0 9 -4 0 9 glow", "fill -4 0 10 -4 0 14 sand",
        "fill 7 1 11 8 3 12 stone", "fill 7 4 11 8 4 12 sand",
        "fill 7 5 8 8 5 15 wood", "fill 6 0 8 9 0 15 wood",
        "fill 6 0 11 9 0 12 sand", "fill 7 0 15 8 0 15 glow",
        "fill 16 3 0 16 3 22 wood", "fill -8 3 0 -8 3 22 wood",
        *[f"fill 16 1 {z} 16 4 {z} sand" for z in (4, 9, 14, 19)],
        *[f"set 16 5 {z} glow" for z in (4, 9, 14, 19)],
    ],
}
LIVING = {
    "enabled": True, "saves": "asked", "clock": {"tick_millis": 50},
    "regions": [{"id": "yard", "fields": {"valve": 0, "cut": 1, "heat": 0,
                                          "spill": 1, "ballast": 0}}],
    "materials": {
        "version": 1, "region": "yard", "checkpoint_plugin": PLUGIN,
        "carried_cell": "cistern", "grams_per_drop": 10000,
        "sites": [{"cell": "bank", "valve": "spill", "from": [-1, 1, 6],
                   "to": [0, 1, 6], "before": 2, "after": 3},
                  {"cell": "apron", "valve": "cut", "from": [-3, 1, 9],
                   "to": [-4, 1, 9], "before": 2, "after": 3}],
        "cells": [{"id": "left", "capacity": 10000, "water": 10000},
                  {"id": "right", "capacity": 10000},
                  {"id": "bank", "capacity": 2000, "wet_at": WET_AT,
                   "latent": LATENT, "heater": "heat", "strength": 1300},
                  {"id": "apron", "capacity": 1500},
                  {"id": "lintel", "capacity": 1, "rests_on": "bank", "load": 200},
                  {"id": "cistern", "capacity": 3200}],
        "links": [{"from": 0, "to": 1, "valve": "valve", "rate": 120},
                  {"from": 1, "to": 2, "valve": "cut", "rate": 120},
                  {"from": 1, "to": 3, "valve": "spill", "watch": "bank",
                   "when": "failed", "rate": 12},
                  {"from": 1, "to": 5, "valve": "ballast", "pump": True,
                   "watch": "bank", "when": "hot", "rate": 3200}],
    },
}


def body(*steps):
    return [{"id": uuid.uuid4().hex, "kind": step} for step in steps]


def read(name, *args):
    return op("PluginRead", PLUGIN, name, *args)


def tank(field):
    return read("read_voxel_tank", "cistern", field)


def water(cell):
    return op("Verb", "living_field", "water", "@" + cell)


def act(verb, *args):
    return {"type": "Verb", "verb": verb, "args": [slot(x) for x in args]}


def wait(duration):
    return {"type": "Wait", "duration": slot(duration)}


def until(condition):
    return {"type": "WaitUntil", "condition": condition}


def store(name, value):
    return {"type": "SetVariable", "name": name, "value": slot(value)}


def var(name):
    return {"kind": "Var", "name": name}


def label(name, text, anchor, top=20):
    return [
        {"type": "ShowLabel", "element": slot(name), "text": slot(text), "anchor": anchor,
         "x": slot(0), "y": slot(top if anchor == "Top" else -20), "width": slot(552),
         "height": slot(40), "parent": slot("")},
        {"type": "SetUiProp", "prop": "Background", "element": slot(name),
         "value": slot("#101725ec")},
        {"type": "SetUiProp", "prop": "Padding", "element": slot(name), "value": slot(10)},
    ]


def caption(name, text):
    return {"type": "SetUiProp", "prop": "Text", "element": slot(name), "value": slot(text)}


def gauges(sh):
    def block(name, color, at, size):
        made = sh("add-actor", shape="Cuboid", name=name)
        actor = made["id"] if isinstance(made, dict) else made
        sh("set-actor-visual", actorId=actor, visual={"shape": "Cuboid", "color": color, "size": size})
        sh("set-actor-placement", actorId=actor, placement={"position": at})
        return actor

    bindings = []
    for cell, x, width, color, prop, full in (
        ("left", -4, 3.2, "#1898EE", "water", 10000),
        ("apron", -1.5, 0.55, "#16E2DF", "water", 1500),
        ("right", 3.5, 2.5, "#1898EE", "water", 10000),
        ("bank", 1.5, 0.55, "#FF5934", "heat", HOT_AT),
    ):
        block("Recess", "#172D40", [x, 2.5, 7.1], [width + 0.22, 3, 0.18])
        block("Sill", "#C4D2DA", [x, 1.12, 7.35], [width + 0.22, 0.25, 0.7])
        for y in (1.90, 2.55, 3.20, 3.85):
            block("Scale", "#FFECC4", [x - width / 2 + 0.1, y, 7.52], [0.32, 0.065, 0.16])
        gauge = block(cell.capitalize() + " gauge", color, [x, -0.1, 7.32], [width, 2.68, 0.22])
        bindings.append({"actor": gauge, "cell": cell, "property": prop,
                         "travel_mm": [0, 2600, 0], "full": full})
    bank = block("Water in the cut", "#20A9EA", [-2.5, 0.77, 11.0], [0.96, 0.43, 7.8])
    bindings.append({"actor": bank, "cell": "bank", "property": "water",
                     "travel_mm": [0, 420, 0], "full": 900})
    return bindings


def scripts(sh):
    for name in ["Ticket", "Cut receipt", "Beam ready", "Checkpoint", "Pump stock"]:
        sh("create-variable", name=name, scope="actor")
    start = {"type": "WhenStarted"}
    valve = act("living_set", "valve", "yard", 1)
    heater = act("living_set", "heat", "yard", 1)
    channel = ("dirt", -3, 1, 9, "grass", "-x")
    dug = read("voxel_material_present", *channel)

    def cut():
        return [
            store("Cut receipt", read("voxel_material_probe", *channel)),
            {"type": "If",
             "condition": op("Eq", read("voxel_material_installed", var("Cut receipt")), "ready"),
             "body": body(run("voxel_material_transition", var("Cut receipt")))},
        ]

    status = read("voxel_material_installed", var("Ticket"))
    ready = op("Eq", status, "ready")
    saved = op("Verb", "living_field", "saved_tick", "@bank")
    saving = op("Verb", "living_field", "saving", "@bank")
    error = op("Verb", "living_field", "save_error", "@bank")
    present = read("voxel_material_present", "dirt", -1, 1, 6, "grass", "+x")
    restored = op("And", op("Gte", saved, 0), present)
    installed = op("Or", op("Eq", status, "installed"), restored)
    probe = read("voxel_material_probe", "dirt", -1, 1, 6, "grass", "+x")
    wet = op("Eq", op("Verb", "living_field", "wet", "@bank"), 1)
    failed = op("Eq", op("Verb", "living_field", "failed", "@bank"), 1)
    hot = op("Eq", op("Verb", "living_field", "hot", "@bank"), 1)
    heat = op("Verb", "living_field", "heat", "@bank")
    tip = read("cast_voxel_assembly", tank("assembly"), 8.5, 7, 15.5, 0, -1, 0, 1.5)
    x = op("ActorPosition", "Walker", "X")
    z = op("ActorPosition", "Walker", "Z")
    goal = op("And", op("Lt", z, 4), op("And", op("Gte", x, -2), op("Lt", x, 1)))
    gauge = op("Join", "Bank ", water("bank"), "   Heat ", heat,
               "   Load ", op("Mul", water("cistern"), 10), " kg")
    stores = op("Join", "Left ", water("left"), "  Right ", water("right"),
                "  Spill ", water("apron"), "  ", var("Checkpoint"))
    online = until(op("Eq", var("Beam ready"), 1))
    loaded = op("Gt", tank("stored"), 0)
    assemble = run("assemble_voxel_tank", 7, 5, 8, 8, 5, 15, "cistern",
                   1, 0, 7, 3200, 10000)

    add_script(sh, 0, start,
               *label("Keys", "V  Open valve    E  Dig the orange bank", "Bottom"),
               *label("Gauge", "Preparing the beam", "Top"),
               *label("Stores", "Waiting for the water gauges", "Top", top=62),
               wait(0.25),
               {"type": "If", "condition": op("Eq", read("voxel_assembly_id", "cistern"), 0),
                "body": body(assemble)},
               wait(0.1), until(op("Eq", tank("ready"), 1)), store("Beam ready", 1),
               {"type": "Forever", "body": body(
                   store("Checkpoint", "K Save"),
                   {"type": "If", "condition": op("Gte", saved, 0),
                    "body": body(store("Checkpoint", op("Join", "K Saved ", saved)))},
                   {"type": "If", "condition": op("Eq", saving, 1),
                    "body": body(store("Checkpoint", "Saving"))},
                   {"type": "If", "condition": op("Gt", op("Length", error), 0),
                    "body": body(store("Checkpoint", "K Retry save"))},
                   caption("Gauge", gauge), caption("Stores", stores), wait(0.1))})
    add_script(sh, 0, start,
               online, until(op("Gt", water("right"), 0)),
               caption("Keys", "E  Dig left. Keep the gold square clear."),
               until(dug),
               caption("Keys", f"Channel cut. The bank yields at {WET_AT} drops."),
               until(failed), caption("Keys", "Bank wet. Keep the right socket clear."),
               {"type": "Forever", "body": body(
                   {"type": "If", "condition": restored, "body": body({"type": "EscapeLoop"})},
                   store("Ticket", probe),
                   {"type": "If", "condition": ready, "body": body(
                       run("voxel_material_transition", var("Ticket")), {"type": "EscapeLoop"})},
                   wait(0.1))},
               until(installed),
               caption("Keys", f"Spillway open. H  Heat the bank to {HOT_AT}."),
               until(op("Or", hot, loaded)), caption("Keys", "Bank hot. Look right. B  Load the beam."),
               until(loaded), act("living_set", "ballast", "yard", 0),
               act("living_set", "heat", "yard", 0),
               until(op("Eq", tip, -1)), caption("Keys", "Beam tipped. Follow the wooden path with W."),
               until(goal), caption("Keys", "Lock complete. You reached the gold marker."), x=1300)

    def load():
        allowed = op("And", wet, op("And", hot, installed))
        empty = op("And", op("Eq", tank("ready"), 1), op("Eq", tank("stored"), 0))
        fill = act("living_set", "ballast", "yard", 1)
        return {"type": "If", "condition": op("And", allowed, empty), "body": body(fill)}

    routes = [("Open valve", "V", [valve]), ("Cut channel", "E", [online, *cut()]),
              ("Heat bank", "H", [heater]),
              ("Load beam", "B", [online, load()]),
              ("Save lock", "K", [online, act("living_save")])]
    for index, (name, key, steps) in enumerate(routes):
        sh("create-input-action", name=name)
        sh("add-input-binding", name=name, binding=key)
        add_script(sh, 2 * index, {"type": "WhenActionPressed", "action": name}, *steps, x=2400)

    def expect(value, wanted, message):
        return act("expect", op("Eq", value, wanted), message)

    def advance(metres):
        return {"type": "ControllerMove", "mode": "Move", "x": slot(0), "y": slot(0), "z": slot(-metres)}

    ground = op("Add", op("Add", water("left"), water("right")),
                op("Add", water("bank"), op("Add", water("apron"), water("lintel"))))
    total = op("Add", ground, water("cistern"))
    gate = read("voxel_at", -1, 1, 6)
    socket = read("voxel_at", 0, 1, 6)
    add_script(sh, 0, {"type": "WhenTestRuns", "name": "Open the lock and load the beam"},
               load(), wait(1),
               expect(gate, 2, "The dry gate is missing"),
               expect(socket, 0, "The receiving cell is full"),
               expect(read("voxel_at", -4, 1, 9), 0, "The excavated soil has nowhere to go"),
               expect(water("bank"), 0, "The closed valve leaks"),
               expect(water("apron"), 0, "Water bypassed the closed spillway"),
               expect(op("Verb", "living_field", "supported", "@bank"), 200, "Missing lintel load"),
               expect(water("left"), 10000, "Water inventory changed before play"),
               expect(total, 10000, "Water inventory changed before play"),
               expect(op("Add", tank("stored"), water("cistern")), 0,
                      "The pump ran before the gate opened"),
               {"type": "SetMotor", "property": "Enabled", "value": slot(0)},
               wait(0.1), advance(14), wait(0.1),
               act("expect", op("And", op("Gt", z, 7), op("Lt", z, 8)), "The dry gate did not stop Walker"),
               valve, load(), wait(1.6),
               act("expect", op("Gt", water("right"), 0), "No water reached the second vessel"),
               expect(water("bank"), 0, "The sealed channel leaked"),
               expect(gate, 2, "The gate opened without cutting the channel"),
               expect(read("voxel_at", -3, 1, 9), 2, "The channel has no plug"),
               expect(op("Add", tank("stored"), water("cistern")), 0,
                      "The pump moved water through a closed gate"),
               expect(ground, 10000, "The closed gate changed ground stock"),
               expect(total, 10000, "Water inventory changed before cutting"),
               *cut(), wait(0.25),
               act("expect", dug, "The channel collider has not moved"),
               expect(op("Verb", "living_field", "moved", "@apron"), 1,
                      "The channel has no accepted site"),
               expect(read("voxel_at", -3, 1, 9), 0, "The old plug remained"),
               expect(read("voxel_at", -4, 1, 9), 3, "The excavated soil went missing"),
               run("voxel_material_transition", var("Cut receipt")), wait(0.1),
               act("expect", dug, "A duplicate cut removed the channel"),
               expect(read("voxel_at", -3, 1, 9), 0, "A duplicate cut refilled the plug"),
               expect(read("voxel_at", -4, 1, 9), 3, "A duplicate cut moved the soil twice"),
               expect(op("Verb", "living_field", "moved", "@apron"), 1,
                      "A duplicate cut moved the site twice"),
               *cut(), wait(2.15),
               act("expect", wet, "The bank stayed dry"), expect(status, "installed", "Gate unavailable"),
               act("expect", failed, "The wet support did not yield"),
               act("expect", present, "The new gate has no installed support"),
               expect(op("Verb", "living_field", "moved", "@bank"), 1,
                      "The bank has no accepted site"),
               act("expect", op("Gt", water("apron"), 0), "The new spillway stayed dry"),
               expect(gate, 0, "The passage is blocked"), expect(socket, 3, "The wet gate is missing"),
               expect(total, 10000, "Water inventory changed"),
               expect(tank("ready"), 1, "The beam cannot carry ballast"),
               expect(heat, 0, "The idle heater supplied energy"),
               act("living_set", "valve", "yard", 0), load(), wait(0.2),
               expect(tank("stored"), 0, "A cold bank unlocked the beam"),
               expect(water("cistern"), 0, "The blocked transfer spent water"),
               expect(ground, 10000, "A cold bank debited ground stock"),
               expect(total, 10000, "A cold bank changed the water total"),
               heater, wait(1.08),
               act("expect", op("And", op("Gte", heat, 1000), op("Lt", heat, HOT_AT)),
                   "The bank missed the phase change"), load(), wait(0.1),
               expect(tank("stored"), 0, "The beam unlocked before heating finished"),
               expect(water("cistern"), 0, "A partial heater spent water"),
               expect(ground, 10000, "A partial heater debited ground stock"),
               expect(total, 10000, "A partial heater changed the water total"),
               wait(0.4), act("expect", hot, "The bank stayed cold"),
               act("expect", op("Gt", heat, HOT_AT), "No heat above the phase threshold"),
               act("expect", op("Gt", tip, 0), "The dry end is missing"),
               store("Pump stock", water("left")), load(), wait(1.2),
               expect(tip, -1, "The loaded end stayed level"),
               expect(tank("stored"), 3200, "The beam is empty"),
               expect(water("cistern"), 3200, "Missing carried water"),
               expect(ground, 6800, "Ballast was not debited on the ground"),
               expect(water("left"), var("Pump stock"),
                      "The ballast pump drew from the wrong vessel"),
               act("expect", op("Lt", heat, HOT_AT), "The bank did not cool after loading"),
               expect(total, 10000, "Ballast changed the water total"),
               load(), advance(4.2), wait(0.1),
               expect(tank("stored"), 3200, "A second load changed the beam"),
               expect(water("cistern"), 3200, "A second load moved water twice"),
               expect(ground, 6800, "A second load changed ground stock"),
               expect(total, 10000, "A second load changed the water total"),
               act("expect", goal, "Walker could not reach the gold marker"),
               act("pass_test"), x=3500)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--name", default="Material Lock")
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--shell", default=os.getenv("BLOCKLOOM_SHELL", "blockloom-shell"))
    parser.add_argument("--no-build", action="store_true")
    args = parser.parse_args()
    if (not args.name.strip() or args.name.strip() != args.name
            or Path(args.name).name != args.name or args.name in (".", "..")):
        parser.error("Invalid project name: use a single folder name")
    project = args.folder.resolve() / args.name
    if project.is_symlink() or project.is_relative_to(args.package.resolve()):
        parser.error("Unsafe output folder: choose an unused path outside the package")
    schema = args.package / "schemas/voxel.json"
    if not all(p.is_file() for p in [args.package / "plugin.json", args.package / "engine/Cargo.toml", schema]):
        parser.error("Missing sealed package: pass the installed VOXEL adapter folder")
    blocks = {b["type_id"] for b in json.loads(schema.read_text())["blocks"]}
    missing = {"voxel_material_probe", "voxel_material_transition", "voxel_material_installed",
               "voxel_material_present", "voxel_assembly_id",
               "assemble_voxel_tank", "transfer_voxel_tank", "read_voxel_tank"} - blocks
    if missing:
        parser.error(f"Missing {', '.join(sorted(missing))}: install a VOXEL build with material blocks")
    with subprocess.Popen([args.shell, "--no-state"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, text=True) as process:
        def sh(name_, **fields):
            return command(process, name_, **fields)

        try:
            folder = create(sh, args, None)
            sh("set-background", color="#A9D3E6")
            sh("set-lighting", lighting={"light_direction": [-7, 13, 9], "ambient_brightness": 540,
                                        "ambient_color": "#DBEBFF", "light_color": "#FFF0D8",
                                        "illuminance": 10000})
            sh("set-plugin-resource", resource=f"{PLUGIN}/world", payload=WORLD)
            actor = player(sh, folder, [-0.5, 1.92, 17.5], "first")
            sh("set-character-controller", actorId=actor,
               controller={"radius": 0.32, "height": 1.72, "skin_width": 0.04})
            sh("set-character-motor", actorId=actor,
               motor={"owner": "Player", "space": "Camera", "turn_speed": 0, "jump_height": 0})
            scripts(sh)
            bindings = gauges(sh)
            sh("set-living-world", world={**LIVING, "materials": {**LIVING["materials"], "bindings": bindings}})
            sh("select-actor", actorId=actor)
            sh("save-project")
            sh("plugin-sync", offline=True)
            sh("close-project")
            sh("open-project", path=str(folder))
            check = sh("check-living-world")
            if check["problems"]:
                raise RuntimeError(check)
            validation = sh("validate-project")
            if not validation["valid"]:
                raise RuntimeError(validation["issues"])
            result = {"project": str(folder), "actor": actor, "check": check, "validation": validation}
            if not args.no_build:
                result["runtime"] = sh("build-project-runtime")
            print(json.dumps(result))
        finally:
            sh("close-project")


if __name__ == "__main__":
    main()
