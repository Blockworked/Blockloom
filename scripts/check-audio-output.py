#!/usr/bin/env python3
"""Verify test binaries or a locally packaged game on a private Linux null sink."""

import argparse
import array
import math
import os
import shutil
from pathlib import Path
import subprocess
import tempfile
import wave

SINK = "blockloom-test-output"
CONFIG = """
context.objects = [
 { factory = adapter
   args = {
     factory.name = support.null-audio-sink
     node.name = "blockloom-test-output"
     media.class = "Audio/Sink"
     audio.position = [ FL FR ]
     audio.rate = 48000
   }
 }
]
"""
RUN = """
set -eu
cd "$HOME"
pipewire >pw.log 2>&1 &
wireplumber >wp.log 2>&1 &
for _ in {1..100}; do
    if pw-cli ls Node 2>/dev/null | grep -q "$BLOCKLOOM_TEST_SINK"; then break; fi
    sleep 0.05
done
sleep 0.5
pw-record --properties "{ stream.capture.sink = true }" --target "$BLOCKLOOM_TEST_SINK" \
    --rate 48000 --channels 2 --format f32 --raw - > test.raw &
rec=$!
sleep 0.3
if [[ "$2" = --game || "$2" = --pumps || "$2" = --acoustic* ]]; then
    mkdir -p /tmp/.X11-unix
    export DISPLAY=:96 LIBGL_ALWAYS_SOFTWARE=true LP_NUM_THREADS=3 WGPU_BACKEND=vulkan
    export RUST_LOG=warn,blockloom::occlusion=debug,blockloom::hearing=debug
    /tmp/Xvfb "$DISPLAY" -screen 0 1440x1000x24 -nolisten tcp -extension GLX >display.log 2>&1 &
    display=$!
    for _ in {1..100}; do
        if [[ -S /tmp/.X11-unix/X96 ]]; then break; fi
        sleep 0.05
    done
    kill -0 "$display"
fi
if [[ "$2" = --pumps ]]; then
    export BLOCKLOOM_TEST_OPAQUE_FD=1
    export BLOCKLOOM_DATA_DIR="$HOME/editor" BLOCKLOOM_PUBLISH=0 LANG=C.UTF-8 USER=loom
    "$1" --project "$HOME/Pumps" >editor.log 2>&1 &
    editor=$!
    for _ in {1..200}; do
        if win=$(xdotool search --onlyvisible --name '.'); then break; fi
        sleep 0.1
    done
    if [[ -z "$win" ]] || ! kill -0 "$editor"; then
        tail -n 20 display.log editor.log >&2
        exit 1
    fi
    sleep 3
    xdotool windowfocus "$win"
    xdotool key F5
    sleep 15
    xdotool key shift+F5
    kill "$editor"
    wait "$editor" || :
    if grep -qE 'panicked|game view: allocating a shared image' editor.log; then
        tail -n 20 editor.log >&2
        exit 1
    fi
elif [[ "$2" = --acoustic* ]]; then
    export RUST_LOG=warn,blockloom::acoustics=debug,blockloom::hearing=debug
    "$1" --play "$HOME/Station" >player.log 2>&1 &
    player=$!
    for _ in {1..250}; do
        if win=$(xdotool search --onlyvisible --name '.'); then break; fi
        sleep 0.1
    done
    if [[ -z "$win" ]] || ! kill -0 "$player"; then
        tail -n 20 display.log player.log >&2
        exit 1
    fi
    # Give the software renderer time to warm up. A long first frame can
    # present two different fixed-step strikes to the mixer together.
    xdotool windowsize "$win" 480 324
    sleep 20
    xdotool windowfocus "$win"
    if [[ "$2" = --acoustic-walk ]]; then
        # Sample offsets from this sink allow for the player's startup time.
        exercise() {
            xdotool keydown "$1"
            sleep "$2"
            xdotool keyup "$1"
            sleep "$3"
            wc -c < test.raw >> walk.bytes
        }
        exercise l 0.65 2.4
        exercise w 4.0 2.2
        exercise e 0.65 3.4
        exercise e 0.65 2.9
        exercise l 0.65 2.5
    else
        xdotool keydown r
        sleep 0.8
        xdotool keyup r
        sleep 19
    fi
    kill "$player"
    wait "$player" || :
elif [[ "$2" = --game ]]; then
    result=0
    timeout -k 2 20 "$1" >player.log 2>&1 || result=$?
    if [[ "$result" != 124 ]] || grep -q panicked player.log; then
        tail -n 20 display.log player.log >&2
        exit 1
    fi
else
    "$1" --ignored --exact "$2"
fi
sleep 0.3
kill -INT $rec
wait $rec || :
"""


def capture(binary, test="sound::tests::pressure::isolated_player_output", *,
            check=None, server="integrated", project=None):
    with tempfile.TemporaryDirectory(prefix="blockloom-output-") as tmp:
        root = Path(tmp)
        config = root / ".config/pipewire/pipewire.conf.d/90-test.conf"
        config.parent.mkdir(parents=True)
        config.write_text(CONFIG)
        acoustic = test in ("--acoustics", "--acoustic-walk")
        screen = acoustic or test in ("--game", "--pumps")
        timeout = 20
        if screen:
            timeout = 75 if acoustic else 55
            display = shutil.which("Xvfb")
            if not display:
                raise ValueError("No private display: install Xvfb on PATH")
            mounts = ["--ro-bind", str(binary.parent), "/tmp/game", "--ro-bind", display, "/tmp/Xvfb"]
            if acoustic:
                if not shutil.which("xdotool"):
                    raise ValueError("Missing keyboard controls: install xdotool on PATH")
                shutil.copytree(project, root / "Station", symlinks=True)
            if test == "--pumps":
                if not shutil.which("xdotool") or not (binary.parent / "blockloom-runtime").is_file():
                    raise ValueError("Missing editor tools: install xdotool and build blockloom-runtime")
                shutil.copytree(project, root / "Pumps", symlinks=True)
            exe = "/tmp/game/" + binary.name
        else:
            exe = "/tmp/player-test"
            mounts = ["--ro-bind", str(binary), exe]
        subprocess.run([
            "bwrap", "--unshare-all", "--die-with-parent", "--ro-bind", "/", "/",
            "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/run", "--tmpfs", "/tmp",
            "--bind", tmp, tmp, *mounts,
            "--clearenv", "--setenv", "PATH", os.defpath, "--setenv", "HOME", tmp,
            "--setenv", "XDG_RUNTIME_DIR", tmp, "--setenv", "BLOCKLOOM_TEST_SINK", SINK,
            "--setenv", "BLOCKLOOM_SERVER", server,
            "--setenv", "PIPEWIRE_ALSA", "{ alsa.rate = 48000 }",
            "dbus-run-session", "--", "bash", "-c", RUN, "_", exe, test,
        ], check=True, timeout=timeout)
        samples = array.array("f", (root / "test.raw").read_bytes())
        if len(samples) % 2 or not all(map(math.isfinite, samples)):
            raise ValueError("Invalid monitor output: check the stereo sink and mixer values")
        if check is not None:
            check(samples, root)
        return samples


def verify(samples):
    starts = []
    for frame, left in enumerate(samples[::2]):
        if left > 0.10 and (not starts or frame - starts[-1] > 100):
            starts.append(frame)
    if len(starts) != 7:
        raise ValueError(f"Expected dry, padded and drained pulses, got frames {starts}")
    for offset in [1, 4]:
        distances = [starts[i] - starts[offset] for i in range(offset, offset + 3)]
        if distances != [0, 1024, 1423]:
            raise ValueError(f"Wrong room response timing: inspect frames {distances}")
    for frame, gain in zip(starts, [1, 1, 1, 0.5, 1, 1, 0.5], strict=True):
        left, right = samples[2 * (frame + 8):2 * (frame + 9)]
        if abs(left - 0.5 * gain) > 0.001 or abs(right + 0.25 * gain) > 0.001:
            raise ValueError(f"Wrong stereo gain at frame {frame}: inspect {left}, {right}")
    print(f"Verified dry, padded and drained responses at frames {starts}")


def verify_phase(samples):
    if len(samples) % 2 or not all(map(math.isfinite, samples)):
        raise ValueError("Invalid stereo stream: check PipeWire format and channel count")
    offset, guard, span = 84_000, 64, 100_000
    left, right = samples[::2], samples[1::2]
    start = next((i for i, x in enumerate(left) if abs(x) > 0.005), None)
    if start is None or len(left) < start + offset + guard + span:
        raise ValueError("Missing phase markers: check the private 48 kHz output")
    # Allow for resampling at the monitor boundary. Compare both ears on the
    # same clock so any phase error between the two sources still shows up.
    expected = start + offset
    edge = next(
        (i for i in range(start, expected + guard + 1) if abs(left[i] - 32 * right[i]) > 0.01),
        None,
    )
    if edge is None or abs(edge - expected) > guard:
        raise ValueError("Wrong entry time: check the first stereo span and source offset")
    if any(abs(left[i] - 32 * right[i]) > 0.00001 for i in range(start, expected - guard)):
        raise ValueError("Wrong initial pan: check the resident voice and the listener")
    end = expected + guard + span
    if any(abs(left[i] - right[i]) > 0.00001 for i in range(expected + guard, end)):
        raise ValueError("Phase mismatch: check indexed entry and natural wrap")
    for i in range(start, end - 255, 256):
        if max(map(abs, left[i:i + 256])) < 0.005:
            raise ValueError(f"Silence at frame {i}: check for a dropped buffer")
    print(f"Verified entry at frame {edge - start} and {span} aligned stereo frames")


def verify_pressure(samples):
    left = list(map(abs, samples[::2]))
    start, end = steady_guard(samples[1::2], 600, 0.0625, minimum=16000)
    first = next((i for i in range(start, end) if abs(left[i] - 0.125) > 0.001), end)
    last = next((i for i in reversed(range(start, end)) if abs(left[i] - 0.25) > 0.001), start)
    if first - start < 7000 or end - last < 7000 or last - first > 2048:
        raise ValueError(
            f"Unexpected replacement at frames {start}, {first}, {last}, {end}: "
            "check decoder readiness and guard continuity"
        )
    print(f"Verified 128 players, {end - start} uninterrupted guard frames and one replacement")


def steady_guard(channel, period, level, minimum=42000):
    active = [i for i, value in enumerate(channel) if abs(value) > level / 2]
    if not active or active[-1] - active[0] < minimum:
        raise ValueError("Missing guard channel: check the two players and the output sink")
    start, end = active[0] + 1024, active[-1] - 1024
    for i in range(start, end):
        if abs(abs(channel[i]) - level) > 0.001 or (
            i >= start + period and abs(channel[i] - channel[i - period]) > 0.001
        ):
            raise ValueError(f"Unstable guard at frame {i}: check phase, gain and output deadlines")
    return start, end


def verify_weather(samples):
    left, right = samples[::2], samples[1::2]
    start, end = steady_guard(right, 600, 0.03125)
    # Dry weather, blocked rain with the legacy setting, rain on Master, dry again.
    windows = [0.0625, 0, 0.03125, 0.0625]
    for step, expected in enumerate(windows):
        middle = start + (end - start) * (2 * step + 1) // 8
        if any(abs(abs(x) - expected) > 0.001 for x in left[middle - 3000:middle + 3000]):
            raise ValueError(f"Unexpected weather level in interval {step}: check routing and admission")
    print(f"Verified the dry and wet transitions with {end - start} continuous gameplay frames")


def verify_emitters(samples):
    left, right = samples[::2], samples[1::2]
    # Ears at the two sources give gains of 1 and 0.125. Undo that pan.
    a = [(l - r / 8) * 64 / 63 for l, r in zip(left, right)]
    b = [(r - l / 8) * 64 / 63 for l, r in zip(left, right)]
    level = 0.125 * (1 - 1 / 900)
    start, end = steady_guard(b, 600, level)
    for step, (gain, period) in enumerate([(1, 600), (0.5, 300), (0, 0)]):
        middle = start + (end - start) * (2 * step + 1) // 6
        clip = a[middle - 3000:middle + 3000]
        crossings = sum((x > 0) != (y > 0) for x, y in zip(clip, clip[1:]))
        if period and abs(crossings - 2 * len(clip) / period) > 1:
            raise ValueError(f"Unexpected speed in interval {step}: check the emitter's pitch")
        if any(abs(abs(x) - level * gain) > 0.001 for x in clip):
            raise ValueError(f"Unexpected volume in interval {step}: check the emitter's gain and stop")
    print(f"Verified A retuned then stopped while B held phase over {end - start} frames")


def verify_pumps(samples):
    left, right = samples[::2], samples[1::2]
    active = [i for i, (l, r) in enumerate(zip(left, right)) if max(abs(l), abs(r)) > 0.0001]
    if not active or active[-1] - active[0] < 120000 or len(left) - active[-1] < 24000:
        raise ValueError("Missing pump sequence: check the F5 shortcut and the editor's project")
    start, end = active[0] + 2400, active[-1] - 2400
    # At 250 pixels, the nearer ear receives unity gain and the other half.
    a = [(2 * left[i] - right[i]) / 1.5 for i in range(start, end)]
    b = [(2 * right[i] - left[i]) / 1.5 for i in range(start, end)]
    # Eleven complete 440 Hz cycles fit into 1200 frames at 48 kHz.
    if any(abs(x - y) > 0.0002 for x, y in zip(b, b[1200:])):
        raise ValueError("Pump B changed phase: check pan, playback position and buffer continuity")
    level = 12000 / 32768 * 0.8 * (1 - 250 / 900) / math.sqrt(2)
    for step, (gain, cycles) in enumerate([(1, 44), (0.5, 88), (0, 0)]):
        mid = len(b) * (2 * step + 1) // 6
        for channel, volume, frequency in [(a, gain, cycles), (b, 1, 44)]:
            clip = channel[mid - 2400:mid + 2400]
            rms = math.sqrt(sum(x * x for x in clip) / len(clip))
            crossings = sum(x < 0 <= y for x, y in zip(clip, clip[1:]))
            if abs(rms - level * volume) > 0.001 or (frequency and abs(crossings - frequency) > 1):
                raise ValueError(f"Unexpected sound in interval {step}: check pump volume, pan and pitch")
    print(f"Verified Pump A at 440 Hz, 880 Hz and stopped, Pump B steady over {len(b)} frames")


def verify_sfx(samples, root):
    if not (root / "sfx").is_dir():
        raise ValueError("Missing SFX fixtures: pass the blockloom desktop binary test executable")
    left, right = samples[::2], samples[1::2]
    if not left or left != right:
        raise ValueError("Missing or unequal output channels: check the 48 kHz stereo sink")
    cursor = frames = 0
    output = left.tobytes()
    for preset, count in (("Pickup", 12000), ("Landing", 19200)):
        for variant in range(1, 5):
            path = root / "sfx" / f"{preset}-{variant}.wav"
            with wave.open(str(path), "rb") as clip:
                encoding = clip.getframerate(), clip.getnchannels(), clip.getsampwidth()
                if encoding != (48000, 1, 2) or clip.getnframes() != count:
                    raise ValueError(f"Wrong format in {path.name}: check the preset defaults")
                pcm = array.array("h", clip.readframes(count))
            reference = array.array("f", (sample / 32768 for sample in pcm)).tobytes()
            start = output.find(reference, cursor)
            if start < 0 or start % left.itemsize or any(output[cursor:start]):
                raise ValueError(
                    f"Changed or truncated {path.name}: check the preview queue and device drain"
                )
            cursor = start + len(reference)
            frames += count
    if any(output[cursor:]):
        raise ValueError("Unexpected audio after the final clip: check the preview queue")
    print(f"Verified all eight previews against {frames} baked frames in both channels")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "binary", type=Path, help="Runtime tests, GPUI tests for --sfx, editor for --pumps or shell for packaged games"
    )
    parser.add_argument("--listening-dir", type=Path, help="Write level-matched WAVs from --acoustics to a new folder")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--sfx", action="store_true", help="Compare desktop previews to baked WAVs")
    mode.add_argument("--phase", action="store_true", help="Compare indexed and resident loops")
    mode.add_argument("--pressure", action="store_true", help="Check the native voice caps")
    mode.add_argument("--weather", action="store_true", help="Check the audible weather option")
    mode.add_argument("--emitters", action="store_true", help="Check two actors sharing one loop")
    mode.add_argument("--game", action="store_true", help="Build and play a Linux game with native logic")
    mode.add_argument("--acoustic-controls", type=Path, help="Check moving rooms, missing geometry and local admission in the station")
    mode.add_argument("--acoustics", type=Path, help="Check the generated station game with a runtime binary")
    mode.add_argument("--hearing", action="store_true", help="Check the bell and guard replies in 3D")
    mode.add_argument("--targets", action="store_true", help="Check actor replacement in compiled 3D games")
    mode.add_argument("--pumps", type=Path, help="Play the exported Pumps project in the GPUI editor")
    mode.add_argument("--compiled-pumps", type=Path, help="Build Pumps and check both native server modes")
    mode.add_argument("--mix", type=Path, help="Check mono compatibility and layered loop paths in Pumps")
    args = parser.parse_args()
    if args.listening_dir and not args.acoustics:
        parser.error("No listening source: use --listening-dir with --acoustics")
    binary = args.binary.resolve(strict=True)
    if project := args.pumps or args.compiled_pumps or args.mix:
        if not (project / "assets/sounds/hum.wav").is_file():
            raise ValueError("Missing test project: pass the Pumps folder made by loom_source_round_trip")
        if args.mix:
            import audio_mix

            with tempfile.TemporaryDirectory(prefix="blockloom-mix-") as tmp:
                audio_mix.check(capture, binary, Path(tmp), project)
        elif args.pumps:
            verify_pumps(capture(binary, "--pumps", project=project))
        else:
            import audio_game

            with tempfile.TemporaryDirectory(prefix="blockloom-pumps-") as tmp:
                root = Path(tmp)
                shutil.copytree(project, root / "Pumps", symlinks=True)
                launcher = audio_game.package(binary, root, "Pumps")
                for server in ("integrated", "direct"):
                    verify_pumps(capture(launcher, "--game", server=server))
    elif args.acoustic_controls:
        import audio_acoustics

        audio_acoustics.controls(capture, binary, args.acoustic_controls)
    elif args.acoustics:
        import audio_acoustics

        for server in ("integrated", "direct"):
            print(f"Station on {server} server")
            destination = args.listening_dir if server == "integrated" else None
            capture(binary, "--acoustics", project=args.acoustics, server=server,
                    check=lambda samples, root: audio_acoustics.verify(samples, root, destination))
    elif args.hearing:
        import audio_hearing

        with tempfile.TemporaryDirectory(prefix="blockloom-hearing-") as tmp:
            root = Path(tmp)
            launcher = audio_hearing.build(binary, root)
            for server in ("integrated", "direct"):
                audio_hearing.verify(capture(launcher, "--game", server=server), server)
            samples = capture(binary.with_name("blockloom"), "--pumps", project=root / "Audio")
            audio_hearing.verify(samples, "editor")
    elif args.targets:
        import audio_targets

        for view in ("near", "far", "reverse"):
            for strict in (False, True):
                with tempfile.TemporaryDirectory(prefix="blockloom-targets-") as tmp:
                    launcher = audio_targets.build(binary, Path(tmp), strict, view)
                    for server in ("integrated", "direct"):
                        samples = capture(launcher, "--game", server=server)
                        audio_targets.verify(samples, strict, view, server)
    elif args.game:
        import audio_game

        with tempfile.TemporaryDirectory(prefix="blockloom-game-") as tmp:
            launcher, clip = audio_game.build(binary, Path(tmp))
            audio_game.verify(capture(launcher, "--game"), clip)
    elif args.sfx:
        capture(binary, "assets::audio::tests::isolated_sound_effect_output", check=verify_sfx)
    elif args.weather:
        verify_weather(capture(binary, "sound::tests::pressure::isolated_weather_output"))
    elif args.emitters:
        verify_emitters(capture(binary, "sound::tests::pressure::isolated_emitter_output"))
    elif args.pressure:
        verify_pressure(capture(binary, "sound::tests::pressure::isolated_capacity_output"))
    elif args.phase:
        verify_phase(capture(binary, "sound::phase::isolated_phase_output"))
    else:
        verify(capture(binary))
