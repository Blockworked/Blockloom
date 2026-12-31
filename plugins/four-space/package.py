"""Stage the host library and generate the editor and block schemas from one catalog."""

import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ID = "com.blockworked.fourspace"
ROOT = Path(__file__).resolve().parents[2]
TARGET = ROOT / "target"
SHELL = TARGET / "debug" / ("blockloom-shell.exe" if sys.platform == "win32" else "blockloom-shell")
PACKAGE = TARGET / "plugins" / ID


def field(name, default="", **limits):
    kind = {bool: "bool", str: "text", int: "number"}[type(default)]
    if "options" in limits:
        kind = "choice"
    if name == "color":
        kind = "color"
    return dict(name=name, type=kind, default=default, **limits)


def schema():
    scene = dict(nodes=[], selected="", revision=0, slice=0, hints=False)
    component = dict(
        type_id="Space",
        display_name="Four space",
        fields=[
            dict(name="scene", type="opaque", default=scene),
            dict(name="textures", type="map", value=dict(type="asset", kind="image"), default={}),
        ],
    )
    commands, blocks, items = (
        [],
        [],
        [
            dict(
                kind="text",
                text="In a 3D scene add Four space to one actor at the origin. Use centimetres. Leave object blank for the selection. Blue wire outlines are projections.",
            )
        ],
    )
    obj = [field("object")]
    parent = field("parent")
    xyz = [field(k, 0) for k in "xyzw"]
    half = [field("h" + k, 25, min=1, max=10000) for k in "xyzw"]
    planes = ["XY", "XZ", "XW", "YZ", "YW", "ZW"]
    angle = [
        field("plane", "XW", options=planes),
        field("angle", 15),
        field("second", "YZ", options=planes),
        field("degrees", 0),
        field("frame", "World", options=["World", "Local"]),
    ]
    props = [
        parent,
        field("role", "Fixed", options=["Fixed", "Moving", "Sensor"]),
        field("color", "#58B8DA"),
    ]
    pair = obj + xyz + [field("other")] + [field("d" + k, 0) for k in "xyzw"]
    axes = list("XYZW")
    axis = field("axis", "W", options=axes)

    def command(name, title, args, panel=False, returns=None, editor_only=False):
        if panel or editor_only:
            commands.append(
                dict(
                    name=name,
                    summary=title,
                    args=args,
                    action={"do": "edit_scene_component", "component": "Space", "op": "edit." + name},
                )
            )
            if panel:
                items.append(
                    dict(
                        kind="command",
                        command=name,
                        label={
                            "place": "Position",
                            "size": "Dimensions",
                            "turn": "Turn",
                            "duplicate": "Duplicate",
                            "parent": "Parent",
                            "focus": "Reveal",
                            "remove": "Remove",
                            "select": "Select",
                            "view": "Slice",
                            "tilt": "Turn slice",
                            "align": "Reset view",
                            "material": "Material",
                        }.get(name, title),
                    )
                )
        if editor_only:
            return
        op = ("read." if returns else "run.") + name
        commands.append(
            dict(name="game_" + name, summary=title, args=args, action={"do": "module", "op": op})
        )
        short = {"turn": "Turn", "view": "Slice offset"}.get(name, title)
        label = short + "".join(" " + f["name"] + " {" + f["name"] + "}" for f in args)
        block = dict(
            type_id=name,
            kind="reporter" if returns else "statement",
            label=label,
            category="Four space",
            slots=args,
            command="game_" + name,
        )
        if returns:
            block["returns"] = {"type": returns}
        blocks.append(block)

    commands.append(
        dict(
            name="attach",
            summary="Choose an empty actor at the origin in a 3D scene.",
            args=[dict(name="actor", type="actor", default="")],
            action={"do": "add_component", "component": "Space"},
        )
    )
    items.append(dict(kind="command", command="attach", label="Create 4D scene"))
    command("inspect", "List objects and W ranges", [], True, editor_only=True)
    command("view", "Set slice offset in centimetres", [field("slice", 0), field("hints", True)], True)
    command("tilt", "Rotate slice around a pivot ID or the origin", [field("pivot")] + angle, True)
    command("align", "Return to the world W axis at zero", [], True)
    command("select", "Select by ID", obj, True)
    command("focus", "Center slice on object", obj, True)
    command("place", "Set local XYZW in centimetres", obj + xyz, True)
    command(
        "turn",
        "Rotate in degrees. For a double rotation choose two disjoint planes.",
        obj + angle,
        True,
    )
    command("size", "Set half sizes or ball radius (hx)", obj + half, True)
    command("paint", "Color", obj + [field("color", "#58B8DA")], True)
    command(
        "material",
        "Set local UV plane, tile period in cm and roughness in percent",
        obj
        + [
            dict(name="image", type="asset", kind="image", default=""),
            field("plane", "Faces", options=["Faces"] + planes),
            field("period", 100, min=1, max=100000),
            field("roughness", 65, min=5, max=100),
        ],
        True,
    )
    command("duplicate", "Copy primitive with offset", obj + [field("copy", "Twin")] + xyz, True)
    command("parent", "Change parent and keep world pose", obj + [parent], True)
    command("box4", "Add box", [field("id", "Box")] + xyz + half + props, True)
    command("ball", "Add ball", [field("id", "Ball")] + xyz + [field("radius", 25)] + props, True)
    command("remove", "Remove primitive", obj, True)
    hit = ["object", "owner", "revision", "ray"]
    command("pick", "Pick section", [field(k) for k in hit], editor_only=True)
    command("grab", "Grab visible part", obj)
    command("release", "Release grip", [])
    command("carry", "Move held root by", xyz)
    command("twist", "Turn held root", angle)
    command("held", "Held part", [], returns="text")
    command("held_root", "Held root", [], returns="text")
    command("hold_point", "Grip position in world cm", [axis], returns="number")
    command("root", "Root of part", obj, returns="text")
    command("sweep", "Test two parts moving together", pair, returns="text")
    command("slide", "Move by", obj + xyz)
    command("arc", "Move and turn together", obj + xyz + angle)
    command("pair", "Move together", pair)
    command("reset", "Restore scene", [])
    command("compare", "Restart in other dimension", [])
    command("test_slide", "Sweep by", obj + xyz, returns="text")
    command("test_pair", "Sweep together", pair, returns="text")
    command("test_turn", "Sweep turn", obj + angle, returns="text")
    command("test_arc", "Sweep move and turn", obj + xyz + angle, returns="text")
    command("last", "Last motion", [], returns="text")
    command("dimensions", "Active dimensions", [], returns="number")
    command("coordinate", "World position", obj + [axis], returns="number")
    command("basis", "World basis", obj + [field("from", "X", options=axes), axis], returns="number")
    command("extent", "World half extent", obj + [axis], returns="number")
    command("slice", "Slice offset", [], returns="number")
    command("normal", "Slice normal", [axis], returns="number")
    command("slice_center", "Slice origin", [axis], returns="number")
    command("slice_basis", "Slice basis", [field("from", "X", options=axes), axis], returns="number")
    command("selected", "Selection", [], returns="text")
    command("visible", "Has section", obj, returns="bool")
    command("contact", "Physical contact", obj + [field("other")], returns="text")
    command("contains", "Contains point", obj + xyz, returns="bool")
    command(
        "segment", "Point path from", obj + xyz + [field("d" + k, 0) for k in "xyzw"], returns="text"
    )
    ray = xyz[:3] + [field("dx", 0), field("dy", 0), field("dz", -1), field("reach", 64)]
    command("grab_ray", "Grab along ray (metres)", ray)
    command("ray", "Pick section (metres)", ray, returns="text")
    command("probe", "Section hit report (metres)", ray, returns="text")
    command(
        "probe_at",
        "Probe after tilt at offset (ray in metres)",
        [field("slice", 0), field("pivot")]
        + [{**f, "default": 0} if f["name"] == "angle" else f for f in angle]
        + ray
        + [field("format", "Object", options=["Object", "Label", "Report"])],
        returns="text",
    )
    command("hit_coordinate", "Hit in world cm (ray in metres)", ray + [axis], returns="number")
    return dict(
        components=[component],
        commands=commands,
        blocks=blocks,
        panels=[dict(name="space", title="Four space", items=items)],
        tools=[
            dict(
                name="pick",
                title="Pick 4D section",
                cast="cast",
                command="pick",
                args={k: "$hit." + k for k in hit},
            )
        ],
    )


def package():
    host = subprocess.check_output(["rustc", "-vV"], text=True).split("host: ")[1].splitlines()[0]
    lib = {"win32": "blockloom_four_space.dll", "darwin": "libblockloom_four_space.dylib"}.get(
        sys.platform, "libblockloom_four_space.so"
    )
    manifest = dict(
        format=1,
        id=ID,
        name="Four space",
        version="0.1.0",
        description="Bounded XYZW scenes with sections and swept motion.",
        license="AGPL-3.0-or-later",
        engine=">=0.0.1",
        tier="native",
        abi=1,
        sdk="^0.0",
        capabilities=["native-execution"],
        editor=dict(preview=True),
        runtime=dict(native={host: dict(library="native/" + lib)}),
        contributions=["schemas/space.json"],
    )
    PACKAGE.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=PACKAGE.parent) as td:
        stage = Path(td)
        (stage / "schemas").mkdir()
        (stage / "native").mkdir()
        shutil.copy2(TARGET / "release" / lib, stage / "native" / lib)
        catalog = json.dumps(schema(), indent=2)
        # Local packages are immutable, including after a rebuild in the same checkout.
        content = hashlib.sha256((stage / "native" / lib).read_bytes())
        content.update(catalog.encode())
        content.update(json.dumps(manifest).encode())
        if "--local" in sys.argv:
            manifest["version"] += "-local.g" + content.hexdigest()[:16]
        (stage / "plugin.json").write_text(json.dumps(manifest, indent=2))
        (stage / "schemas/space.json").write_text(catalog)
        subprocess.run(
            [SHELL, "--no-state", "--eval", "plugin-seal path=" + json.dumps(str(stage))], check=True
        )
        if PACKAGE.exists():
            shutil.rmtree(PACKAGE)
        stage.rename(PACKAGE)
    print(PACKAGE)


if __name__ == "__main__":
    package()
