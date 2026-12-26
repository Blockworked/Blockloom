#!/usr/bin/env bash
# After ./run-game.sh --build-only, run tests/game_view.sh x11|wayland [mjpeg].
# Requires KWin, Spectacle, Pillow, numpy, xdotool, wl-paste and Blockwork's fake-input.
set -euo pipefail
cd "$(dirname "$0")/../.."
bin=$(realpath "${CARGO_TARGET_DIR:-target}/debug")
platform=${1:-x11}
mode=${2:-direct}
[[ $mode == direct || $mode == mjpeg ]] || exit 2
compositor=()
case "$platform" in
    x11) compositor+=(--xwayland) ;;
    wayland) ;;
    *) exit 2 ;;
esac
input=${PARITY_FAKE_INPUT:-$PWD/../Blockwork/blockwork-gpui/parity/fake-input/target/debug/fake-input}
app="$bin/blockloom"
export health="$PWD/plugins/examples/com.example.health"
for file in "$input" "$app" "$bin/blockloom-runtime"; do
    [[ -x $file ]] || { echo "Build $file first" >&2; exit 1; }
done
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
testbin=$(cargo test --locked -p blockloom --no-run --test project --message-format=json |
    python3 -c 'import json,sys
paths = [m["executable"] for m in map(json.loads,sys.stdin)
         if m.get("executable") and m["target"]["name"] == "project"]
print(paths[0])')
out=$(mktemp -d /tmp/loom-view.XXXXXX)
echo "Game view captures in $out"
export app input out platform mode
export HOME=$out XDG_CONFIG_HOME=$out/config XDG_DATA_HOME=$out/data XDG_CACHE_HOME=$out/cache
export XDG_RUNTIME_DIR=$out/r XDG_STATE_HOME=$out/state BLOCKLOOM_DATA_DIR=$out/data
export XDG_CURRENT_DESKTOP=KDE KDE_SESSION_VERSION=6 XDG_SESSION_TYPE=wayland
export KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1 KWIN_WAYLAND_NO_PERMISSION_CHECKS=1
export BLOCKLOOM_GPUI_TRACE=1 QT_QPA_PLATFORM=wayland
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XAUTHORITY DBUS_SESSION_BUS_ADDRESS BLOCKLOOM_GPUI_MJPEG
if [[ $mode == mjpeg ]]; then export BLOCKLOOM_GPUI_MJPEG=1; fi
mkdir -m 700 "$XDG_RUNTIME_DIR"
cd "$out"
BLOCKLOOM_GPUI_TEST_CHILD=1 "$testbin" --exact actor_block_survives_reopen
python3 - <<'PY'
import copy, json, pathlib, uuid
path = pathlib.Path("projects/Bounce/assets/scenes/Scene 1.blockscene")
scene = json.loads(path.read_text())
ball = next(actor for actor in scene["actors"] if actor["name"] == "Ball")
for trigger, steps in [({"type":"WhenKeyPressed","key":"space"},160), ({"type":"WhenClicked"},-120)]:
    stack = copy.deepcopy(ball["strands"][0])
    stack["id"] = uuid.uuid4().hex
    stack["y"] += len(ball["strands"]) * 165
    for block in stack["instructions"]:
        block["id"] = uuid.uuid4().hex
    stack["instructions"][0]["kind"] = trigger
    stack["instructions"][1]["kind"]["steps"]["value"] = steps
    ball["strands"].append(stack)
test = copy.deepcopy(ball["strands"][0])
test["id"] = uuid.uuid4().hex
test["y"] += len(ball["strands"]) * 165
for block in test["instructions"]:
    block["id"] = uuid.uuid4().hex
test["instructions"][0]["kind"] = {"type":"WhenTestRuns","name":"Ball ready"}
test["instructions"][1]["kind"] = {"type":"Verb","verb":"pass_test","args":[]}
ball["strands"].append(test)
start = ball["strands"][0]["instructions"]
say = copy.deepcopy(start[-1])
say["id"] = uuid.uuid4().hex
say["kind"] = {"type":"Say","text":{"kind":"Text","value":"Game started"}}
start.append(say)
path.write_text(json.dumps(scene))
PY
cat >session <<'INNER'
#!/usr/bin/env bash
set -eu
if [[ $platform == x11 ]]; then
    : "${DISPLAY:?missing private XWayland display}"
    env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET "$app" "$out/projects/Bounce" >app.log 2>&1 &
else
    "$app" "$out/projects/Bounce" >app.log 2>&1 &
fi
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
# Wait for the simulated ball to reach its expected position, including cold shader builds.
at_ball() {
    for attempt in {1..32}; do
        kill -0 "$pid"
        sleep .4
        spectacle --background --nonotify --fullscreen --output "$out/check.png"
        if python3 - "$2" <<'PY'
import sys
import numpy as np
from PIL import Image
r, g, b = np.asarray(Image.open("check.png").convert("RGB"))[555:650,620:1060].transpose(2,0,1)
ys, xs = np.where((r>170) & (g>90) & (b<95))
sys.exit(0 if len(xs)>1000 and abs(xs.mean()+620-int(sys.argv[1]))<2 else 1)
PY
        then mv check.png "$1.png"; return; fi
        rm -f check.png
    done
    echo "Ball did not reach $2 during $1" >&2
    exit 1
}
sleep 4
"$input" key 63
at_ball play 829
"$input" press 57 wait 240 release 57
at_ball keyboard 989
"$input" move 989 615 down wait 180 up
at_ball click 869
if [[ $platform == x11 ]]; then
    win=$(xdotool search --onlyvisible --name '^Blockloom$' | head -1)
    xdotool windowsize "$win" 930 640
    sleep .8
    spectacle --background --nonotify --fullscreen --output "$out/resized.png"
    xdotool windowsize "$win" 1156 796
    at_ball restored 869
fi
# The same game must survive a round trip to Code, including its last move.
"$input" press 29 key 2 release 29 wait 500
spectacle --background --nonotify --fullscreen --output "$out/parked.png"
"$input" press 29 key 3 release 29
at_ball resumed 869
"$input" press 29 key 43 release 29 wait 600
spectacle --background --nonotify --fullscreen --output "$out/split.png"
"$input" click 642 194 wait 400
spectacle --background --nonotify --fullscreen --output "$out/create-menu.png"
"$input" key 1 wait 250
"$input" press 29 key 43 release 29 wait 500 press 42 key 63 release 42 wait 900
spectacle --background --nonotify --fullscreen --output "$out/scene.png"
# The same controls resize the native target and the compatibility stream.
"$input" click 865 280 wait 350 click 860 351 wait 500 click 1030 280 wait 350 click 1030 351
if [[ $mode == direct ]]; then
    for attempt in {1..30}; do
        grep -Eq 'imported .*dma-bufs, .*1280x720$' app.log && break
        sleep .2
    done
    grep -Eq 'imported .*dma-bufs, .*1280x720$' app.log || { tail app.log; exit 1; }
fi
sleep 1
spectacle --background --nonotify --fullscreen --output "$out/wide.png"
python3 - <<'WIDE'
import numpy as np
from PIL import Image
r, g, b = np.asarray(Image.open("wide.png").convert("RGB"))[585:680,730:854].transpose(2,0,1)
ys, xs = np.where((r>170) & (g>90) & (b<95))
# Ignore isolated pixels along the scene grid.
xs = np.flatnonzero(np.bincount(xs) > 3)
# The ball is 60 game pixels wide, shown at 656 / 1280 scale.
if len(ys) < 250 or not len(xs) or not 25 <= np.ptp(xs) <= 33:
    raise SystemExit("Expected a 1280 x 720 scene scaled to the Game pane")
WIDE
"$input" click 1123 196 wait 900 key 63
at_ball reopened 829
# Verify the text forwarded by the integrated simulation and the test runner
# through the editor's own Copy button, using only this session's clipboard.
copy_first_line() {
    "$input" click 500 764 wait 300 click 1330 734 wait 300
    timeout 3 wl-paste --no-newline
}
"$input" press 29 key 41 release 29 wait 600
spectacle --background --nonotify --fullscreen --output "$out/run-log.png"
[[ $(copy_first_line) == "Game started" ]] || { echo "Missing Say output" >&2; exit 1; }
"$input" click 266 734 wait 250 click 1330 734 wait 400 press 29 key 63 release 29 wait 1200
spectacle --background --nonotify --fullscreen --output "$out/play-test.png"
[[ $(copy_first_line) == 'Passed "Ball ready" in '* ]] || { echo "Missing test result" >&2; exit 1; }
"$input" press 29 key 41 release 29 wait 400
"$input" press 42 key 63 release 42 wait 900 click 1123 196 wait 800
spectacle --background --nonotify --fullscreen --output "$out/closed.png"
"$input" click 702 241 wait 400 move 915 480 wait 200
spectacle --background --nonotify --fullscreen --output "$out/no-tree.png"
# Narrow the palette with the actor tree hidden. WHEN SCENE STARTS crosses
# its new right edge by 44 px. Moving away must restore the uncovered grid.
"$input" move 541 446 wait 260 down wait 150 move 436 446 wait 300 up move 810 450 wait 400
spectacle --background --nonotify --fullscreen --output "$out/narrow.png"
"$input" move 365 468 wait 420
spectacle --background --nonotify --fullscreen --output "$out/reveal.png"
"$input" move 810 450 wait 300
spectacle --background --nonotify --fullscreen --output "$out/away.png"
# Insert a button, edit its text, and move it in the reference layout.
"$input" press 29 key 4 release 29 wait 500 click 284 479 wait 500
"$input" click 1261 380 wait 150 press 29 key 30 release 29 text launch key 28 wait 500
"$input" move 535 377 wait 200 down wait 200 move 735 551 wait 300 up wait 550
spectacle --background --nonotify --fullscreen --output "$out/interface.png"
"$input" press 29 key 5 release 29 wait 500
spectacle --background --nonotify --fullscreen --output "$out/devices.png"
# Return to Code. Enter commits the gravity field. Blurring it must not
# resend its previous value while the backend sends the actor patch.
"$input" click 282 241 wait 450 click 1262 752 wait 250 press 29 key 30 release 29 key 3 key 28 wait 600
"$input" click 1082 522 wait 450
spectacle --background --nonotify --fullscreen --output "$out/physics.png"
# Open Project settings via the palette. Apply must commit the focused field.
"$input" press 29 key 37 release 29 wait 400 text settings wait 250 key 28 wait 450
"$input" click 458 524 wait 250 click 865 380 press 29 key 30 release 29 text 64 wait 250
spectacle --background --nonotify --fullscreen --output "$out/settings.png"
"$input" click 1148 823 wait 600
# Add a named action and bind the south button. Shift+semicolon types a colon.
"$input" press 29 key 51 release 29 wait 500 click 462 559 wait 350 click 678 532 wait 350
"$input" text Dash key 28 wait 350 text pad press 42 key 39 release 42 text south key 28 wait 400
spectacle --background --nonotify --fullscreen --output "$out/input.png"
"$input" click 1157 825 wait 650
# Work inside assets, move a new file, then rename it from a search result.
"$input" press 29 press 42 key 30 release 42 release 29 wait 430 click 337 769 wait 90 click 337 769 wait 420
"$input" click 906 734 wait 330 text sprites key 28 wait 500 click 940 734 wait 390 text hello.txt key 28 wait 500
"$input" move 320 833 wait 230 down wait 230 move 346 828 wait 135 move 343 799 wait 300 up wait 520
"$input" click 1178 734 text hello wait 500 click 351 769 wait 270 click 1298 769 wait 340 text note.txt key 28 wait 450
"$input" click 1160 734 press 29 key 30 release 29 text note.txt wait 500
spectacle --background --nonotify --fullscreen --output "$out/assets.png"
"$input" click 1342 700 wait 280
# The declarative example stays inside the disposable project.
cp -r "$health" projects/Bounce/health
"$input" press 29 press 42 key 45 release 42 release 29 wait 440 click 824 320 wait 350
"$input" click 587 440 text health wait 280 click 1016 820 wait 600
spectacle --background --nonotify --fullscreen --output "$out/preview.png"
! grep -q 'com.example.health' projects/Bounce/plugins.lock 2>/dev/null || exit 1
"$input" click 1097 819 wait 750
grep -q 'path:health' projects/Bounce/plugins.lock
spectacle --background --nonotify --fullscreen --output "$out/plugins.png"
"$input" click 1084 407 wait 520 click 1090 820 wait 770 click 1098 819 wait 400
# Type in the focused scene field, submit, and switch back to the original.
"$input" click 1031 242 wait 450 click 1090 365 wait 450 text cave key 28 wait 850
spectacle --background --nonotify --fullscreen --output "$out/created-scene.png"
"$input" click 1028 241 wait 420 click 1110 280 wait 550 click 307 196 wait 1000
spectacle --background --nonotify --fullscreen --output "$out/library.png"
# App settings and project settings use different shortcuts. Save an
# explicit theme in the temporary library and verify the editor wrote it.
"$input" press 29 press 56 key 51 release 56 release 29 wait 500 click 670 443 wait 250
spectacle --background --nonotify --fullscreen --output "$out/app-settings.png"
"$input" click 1062 774 wait 450
grep -qx light "$BLOCKLOOM_DATA_DIR/blockloom/editor-theme"
spectacle --background --nonotify --fullscreen --output "$out/light-library.png"
touch complete
INNER
chmod 700 session
dbus-run-session -- kwin_wayland "${compositor[@]}" --virtual --no-lockscreen --no-global-shortcuts \
    --no-kactivities --width 1600 --height 1100 --exit-with-session "$out/session" >kwin.log 2>&1
[[ -e complete ]] || { tail -n 10 app.log kwin.log; exit 1; }
# The empty strip beside the first event hats must stay solid as the editor moves.
python3 - <<'CHECK'
import json
from pathlib import Path
import numpy as np
from PIL import Image
scene = json.loads(Path("projects/Bounce/assets/scenes/Scene 1.blockscene").read_text())
project = json.loads(Path("projects/Bounce/project.blockloom").read_text())
if abs(project["settings"]["sound"]["master_volume"] - 0.64) > 1e-5:
    raise SystemExit("Project settings did not save the edited master volume")
actions = project["settings"]["input"]["actions"]
dash = next(a for a in actions if a["name"] == "Dash")
if dash["bindings"] != [{"binding": "GamepadButton", "button": "south"}]:
    raise SystemExit("The Dash binding did not survive closing the project")
if not Path("projects/Bounce/assets/sprites/note.txt").is_file():
    raise SystemExit("Moving and renaming the new file failed")
if json.loads(Path("projects/Bounce/plugins.lock").read_text())["packages"]:
    raise SystemExit("The example plugin is still installed")
player = next(a for a in scene["actors"] if a["name"] == "Player")
body = next(c for c in player["components"] if c["component"] == "Body")
if body["physics"]["gravity_scale"] != 2:
    raise SystemExit("Physics edit lost after pressing Enter and leaving the field")
cave = json.loads(Path("projects/Bounce/assets/scenes/cave.blockscene").read_text())
if not any(c["component"] == "Dimension" and c["mode"] == "ThreeD" for c in cave["components"]):
    raise SystemExit("New scene has the wrong dimension")
ui = next(c for c in scene["components"] if c["component"] == "Interface")
if not any(
    n["widget"]["kind"] == "Button" and n["widget"]["caption"] == "launch"
    and n["place"]["mode"]["Anchored"]["position"][0] > 200
    for n in ui["screen"]["nodes"]
):
    raise SystemExit("Interface button edit did not survive closing the project")
for name, shift in [("parked", 0), ("closed", 0), ("no-tree", 224)]:
    with Image.open(name + ".png") as image:
        panel = image.crop((709-shift, 368, 731-shift, 617)).convert("RGB")
        canvas = image.crop((1001, 368, 1082, 617)).convert("RGB")
        if panel.getcolors(1) is None or canvas.getcolors(1) is not None:
            raise SystemExit(f"Expected a solid palette and dotted canvas in {name}.png")
for name in ["split", "create-menu"]:
    with Image.open(name + ".png") as image:
        r, g, b = np.asarray(image.crop((980, 540, 1360, 690)).convert("RGB")).transpose(2,0,1)
        if ((r>170) & (g>90) & (b<95)).sum() < 250:
            raise SystemExit(f"Game missing from {name}.png")
        region = np.asarray(image.crop((650, 265, 875, 410)).convert("RGB"))
        if name == "split":
            before = region
        elif np.any(region != before, axis=2).sum() < 2000:
            raise SystemExit("Create menu did not open")
for name in ["narrow", "reveal", "away"]:
    with Image.open(name + ".png") as image:
        r, g, b = np.asarray(image.crop((441, 437, 492, 506)).convert("RGB"), dtype=int).transpose(2,0,1)
        edge = ((b - r > 75) & (b - g > 28)).sum()
        if (edge > 50) != (name == "reveal"):
            raise SystemExit(f"Unexpected palette outline in {name}.png ({edge} pixels)")
CHECK
imports=$(grep -c 'Game view: .*imported .*dma-bufs' app.log || true)
if [[ $mode == direct ]]; then
    [[ $imports -ge 2 ]] && ! grep -q MJPEG app.log || { tail -10 app.log; exit 1; }
    if [[ $platform == x11 ]]; then grep -q 'X11 presented' app.log; fi
else
    [[ $imports == 0 ]]
fi
echo "$platform $mode passed"
