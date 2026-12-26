# Check a sound with one ear

A cue can sound fine in Assets and disappear in a game. **Play sound**
in Assets previews the source channels. **Play sound at** in the game
combines those channels before panning. Equal samples with opposite
polarity cancel at that step. Turning up the volume cannot restore them.

## Author a cue

1. Listen to the important part of the clip in Assets. Try a boarding
   chime on its own, then with the motor and wind running.
2. In Play, follow the same path with each ear alone. Try standing beside
   the emitter and across a wall. Check both **play sound** and
   **play sound at** if the cue may use either block.
3. Check the game mix again with mono enabled on the output device, where
   available. Test ordinary stereo separately. A centered background can
   stay loud while a short cue disappears.
4. If the cue disappears, try a deliberately recorded or edited mono
   version for that cue. Leave stereo ambience separate. Check both ears
   again and balance the level in Play. Provide a visual cue for important
   information such as where to board.

Blockloom has no game-wide mono switch. Device mono combines the final
channels. It cannot recover a cue already lost at the emitter.

## Native signal checks

Run these focused tests from the repository root after preparing dependencies.

```sh
cargo test --locked -p blockloom-runtime --lib sound::mono::
cargo test --locked -p blockloom audition_keeps_the_first_stereo_frames
```

The runtime tests decode in-memory float WAVs through `FxSource` and
pull interleaved stereo from a 48 kHz Rodio mixer. The checks use both
`Player` and `SpatialPlayer`. The clip stays dry. The positional controls
include the default Bevy ear spacing, a 0.2-unit gap, mirrored positions,
distance falloff, a supplied attenuation factor and mute.

| Case | Expected signal |
| --- | --- |
| Same sample in both input channels | Twice the mono amplitude before positional gains in Rodio 0.22.2 |
| Opposite polarity for 20 ms in one second | Silence for that cue in both positional channels. Whole-clip stereo average loses only 0.1363 dB |
| Deliberately centered mono version | The cue reaches both channels |
| Left-only or right-only signal | Averaging the pair loses 6.0206 dB relative to the active channel |
| Both one-sided sources together with opposite polarity | The average cancels despite each source passing alone |
| Same pair under a centered background | The background remains after the cue vanishes |

The diagnostic compares the power of `(left + right) / 2` with the
stronger input channel over each marked window. It ignores windows below
-40 dBFS RMS and checks losses of 12 dB or more. These are test thresholds.
There is no automatic asset rewrite or gain correction.

## Startup regression

With unpatched Rodio 0.22.2, connecting an empty player before appending a
clip could make the mixer read mono, 48 kHz metadata. In the offline
48 kHz stereo test, the first 512 interleaved samples became 512 duplicated
frames. This shifted the cue by 256 frames. The same issue affected the
two outputs of a positional player, even for mono input.

The pinned Rodio patch waits for the first source and uses the requested
speed when connecting. The Bevy audio patch applies initial settings before
append because a rate converter can read samples immediately. Assets queues
the source before attaching its player. Tests check gain, speed, pan,
pause and silence at startup with 44.1, 48 and 96 kHz inputs.

## Left and right

Test both channels before folding to mono. With one machine 250 pixels to
the right, the unpatched Linux player put twice as much signal in the left
channel. The directional term in Rodio favoured the more distant ear.
The native patch makes direction and distance agree. The tests check the
first sample and the rest of a 20 ms window in both directions, using the
2D camera scale and near and distant 3D sources. Centred gain stays the same.

## Live pitch

Some decoders, including the WAV decoder, can report a single span of
unknown length. Rodio's mixer could then keep using the starting rate
after a **set sound pitch** block changed the player speed. The
[patched converter](../patches/README.md#native-audio) checks for changes
at whole frames roughly every 5 ms. A steady rate keeps the current
interpolation phase. This interval excludes player control polling and
device buffering.

The tests read a ramp through both players at 1x, 2x, 0.5x, 1.25x,
0.125x, 4x and back to 1x. Playback must keep advancing across each
change. A separate 44.1 kHz ramp checks that the converter retains its
fractional position at a steady speed.

The [Linux mix check](audio.md#follow-the-same-two-machines-across-players)
also captures a private PipeWire monitor during Play and in a packaged
game. A 20 ms marker has opposite polarity in the two channels. The global
cue keeps both samples at +0.0625 and -0.0625. The same marker disappears
in positional playback. A mono replacement 250 pixels left of the listener
measures about 0.04514 on the left and 0.02257 on the right. The test checks
the middle of each region to allow for resampling at the edges.

Hardware conversion, platform mono, listening with one ear and recognizing
the cue during play need separate checks.
