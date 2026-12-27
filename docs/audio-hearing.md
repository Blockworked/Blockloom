# Gameplay hearing

A bell can alert a guard in the next room even when the player is too
far away to hear it. Blockloom tests the route to each actor when the
bell rings. Only a player in earshot gets the caption. Muting playback
doesn't affect the caption or the guard's reaction.

## Make a bell

1. Place a Bell, a Guard and a Player. Give the wall between rooms a
   queryable solid collider and leave a gap for the door.
2. On Bell, use **play sound at** with `assets/sounds/bell.wav`, Bell as
   the target and looping off.
   The rule applies to positional one-shots using that file. Global sounds
   and loops keep their ordinary playback.
3. In [Project Settings](audio-settings.md), open **Soundscape**, then
   **Hearing cues**. Add a cue for the same file. Enter Player as the player
   actor, Guard as a listener, and Ring as the listener message. Use
   **Through openings** and enter Bell as the caption.
4. On Guard, put the investigation under **When I receive** Ring. A hearing
   message goes only to the selected listeners that heard the sound.
   A normal broadcast named Ring would still reach every matching strand.
5. Move Player and Guard together on the other side of the wall. Try an
   open door, then seal the gap with a solid collider and run again.
   With a sealed wall the guard stays put and no caption appears.

You can also pass this example as the `soundscape` argument of
`set-soundscape`. The command replaces the scene's soundscape. Include
any other settings to keep.

```json
{
  "hearing": [
    {
      "sound": "assets/sounds/bell.wav",
      "player": "Player",
      "listeners": ["Guard"],
      "message": "Ring",
      "radius": 16,
      "path": "Opening",
      "caption": "Bell",
      "directional": true,
      "priority": 100,
      "coalesce": false
    }
  ]
}
```

## Who hears it

Use one rule per file. Actor IDs take precedence over names. Names ignore
ASCII case, with the smallest ID winning ties. When you rename an actor
in Studio, its cue follows it. A name that would point to another actor
uses the actor's ID instead. Removing a player leaves a fresh missing ID
in the player field, so reusing the old name or ID cannot reveal the sound.
Choose a replacement to hear it again.

Repeating a listener by name and ID still sends it one message per
occurrence. Messages start the
normal handler on the next simulation tick. Two messages that start the
same strand together restart that strand in place. Use separate messages
for bells that need independent handlers.

Leave the player empty for a guard-only rule. The ordinary mixer then
decides what the player hears and the rule cannot show a caption. With
a player selected, a missing player, missing source, blocked path or
failed query suppresses local playback and the caption. A guard on the
other side can still hear the bell. The camera, voice limits, file loading
and mixer settings determine the final audio after this check. Keep the
camera near the player if its perspective should match the caption.

The radius measures the length of the accepted route in metres in 3D and
pixels in 2D. Zero uses the normal positional range, 45 m or 900 px.
Gain falls to zero at that outer limit. Changing the scene dimension
converts a custom radius and caps it at the new outer limit.
**Direct only** requires a clear segment. **Through openings** also looks
along the first wall for a clear bend. Its search uses **Corner muffle**
in the soundscape settings. Zero disables
the bend search. A narrow opening or a route with several corners can be
missed. A closed wall blocks the cue even if ordinary playback allows sound
through walls or occlusion is off.

Only static scenery counts, including fixed bodies. Triggers and moving
bodies do not block a cue. On desktop a startup cue waits for the first
physics step so an unbuilt wall cannot sound like an open door.

## Captions

A caption can be a localization key or plain text. Desktop looks up that
key and the direction labels `Left` and `Right` in the current language.
Direction follows the apparent arrival of the sound relative to the
player's right side in 3D or the horizontal axis in 2D. A sound near the
centre gets no direction label. Leave the caption empty when your own
interface already announces the event.

Each occurrence has its own ID, even when two bells say the same thing.
A repeated delivery of the same ID is ignored. **Group repeated cues**
combines matching text from the same rule and shows a count. The three
highest-priority rows stay visible for three seconds of play after their
last occurrence. Newer rows win ties. A pause freezes the countdown and
a scene change clears it.

Desktop anchors the highest-priority row near the bottom of the screen.
Captions follow the game's text size and wrap at word boundaries when
possible. Each row is a polite live status that leaves keyboard focus alone.
Set `BLOCKLOOM_CAPTIONS=0` before launch to hide captions. The
integrated desktop player receives only the local player's accepted rows.
These labels and occurrence IDs are absent from LAN snapshots. This is
a local player feature. It does not hide a multiplayer game's ordinary
sound effects from remote clients.

Loom and browser Preview support the rule in 3D with literal captions.
Use **Hide captions** in the browser player to turn them off. Use desktop
Play for 2D. Screen reader behavior depends on the platform and reader.

## Limits and diagnostics

- An edit can contain 128 rules, 512 listeners per rule and 2,048 listener
  entries total. Paths allow 512 bytes. Names, messages and captions
  allow 128 bytes each.
- Each tick admits up to 32 occurrences by descending priority from 255
  to 0, with earlier sounds first on ties. A player is checked before
  that sound's listeners. Across those sounds, 512 listener entries and
  256 rays are available. Direct paths cost at most one ray. A bend search
  reserves up to 12 rays and returns unused capacity. Actors at the same
  position share the decision for that occurrence.
- A failed or incomplete query never reuses a previous acceptance.
  Browser physics and pending script events also have shared limits.
- On desktop enable the `blockloom::hearing` debug tracing target to inspect
  the tick, occurrence, source, observer and result. Each active tick reports
  the candidate, skipped, ray, accepted and unevaluated counts. The trace
  uses game actors and simulated positions. It requires no microphone.

The core hearing tests cover the doorway, range boundary, budget exhaustion,
private message delivery and repeated caption IDs. The runtime tests run
the bell through headless Rapier and check the native accessibility nodes.
For a local timing sample, run the ignored `hearing::tests::hearing_cost`
test with `--nocapture` on an optimized build. It times the hearing pass in
open and sealed rooms with 1, 8 and 32 sources and 100 and 500 listeners.

The [Linux output check](audio.md#verification) places the player and west
guard on one side of a static collider and the east guard on the other.
It measures four different signals in both output channels.

| Action | Bell audible | Actors that reply |
| --- | --- | --- |
| Ring on the west side | Yes | West guard |
| Ring on the east side | No | East guard |
| Remove the wall and ring on the east side | Yes | Both guards |
| Broadcast the same message without ringing | No | Both guards and a bystander |

The bystander has the same handler but is absent from the listener list.
The last step checks that the handler works. This test covers sound and
message delivery. Reading the caption with assistive technology is a
separate check.

For a visual check, try a one-word caption and then a sentence long
enough to wrap, with direction enabled. Both should sit in the centre
of the Game view with padding around the entire label. Check that the
last line includes the direction. Repeat in the exported game.

The private Xvfb audio test uses a software renderer and an opaque file
descriptor in place of a real shared GPU image. That path can shift the
entire view sideways. Check placement with the normal GPU preview or
start the editor with `BLOCKLOOM_GPUI_MJPEG=1`.
