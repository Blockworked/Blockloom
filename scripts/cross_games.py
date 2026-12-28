#!/usr/bin/env python3
"""Build games for other desktops here, then run on each desktop what the
others built for it.

    python scripts/cross_games.py build artifacts games   # on every desktop
    python scripts/cross_games.py run games               # with all their games

`build` adds the export platform ZIPs in a folder the way a person would, and
makes a game with a Rust script and compiled blocks for each. With `--plugin`
it also links an engine plugin. `run` starts each game made for this computer
and waits for the note its code writes once it is really running.
"""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

import hub
from smoke import Shell, Failed, actors, check, errors

NOTE = "cross-game.txt"
ENGINE_NOTE = "cross-engine.txt"
SCRIPT = f"""use blockloom::*;
fn start(me: &Actor) {{
    me.set_variable("steps", 0.0);
}}
fn tick(me: &Actor, _dt: f32) {{
    me.change_variable("steps", 1.0);
    me.go_to(me.variable("steps").sin() as f32, 0.0, 0.0);
    // Read back what the engine made of it, a second in.
    if me.variable("steps") == 60.0 {{
        let _ = std::fs::write("{NOTE}", format!("{{}} {{}}", me.variable("steps"), me.variable("blocks")));
    }}
}}
blockloom::export!(start = start, tick = tick);
"""
PLUGIN = {"format": 1, "id": "com.example.cross", "name": "Cross", "version": "1.0.0", "description": "Writes a note.",
          "license": "MIT", "engine": ">=0.0.1", "tier": "adapter", "abi": 1, "sdk": "^0.0",
          "capabilities": ["native-execution"], "contributions": [],
          "runtime": {"adapter": {"engine_build": "0.0.1", "crate_dir": "engine"}}}
PLUGIN_CRATE = """use blockloom_engine::prelude::*;
struct Cross;
impl BlockloomModule for Cross {
    fn name(&self) -> &'static str { "com.example.cross" }
    fn build(&self, app: &mut App) { app.add_systems(FixedUpdate, note); }
}
blockloom_engine::export_module!(Cross);
fn note(run: Res<RunState>, mut ticks: Local<u32>) {
    *ticks += u32::from(run.running);
    if *ticks == 30 { let _ = std::fs::write("%s", "30"); }
}
""" % ENGINE_NOTE


def write_plugin(folder):
    (folder / "engine/src").mkdir(parents=True)
    (folder / "plugin.json").write_text(json.dumps(PLUGIN))
    example = Path(__file__).resolve().parent.parent / "plugins/examples/tally-engine/engine/Cargo.toml"
    (folder / "engine/Cargo.toml").write_text(example.read_text().replace("tally-engine", "cross-engine"))
    (folder / "engine/src/lib.rs").write_text(PLUGIN_CRATE)


def build(packages, output, shell, plugin, here):
    engines = list(packages.glob(f"blockloom-export-engine-*-on-{hub.host_target()}.zip"))
    if plugin and not engines:
        print("no engines for this desktop, so no plugin game")
        return
    with tempfile.TemporaryDirectory(prefix="blockloom-cross-") as temporary:
        work = Path(temporary).resolve()
        env = {**os.environ, "BLOCKLOOM_DATA_DIR": str(work / "data"), "BLOCKLOOM_HUB_DIR": str(work / "hub"),
               "BLOCKLOOM_RUNTIME": "process"}
        (work / "hub").mkdir()
        session = Shell(shell.resolve(), False, env)
        try:
            added = 0
            for archive in sorted(packages.glob("blockloom-export-[0-9]*.zip")):
                if hub.host_target() not in archive.name:
                    session.run(f"add-export-platform file={json.dumps(str(archive.resolve()))}")
                    added += 1
            check(added, f"no export platforms for another desktop in {packages}")
            for engine in engines:
                session.run(f"add-export-platform file={json.dumps(str(engine.resolve()))}")
            made_on = hub.host_target().split("-")[2].replace("darwin", "macos")
            name = ("Cross plugin " if plugin else "Cross ") + made_on
            session.run(f'create-project name="{name}" location={json.dumps(str(work))} mode=TwoD')
            actor = actors(session.run("add-actor shape=Rect name=Walker")["state"])[-1]["id"]
            session.run(f"select-actor actorId={actor}")
            session.run("write-text-asset " + json.dumps({"path": "assets/scripts/walker.rs", "text": SCRIPT}))
            component = json.dumps({"component": "Script", "path": "assets/scripts/walker.rs"})
            session.run(f"add-actor-component actorId={actor} component={component}")
            session.run("create-variable name=blocks scope=global")
            strand = session.run('add-strand x=10 y=10 instruction={"id": "started", "type": "WhenStarted"}')["result"]
            block = json.dumps({"id": "seven", "type": "SetVariable", "name": "blocks", "value": 7})
            session.run(f'add-instruction strandId={strand} path=[{{"index":1}}] instruction={block}')
            if plugin:
                write_plugin(work / "plugin")
                session.run(f"plugin-seal path={json.dumps(str(work / 'plugin'))}")
                source = json.dumps("path:" + str(work / "plugin"))
                session.run(f"plugin-install id={PLUGIN['id']} source={source}")
            made, unready = 0, []
            for target in session.run("list-build-targets")["result"]:
                platform = target["triple"]
                if not target["ready"]:
                    unready.append(f"{platform}: {target['note']}")
                if target["host"] > here or not target["ready"] or "wasm" in platform or "android" in platform:
                    continue
                check(target["fast_ready"], f"{platform}: {target['fast_note']}")
                # Named for this desktop too, since every one builds the same game.
                where = json.dumps(str(output.resolve() / platform))
                built = session.run(f"build-game path={where} target={platform}", ok=False)
                if not built["ok"]:
                    logged = errors(session.run("sync-status")["state"])
                    raise Failed(f"{platform}: {built['error']}\n" + "\n".join(line["text"] for line in logged))
                check(built["result"]["compiled"], f"{platform}: the blocks weren't compiled")
                print(f"built {built['result']['dir']}")
                made += 1
            check(made, "no other desktop is ready to build for:\n" + "\n".join(unready))
        finally:
            session.close()


def program(folder):
    """The game to start in a build folder of this desktop's."""
    if sys.platform == "darwin":
        return next(folder.glob("*.app/Contents/MacOS/*"))
    found = [file for file in folder.iterdir() if file.is_file() and file.suffix == (".exe" if os.name == "nt" else "")
             and not file.name.startswith(".")]
    return found[0]


def run(games, seconds):
    ran = 0
    for archive in sorted((games / hub.host_target()).glob("*.zip")):
        with tempfile.TemporaryDirectory(prefix="blockloom-cross-") as temporary:
            # The ZIP is what a player gets, and it keeps the file modes.
            work = Path(temporary).resolve()
            if os.name == "nt":
                shutil.unpack_archive(archive, work)
            else:
                subprocess.check_call(["unzip", "-q", str(archive.resolve()), "-d", str(work)])
            folder = next(path for path in work.iterdir() if path.is_dir())
            exe = program(folder)
            wanted = [NOTE] + ([ENGINE_NOTE] if "plugin" in archive.name.lower() else [])
            log = work / "game.log"
            with log.open("w") as stream:
                game = subprocess.Popen([str(exe)], cwd=work, stdout=stream, stderr=subprocess.STDOUT)
                deadline = time.monotonic() + seconds
                while time.monotonic() < deadline and game.poll() is None:
                    if all((work / name).is_file() for name in wanted):
                        break
                    time.sleep(0.5)
                game.kill()
                game.wait()
            text = log.read_text(errors="replace")[-3000:]
            missing = [name for name in wanted if not (work / name).is_file()]
            check(not missing, f"{archive.name} never wrote {', '.join(missing)}:\n{text}")
            note = (work / NOTE).read_text()
            check(note == "60 7", f"{archive.name} wrote {note!r}, not '60 7'")
            print(f"ran {archive.name}")
            ran += 1
    check(ran, f"no games for {hub.host_target()} in {games}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parts = parser.add_subparsers(dest="part", required=True)
    made = parts.add_parser("build")
    made.add_argument("packages", type=Path)
    made.add_argument("output", type=Path)
    made.add_argument("--shell", type=Path,
                      default=Path("target/release/blockloom-shell" + (".exe" if os.name == "nt" else "")))
    made.add_argument("--plugin", action="store_true", help="link an engine plugin too")
    made.add_argument("--here", action="store_true", help="build for this desktop too, to compare")
    played = parts.add_parser("run")
    played.add_argument("games", type=Path)
    played.add_argument("--seconds", type=float, default=180, help="how long each game gets to start")
    args = parser.parse_args()
    try:
        if args.part == "build":
            build(args.packages, args.output, args.shell, args.plugin, args.here)
        else:
            run(args.games, args.seconds)
    except Failed as error:
        sys.exit(f"FAIL {error}")


if __name__ == "__main__":
    main()
