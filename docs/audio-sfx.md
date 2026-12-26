# Bake sound effects

Open **Assets** in the desktop editor, clear the search and choose
**Sound effects**. Use **Pickup** for a rising chirp with a short attack
or **Landing** for a low impact with a noisy edge.

1. Click 1 through 4 to hear each variation. Click the playing number
   again or press Escape to stop it. Previews stay in memory.
2. Give the family a name and adjust the settings. Changing the seed
   changes all four variations. Changing pitch keeps the length fixed.
3. Choose **Bake four sounds**. The editor opens the new folder and
   selects its recipe. A name already in use is refused, so another bake
   cannot replace an approved set.
4. Use any WAV in a **play sound** block, or select an actor, stop the game
   and click **Add sound block** on the recipe. In the block palette,
   open **Custom** and drag your block from **My blocks**. Undo removes
   the block and leaves the files available.

For example, use a pickup counter as the input to **Play Coin for event**.
The block rounds the input and uses its remainder modulo four. Events
0, 1, 2, 3 and 4 play files 1, 2, 3, 4 and 1. Passing the same number
again always chooses the same file. A fixed input always plays one variation.
Use an event number from the simulation to keep replays consistent.

| Setting | Pickup | Landing | Range |
| --- | --- | --- | --- |
| Seed | 1 | 1 | 0 to 4,294,967,295 |
| Duration | 250 ms | 400 ms | 80 to 1,000 ms |
| Pitch | 100% | 100% | 50 to 200% |

Use whole numbers. Names can include letters, digits, spaces, hyphens
and underscores, up to 48 UTF-8 bytes.

## Change a sound

Select the `.sfx.json` recipe in Assets and choose **Edit a copy** to
start from its settings. Give the new family a different name. The
original block still uses its original files.

The four WAV paths are ordinary, editable slots inside the custom block.
You can use your own recording for one of them. To move a family intact,
move the folder in Assets. Individual moves and renames update existing
blocks but leave the recipe unchanged.

The recipe records the generator version, settings, variant IDs, filenames
and SHA-256 digests. Edit a copy and Add sound block verify the files
against it first. A missing or edited file, a changed recipe or an
unsupported version stops those actions. Restore the original set or
bake under a new name. Playback reads only the WAVs. Keep both the
approved WAVs and the recipe in version control.

## Shell

Run these commands in one session with an open project and selected actor.

```text
bake-sound-effects name=Coin preset=pickup seed=1 durationMs=250 pitch=100
bake-sound-effects name=Fall preset=landing
check-sound-effects path=assets/sounds/Coin/Coin.sfx.json
add-sound-block path=assets/sounds/Coin/Coin.sfx.json
```

The bake and check replies include the manifest path, recipe and a
`sounds` array in variant order. The last command returns the custom
block ID. Pass `actorId` to require the same actor to still be selected.

## Format and checks

Version 1 uses fixed-point oscillators, a filtered noise source, a
pitch sweep and a smooth attack with a decaying envelope. Each
variation starts from an independent seed. Preview and bake share
the encoder. Each WAV is mono, signed 16-bit little-endian PCM at
48 kHz, has silence at both ends and peaks at 22,000 out of 32,767.

The two default families together take 249,952 bytes of WAV data
including eight 44-byte headers. The editable Loom exporter embeds the
literal paths as 22,050 Hz mono clips. For these defaults that is
114,664 bytes of PCM before hex encoding and JSON overhead. A desktop
preview does not establish browser output latency or device behavior.
Test the exported game on its intended device.

Run `cargo test --locked -p blockloom-app --lib sfx` for the byte
fixture, Rodio decoding, version checks, 1,000-event VM replays,
the local Loom export and byte checks of Linux and standalone Web
packages staged with placeholder players. Run
`cargo test --locked -p blockloom --bin blockloom -- assets::` for the
desktop form, mixer and actor assignment checks.

### Capture desktop previews on Linux

Build the desktop test executable with
`cargo test --locked -p blockloom --bin blockloom --no-run`. Pass the printed
path to `python3 scripts/check-audio-output.py --sfx <test-executable>`.
This uses Bubblewrap, D-Bus, PipeWire, WirePlumber, `pw-cli` and `pw-record`
to capture a private 48 kHz stereo null sink.

The check compares both channels to all 124,800 source frames in order.
It allows silence between clips. The preview queue includes 150 ms of
silence after each clip so the device can finish playing buffered audio.
This time stays out of the WAVs and the game. Stopping a preview cancels
the queue immediately.
