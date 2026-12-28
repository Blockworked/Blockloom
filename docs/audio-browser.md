# Sound in Loom

Studio stores imported sound clips as mono PCM. When building a playable
copy, Loom writes WAV files into the opening pack and resolves literal
sound names there. The WebGPU engine handles playback and mixing.

## Standalone Web player

For a streamed Web build of the same [two-machine fixture](audio.md#follow-the-same-two-machines-across-players),
use the Web player from this checkout. The following commands use the
Linux release shell, a local Chromium and the site's Playwright package.

```sh
bash scripts/web-player.sh release
out="$(mktemp -d)"
target/release/blockloom-shell --no-state <<END
open-project path="$LOOM_TEST_PUMPS/Pumps"
build-game path="$out" target=wasm32-unknown-unknown streamScenes=true
close-project
exit
END
CHROMIUM=/usr/bin/chromium NODE_PATH="$LOOM_TEST_DIR/node_modules" \
  node scripts/web-audio-smoke.cjs "$out/Pumps (Web)"
```

The test serves the exported files locally and exercises the worker and
direct modes. It measures the stereo buffers CPAL submits to Web Audio.
It checks the pitch and gain changes, the steady second voice and the
final silence. The 44,100 Hz browser run checks submitted samples.
It cannot detect a late hardware callback or measure speaker latency.
