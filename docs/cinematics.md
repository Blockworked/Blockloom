# Cinematics

A cutscene is a named camera reel that plays on the wall clock: cuts, dolly
moves, signal markers, slow motion and volume grades. It keeps playing while
`pause game` freezes world strands, the way interface strands do.

Reels live on the scene (`World.cutscenes`, up to 32). Make them in the
editor's Cutscenes panel, or write them as data (see below).

## The Cutscenes panel

Open **Cutscenes** from the bottom tab strip or the command palette. **New
cutscene** starts one with a shot of what the scene view shows. Pick another
from the list at the left of the toolbar. With nothing picked on the
timeline, the fields rename the cutscene, and the buttons under them
duplicate or delete it. Renaming follows through to the scene's `play
cutscene` blocks, and renaming an actor follows through to the shots and
volume keys that name it.

Each row has a **+** that adds at the playhead. Double-click an empty spot on
a row to add there instead.

- **Shots** play back to back. Drag a shot by its middle to reorder it and by
  either edge to trim it. Trimming the front starts later into the same
  camera move. Everything after a shot moves with it, and the marks on the
  other rows stay with the shot they sit in. Removing a shot removes its
  marks too.
- **Camera** holds the keys of each shot's camera move. The camera eases from
  one to the next, and one key alone is a fixed camera. A key lies inside its
  shot. Trimming or splitting a shot keeps keys past its edges, out of sight,
  so the part that shows still moves the same way.
- **Signals**, **Slow motion** and **Volumes** are described below.

A shot's **Camera** field says what it frames with: its own keys, or an actor
whose position and facing it takes. Choosing an actor clears the keys.

### Framing a shot

1. Move the scene view to the frame you want.
2. Put the playhead where the camera should be there.
3. Press **+** on the Camera row, or K.

To change a key, pick it, move the view and press **Take the view**. The key
keeps its time. Turn on **Look through the camera** (the eye) to see the shot
at the playhead. Steering the view from there takes the camera over where it
stands and at its angle of view, so you can nudge a frame and key it again.
With the eye off, the scene view draws the camera moves instead: the picked
shot's keys as small cameras, and a yellow one at the playhead.

**Play** runs the cutscene in the scene view with its volume weights. Nothing
else in the world runs: signals show by name beside the clock and slow motion
as a speed. Stop the game first, since the scene view needs the idle world.

Drags catch on cuts, marks and the playhead; hold Alt for none. The wheel
zooms about the pointer, Shift with the wheel pans, and **Fit the timeline**
shows it all again.

| Key | Does |
| --- | --- |
| Space | Play or pause |
| Left, Right | Move the playhead 0.1 s, or 1 s with Shift |
| Home, End | Go to the start or the end |
| K | Key the camera at the playhead |
| S | Split the shot at the playhead |
| Delete | Remove what is picked |
| Escape | Cancel a drag, or pick nothing |

Every finished drag, field or button is one undo step.

## Cutscenes as data

`set-cutscene cutscene={...}` adds a reel to the open scene and `set-cutscene
name=Opener cutscene={...}` replaces one, under a new name if it has one.
`remove-cutscene name=Opener` takes it out. `set-scene-component` with
`{"component": "Cutscenes", "cutscenes": [...]}` writes all of a scene's reels
at once. `show-cutscene view={...}` shows one in the scene view the way the
panel does. A reel looks like this:

```json
{
  "name": "Opener",
  "duration": 10.0,
  "shots": [
    {
      "camera": "CamA",
      "fov": 55.0,
      "dur": 3.0,
      "path": [
        {"at": 0.0, "pos": [0, 2, 8], "look": [0, 1, 0], "roll": 0.0},
        {"at": 3.0, "pos": [4, 2, 6], "look": [0, 1, 0], "roll": 0.0}
      ]
    },
    {"camera": "CamB", "dur": 7.0, "path": []}
  ],
  "signals": [{"at": 3.0, "name": "beat"}],
  "slowmo": [{"at": 3.0, "scale": 0.4}],
  "volumes": [{"at": 0.0, "volume": "Cave", "weight": 0.8}]
}
```

Shots play back to back. A shot frames its camera actor's pose, or travels
its dolly path when one is given (positions are absolute; an empty path is a
hard cut). `look` is the world point the camera faces, `roll` the Dutch
angle in degrees, `fov` optional per key. A key's `at` is seconds into its
shot; one before 0 or past `dur` still eases the part that shows. `duration`
only counts for a reel with no shots. A shot naming no actor holds the
last frame and reports itself once in the run log. 2D shots frame position
only, never FOV.

## Blocks and scripts

- `play cutscene` starts a reel by name; the strand carries on. Playing a
  second reel cuts the first without firing its end strands.
- `skip cutscene` jumps to the end marker: remaining signals fire in order,
  then `when cutscene ends` runs. Quiet with nothing playing.
- `when cutscene signal` runs when the reel passes the named marker (empty
  matches any); `when cutscene ends` runs when the reel gets there.
- `shake camera by` kicks trauma 0-1 higher on top of what is shaking; the
  view settles as it decays. Independent of any reel.
- `set time scale to` slows the world for the rest of the run (1 is normal,
  0 freezes world strands). The reel's slow-motion keys only move it while
  no block has. `hitstop` freezes world strands for a number of render
  frames; interface strands and the reel clock tick on through both.
- `set letterbox to` shows the bars for nonzero, hides them for zero;
  `fade screen to` fades to `black` or `white`, or clears for `none`.
- `is cutscene playing?` and `cutscene time` (seconds in) read the reel.

Scripts get `play_cutscene`, `skip_cutscene`, `shake_camera`,
`set_time_scale`, `hitstop`, `set_letterbox`, `fade_screen`,
`cutscene_name`, `cutscene_time`, and hear both events through `event`.

Volume keys borrow weights: whatever they touch is restored when the reel
ends, ends early, or is cut. Letterbox, fade and trauma are independent
presentation state and stay as left. A reel never moves the sun or weather
tracks; drive those from the time-of-day director beside it.
