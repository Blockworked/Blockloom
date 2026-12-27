# Navigation phrases

Keep the game in charge of the hint. Show localized text on the gameplay
event, using an occurrence ID and the current route to discard repeats and
obsolete directions. Prepare the matching dry sound early. Balance the
[Music bus](audio-settings.md) under it and keep the hint available when
audio is off. Retire the text and sound together when the route changes.
A new occurrence can repeat the same wording.

## What the test compares

Run `cargo test --locked -p blockloom-runtime --lib sound::phrase:: -- --nocapture`
on desktop. The study 223 adapter lives entirely in the test module. It
adds no block, network event or output device.

- The authored graph pairs `say` and `play sound`, clears both, then repeats
  the same pair. It runs directly and through the integrated server. The
  test observes the pending effects, local speech, voice and submitted
  Bevy player. It checks both a balanced Music bus and a file-triggered
  duck. With no output device a submitted file can still trigger the duck.
  A player or filename alone cannot establish when a phrase was heard.
- The local adapter checks ownership, run, scene, revision, source tick and
  sequence. One pending or active occurrence owns the slot. It rejects
  duplicates and busy arrivals without growing a queue. In this fixture,
  twelve ticks is too old. A separate local clock starts at acceptance.
- Two immutable numeric signals stand in for the localized clips. A Rodio
  player combines the selected signal with the music in one source.
  A second, independent critical signal joins at the mixer. The music
  drops 6.02 dB over 24 ms, reaches the manually balanced level at the
  first phrase sample and recovers over 80 ms. The louder critical probe
  still exceeds the phrase.
- Missing or muted output falls back to text immediately. A delayed decode
  or stalled callback has 120 ms before fallback. The display model checks
  for a full frame of slack before 160 ms. Later readiness cannot start
  the phrase. Loss of output after onset keeps the text and releases the
  music. A valid line remains available for 1.5 seconds.

## Evidence limits

In 20 modeled start offsets at 48000 Hz, the 95th percentile and maximum
delay from first phrase sample to observing the caption board were both
736 samples (15.33 ms). The model uses 128-frame audio blocks and an
800-frame display interval. Direct and integrated graph delivery run
headless. The source and mixer checks run offline.

A separate Linux check rendered the adapter's numeric probes with Bevy
AudioPlugin and CPAL into a private ALSA file sink at 44100 Hz. Each
of four cases ran 20 times, alternating the two locale signals. Normal
phrases started 1059 output frames after the bed began. Withdrawal at
12 ms produced no phrase. Cancellation one 128-frame source block after
onset ended the phrase at output frame 1177. Both edges were within one
output frame of their scheduled positions. A known silent route left the
bed unchanged. The sink has no hardware clock.

Keep the adapter experimental. A promotion decision still needs isolated
application loopback, measured display paint in native Play and an installed
player, and listening trials in both languages. Check real cancellation
latency, pause, restarts and device loss with the same fixture. Keep traces
to opaque occurrence numbers, timing and status. Never capture other
applications or a microphone.
