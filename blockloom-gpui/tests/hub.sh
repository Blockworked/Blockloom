#!/usr/bin/env bash
# Requires KWin, Xwayland, xdotool, Spectacle and Blockwork's fake-input.
# Build both debug binaries with cargo build --locked -p blockloom -p blockloom-hub first.
set -euo pipefail
cd "$(dirname "$0")/../.."
bin=$(realpath "${CARGO_TARGET_DIR:-target}/debug")
input=${PARITY_FAKE_INPUT:-$PWD/../Blockwork/blockwork-gpui/parity/fake-input/target/debug/fake-input}
for file in "$input" "$bin/blockloom" "$bin/blockloom-hub"; do
    [[ -x $file ]] || { echo "Build $file first" >&2; exit 1; }
done
out=$(mktemp -d /tmp/loom-hub.XXXXXX)
echo "Hub captures in $out"
export out input bin
export HOME=$out XDG_CONFIG_HOME=$out/config XDG_DATA_HOME=$out/data XDG_CACHE_HOME=$out/cache
export XDG_RUNTIME_DIR=$out/r XDG_STATE_HOME=$out/state BLOCKLOOM_DATA_DIR=$out/data BLOCKLOOM_HUB_DIR=$out/hub
export XDG_CURRENT_DESKTOP=KDE KDE_SESSION_VERSION=6 XDG_SESSION_TYPE=wayland QT_QPA_PLATFORM=wayland
export KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1 KWIN_WAYLAND_NO_PERMISSION_CHECKS=1
unset DISPLAY WAYLAND_DISPLAY WAYLAND_SOCKET XAUTHORITY DBUS_SESSION_BUS_ADDRESS
mkdir -m 700 "$XDG_RUNTIME_DIR"
cd "$out"
cat >session <<'INNER'
#!/usr/bin/env bash
set -euo pipefail
trap 'echo "Failed at line $LINENO: $BASH_COMMAND" >&2' ERR
: "${DISPLAY:?missing private XWayland display}"
env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET "$bin/blockloom-hub" >hub.log 2>&1 &
hub=$!
trap 'kill "$hub" 2>/dev/null || true; wait "$hub" || true' EXIT
window() { timeout 18 xdotool search --onlyvisible --sync --name "^$1$" | head -1; }
capture() { spectacle --background --nonotify --fullscreen --output "$out/$1.png"; }
open_editor() {
    editor=$(window Blockloom)
    pid=$(xdotool getwindowpid "$editor")
    [[ $pid != "$hub" && /proc/$pid/exe -ef $bin/blockloom ]]
    sleep 1
}
close_window() {
    xdotool windowactivate --sync "$1"
    local x y width
    read -r x y width < <(xdotool getwindowgeometry --shell "$1" |
        awk -F= '/^X=/{x=$2} /^Y=/{y=$2} /^WIDTH=/{print x, y, $2}')
    # Click the custom close button inside the 18px frame.
    "$input" move "$((x + width - 43))" "$((y + 44))" wait 200 down wait 100 up wait 500
}
close_editor() {
    close_window "$editor"
    for _ in {1..60}; do
        if ! kill -0 "$pid" 2>/dev/null; then break; fi
        sleep .1
    done
    if kill -0 "$pid" 2>/dev/null; then capture close-failed; exit 1; fi
    kill -0 "$hub"
    sleep .6
}
launcher=$(window 'Blockloom Hub')
sleep 1
"$input" click 544 195 wait 500
capture installations
"$input" click 446 195 wait 400 click 310 262
open_editor
capture create
"$input" text orbit key 28 wait 800
project="$out/data/blockloom/projects/orbit"
[[ -e $project/project.blockloom ]]
close_editor
capture projects
# The Hub remains alive and the refreshed list can open the new project.
"$input" click 1226 313
open_editor
capture editor
python3 - "$project/.blockloom/lock.json" "$pid" <<'PY'
import json, sys
from pathlib import Path
assert json.loads(Path(sys.argv[1]).read_text())["pid"] == int(sys.argv[2])
PY
close_window "$launcher"
wait "$hub"
trap - EXIT
kill -0 "$pid"
capture editor-alone
touch complete
INNER
chmod 700 session
timeout 90 dbus-run-session -- kwin_wayland --virtual --xwayland --no-lockscreen --no-global-shortcuts \
    --no-kactivities --width 1600 --height 1100 --exit-with-session "$out/session" >kwin.log 2>&1 || { tail -n 10 hub.log kwin.log; exit 1; }
[[ -e complete ]] || { tail -n 10 hub.log kwin.log; exit 1; }
echo "Standalone Hub passed"
