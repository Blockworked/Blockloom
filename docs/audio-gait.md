# Footsteps across walk and run

Use the model's shared stride to play a footstep as walk blends into run.
A change of the dominant clip can skip a frame marker. A footstep on the
shared cycle still plays when the change lands exactly on a plant.

## Try it in the desktop editor

1. Start with the **Third person** sample and import a short boot sound into
   **Assets**. Select the player and open **Appearance** in the Inspector.
2. Under **States**, select **Locomotion** and choose **Add footstep**.
   Pick the file inside your project. Repeat for the other foot. Both steps
   can use the same recording.
3. Check **Phase** for each step. Zero is the first plant on each wrap and
   0.5 is halfway through the stride. The editor suggests unused measured
   plants, giving slower clips more weight. With no contact data it divides
   the largest gap. Edit the phase to any fraction from 0 up to 1, excluding 1.
   Clear a file field to remove that step.
4. Press Play. Walk, sprint, change speed mid-step, stop and jump. Check the
   timing at each speed. If a marker also plays that file, remove one of the
   two sound requests. You can keep other marker blocks such as a step counter.

**Add footstep** needs a blend point with a positive stride. For a custom model,
name its feet in the Animation component's IK settings and use **Read clips
from model** on the Clips tab. Use looping clips and align their plants. Each
footstep has one fixed phase, even when the contact timing differs across clips.

## Data and behavior

In a state's `blend` object, the optional `gait_sounds` list accepts up to eight
entries. For `set-actor-component`, keep the rest of the Animation component
and add this field to the desired blend.

```json
{
  "gait_sounds": [
    {"id": "left", "phase": 0, "sound": "assets/sounds/boot.wav"},
    {"id": "right", "phase": 0.5, "sound": "assets/sounds/boot.wav"}
  ]
}
```

IDs must be unique within the blend. Each cue fires once when the advancing
phase crosses it, including the end of the tick and excluding the start.
Entering a state at zero waits for the first wrap before firing phase zero.
Pausing, idling, switching state and restarting never replay missed steps.
An actor with a character motor must also be grounded. Each step is a local
positional effects voice bound to that actor. Headless servers load no step
audio. Usual loading, gain, stop and voice limits apply. Gameplay hearing
rules run on block sound requests. Footsteps send no additional gameplay
messages.

The player discards jumps over four strides and allows up to 32 step requests
across the scene per fixed tick, logging a warning when it skips requests.
The editor checks matching literal sound paths in marker strands on this actor.
Review scripted playback and computed paths yourself. Editable Loom export
rejects authored footsteps.

## Verification

Run the following focused checks from the Blockloom checkout.

```sh
cargo test --locked -p blockloom-core --lib gait_sounds
cargo test --locked -p blockloom-runtime --lib anim2d::
cargo test --locked -p blockloom --bin blockloom gait_
cargo test --locked -p blockloom-app --test loom_export gait_
```

The fixed-step fixture changes clip ownership just before, on and after
both plants, in both directions. Of the 24 scheduled contacts, four lose
the old marker at the switch. The marker strand produces 20 play requests
with or without footsteps. The shared stride covers every contact. Other
cases cover a stationary idle, two fixed steps in one update, a state
change on a plant, airborne motion, a headless server and a new player.

For the bundled model, the second plant falls at about 0.4917 when walking
and 0.5333 when running. The suggested second step uses phase 0.5077. In
120 ticks at each speed, every request lands within one tick of the
measured contact at 60 Hz. Both clips use phase zero for the other foot.

These checks count voice entities and simulation ticks. Decoder latency,
physical audio onset and rendered foot placement need separate measurements.
