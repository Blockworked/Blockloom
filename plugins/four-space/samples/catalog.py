#!/usr/bin/env python3
"""Exercise the sealed package through ordinary blocks and through actor scripts."""

import json
import os
import time
from pathlib import Path
from tempfile import TemporaryDirectory

from build import HERE, ID, PACKAGE, blank, editor
from verify import stop


def episodes():
    data = json.loads((PACKAGE / "schemas/space.json").read_text())
    blocks = {b["type_id"]: b for b in data["blocks"]}

    def invoke(op, **fields):
        b = blocks[op]
        defaults = {"object": "Root", "other": "Other"}
        if op in ("probe", "probe_at", "ray", "hit_coordinate", "grab_ray"):
            defaults["z"] = 4
        args = [fields.get(f["name"], defaults.get(f["name"], f["default"])) for f in b["slots"]]
        return op, args, b.get("returns", {}).get("type")

    groups = [
        [
            invoke("box4", id="Root", role="Moving"),
            invoke("duplicate", copy="Other", x=300),
            invoke("ball", id="Dot", role="Moving", x=-150),
            invoke("radius", object="Dot", radius=20),
            invoke("parent", object="Dot", parent="Root"),
            invoke("assign", object="Dot", role="Moving"),
            invoke("remove", object="Dot"),
            invoke("size", hw=30),
            invoke("paint", color="#DA6A55"),
            invoke("material", image="assets/weave.png", plane="XW"),
            invoke("select"),
            invoke("view", slice=3),
            invoke("tilt", pivot="Root"),
            invoke("focus"),
            invoke("align"),
            invoke("place", x=1),
            invoke("slide", w=1),
            invoke("pair", x=1, dx=-1),
            invoke("turn", angle=10, degrees=5),
            invoke("arc", angle=-10, degrees=-5, x=1),
            invoke("grab"),
            invoke("carry", w=-1),
            invoke("twist", angle=5),
            invoke("release"),
            invoke("grab_ray"),
        ],
        [invoke(name) for name, b in blocks.items() if b["kind"] == "reporter"],
        [invoke("release"), invoke("compare"), invoke("compare"), invoke("reset")],
    ]
    assert {op for group in groups for op, _, _ in group} == set(blocks)
    return groups


def literal(value):
    kind = "Text" if isinstance(value, str) else "Bool" if isinstance(value, bool) else "Number"
    return {"kind": kind, "value": value}


def blocks(sh, groups):
    strand = sh("add-strand", x=0, y=0, instruction={"type": "WhenStarted"})
    key = strand["id"] if isinstance(strand, dict) else strand
    steps = []
    for group in groups:
        for op, args, returns in group:
            if returns:
                read = {
                    "kind": "Op",
                    "op": "PluginRead",
                    "args": list(map(literal, [ID, op, *args])),
                    "saved": literal(""),
                }
                steps.append({"type": "Say", "text": read})
            else:
                steps.append(
                    {"type": "PluginBlock", "plugin": ID, "block": op, "args": list(map(literal, args))}
                )
        steps.append({"type": "Wait", "duration": literal(0.08)})
    for i, step in enumerate(steps, 1):
        sh("add-instruction", strandId=key, path=[{"index": i, "slot": None}], instruction=step)


def script(groups):
    lines = [
        "use blockloom::*;",
        f'const ID:&str="{ID}";',
        "fn tick(me:&Actor,_dt:f32) {",
        'let n=me.data("stage") as i32;',
        'me.set_data("stage", (n+1) as f64);',
        "match n {",
    ]
    for stage, group in enumerate(groups):
        lines.append(f"{stage * 5} => {{")
        for op, args, returns in group:
            action = {None: "plugin_call", "text": "plugin_text"}.get(returns, "plugin_number")
            values = ",".join(f"({json.dumps(a)}).into()" for a in args)
            code = f'me.{action}(ID,"{op}",&[{values}])'
            lines.append(f'assert!({code}.is_some(),"{op}");' if returns else code + ";")
        lines.append("}")
    lines.extend(["_=>{} } }", "blockloom::export!(tick=tick);"])
    return "\n".join(lines)


def run(base, source):
    groups = episodes()
    with editor() as sh:
        folder, actor = blank(sh, base, source)
        sh("import-assets", parent="assets", paths=[str(HERE / "weave.png")])
        if source == "Blocks":
            blocks(sh, groups)
        else:
            sh("create-script", actorId=actor)
        sh("save-project")
        sh("close-project")
    if source == "Script":
        (rust,) = (folder / "assets/scripts").glob("*.rs")
        rust.write_text(script(groups))
    with editor() as sh:
        sh("open-project", path=str(folder))
        assert sh(ID + "/inspect")["objects"] == []
        sh("run-project")
        try:
            for _ in range(180):
                time.sleep(0.25)
                runtime = sh("plugin-diagnostics").get("runtime") or {}
                if runtime.get("tick", 0) >= 60:
                    break
            else:
                raise RuntimeError(f"No {source} ticks: check the Play log")
            stats = runtime["plugins"][ID]
            expected = {
                ("read." if result else "run.") + op for group in groups for op, _, result in group
            }
            calls = {k for k, record in stats["calls"].items() if record["count"]}
            assert expected <= calls, (source, expected - calls, sh("get-state").get("console"))
            assert stats["errors"] == 0, stats
            print(source, len(expected), "operations passed", flush=True)
        finally:
            stop(sh)
        assert sh(ID + "/inspect")["objects"] == []
        sh("close-project")


if __name__ == "__main__":
    with TemporaryDirectory(prefix="four-catalog-") as temp:
        root = Path(temp)
        os.environ["BLOCKLOOM_DATA_DIR"] = str(root / "data")
        for source in ["Blocks", "Script"]:
            run(root, source)
