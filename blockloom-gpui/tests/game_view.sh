#!/usr/bin/env bash
# After ./run-game.sh --build-only, run tests/game_view.sh x11|wayland [mjpeg].
# Requires KWin, Spectacle, Pillow, numpy, xdotool, wl-paste and Blockwork's fake-input.
set -euo pipefail
cd "$(dirname "$0")/.."
platform=${1:-x11}
mode=${2:-direct}
[[ $mode == direct || $mode == mjpeg ]] || exit 2
compositor=()
case "$platform" in
    x11) compositor+=(--xwayland) ;;
    wayland) ;;
    *) exit 2 ;;
esac
input=${PARITY_FAKE_INPUT:-$PWD/../../Blockwork/blockwork-gpui/parity/fake-input/target/debug/fake-input}
app="$PWD/target/debug/blockloom-gpui"
for file in "$input" "$app" "$PWD/target/debug/blockloom-runtime"; do
    [[ -x $file ]] || { echo "Build $file first" >&2; exit 1; }
done
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
testbin=$(cargo test --locked --target-dir target --no-run --test project --message-format=json |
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
    for attempt in {1..20}; do
        kill -0 "$pid"
        sleep .4
        spectacle --background --nonotify --fullscreen --output "$out/check.png"
        if python3 - "$2" <<'PY'
import sys
import numpy as np
from PIL import Image
r, g, b = np.asarray(Image.open("check.png").convert("RGB"))[535:640,620:1060].transpose(2,0,1)
ys, xs = np.where((r>170) & (g>90) & (b<95))
sys.exit(0 if len(xs)>2000 and abs(xs.mean()+620-int(sys.argv[1]))<2 else 1)
PY
        then mv check.png "$1.png"; return; fi
        rm -f check.png
    done
    echo "Ball did not reach $2 during $1" >&2
    exit 1
}
sleep 4
"$input" key 63
at_ball play 836
"$input" press 57 wait 240 release 57
at_ball keyboard 994
"$input" move 994 588 down wait 180 up
at_ball click 876
if [[ $platform == x11 ]]; then
    win=$(xdotool search --onlyvisible --name '^Blockloom$' | head -1)
    xdotool windowsize "$win" 930 640
    sleep .8
    spectacle --background --nonotify --fullscreen --output "$out/resized.png"
    xdotool windowsize "$win" 1120 760
    at_ball restored 876
fi
"$input" press 42 key 63 release 42 wait 900 press 29 key 2 release 29 wait 900 key 63
at_ball reopened 836
# Verify the text forwarded by the integrated simulation and the test runner
# through the editor's own Copy button, using only this session's clipboard.
copy_first_line() {
    "$input" click 500 795 wait 300 click 1330 765 wait 300
    timeout 3 wl-paste --no-newline
}
"$input" press 29 key 41 release 29 wait 600
spectacle --background --nonotify --fullscreen --output "$out/run-log.png"
[[ $(copy_first_line) == "Game started" ]] || { echo "Missing Say output" >&2; exit 1; }
"$input" click 266 765 wait 250 click 1301 765 wait 400 press 29 key 63 release 29 wait 1200
spectacle --background --nonotify --fullscreen --output "$out/play-test.png"
[[ $(copy_first_line) == 'Passed "Ball ready" in '* ]] || { echo "Missing test result" >&2; exit 1; }
"$input" press 29 key 41 release 29 wait 400
"$input" press 42 key 63 release 42 wait 900 press 29 key 2 release 29 wait 800
spectacle --background --nonotify --fullscreen --output "$out/closed.png"
"$input" click 1175 206 wait 400 move 915 480 wait 200
spectacle --background --nonotify --fullscreen --output "$out/no-tree.png"
# Narrow the palette with the actor tree hidden. WHEN SCENE STARTS crosses
# its new right edge by 44 px. Moving away must restore the uncovered grid.
"$input" move 541 411 wait 260 down wait 150 move 436 411 wait 300 up move 810 450 wait 400
spectacle --background --nonotify --fullscreen --output "$out/narrow.png"
"$input" move 365 432 wait 420
spectacle --background --nonotify --fullscreen --output "$out/reveal.png"
"$input" move 810 450 wait 300
spectacle --background --nonotify --fullscreen --output "$out/away.png"
touch complete
INNER
chmod 700 session
dbus-run-session -- kwin_wayland "${compositor[@]}" --virtual --no-lockscreen --no-global-shortcuts \
    --no-kactivities --width 1600 --height 1100 --exit-with-session "$out/session" >kwin.log 2>&1
[[ -e complete ]] || { tail -n 10 app.log kwin.log; exit 1; }
# The empty strip beside the first event hats must stay solid as the editor moves.
python3 - <<'CHECK'
import numpy as np
from PIL import Image
for name, shift in [("closed", 0), ("no-tree", 224)]:
    with Image.open(name + ".png") as image:
        panel = image.crop((708-shift, 333, 760-shift, 581)).convert("RGB")
        canvas = image.crop((1251, 333, 1332, 581)).convert("RGB")
        if panel.getcolors(1) is None or canvas.getcolors(1) is not None:
            raise SystemExit(f"Expected a solid palette and dotted canvas in {name}.png")
for name in ["narrow", "reveal", "away"]:
    with Image.open(name + ".png") as image:
        r, g, b = np.asarray(image.crop((441, 401, 492, 470)).convert("RGB"), dtype=int).transpose(2,0,1)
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
