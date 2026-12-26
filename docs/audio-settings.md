# Edit a scene's soundscape

In the desktop editor, press **Ctrl+,** and choose **Soundscape** under World.
Find a section by searching for a term such as **reverb**, **score BPM** or
**hearing cues**. **Sound** controls the project-wide volumes.

Switch sections to edit more than one rule at a time. **Apply** saves the
soundscape to the open scene as one undo step. **Cancel** discards the draft.
Start Play again to hear your changes.

Import recordings under `assets/` through **Assets**. Use ordinary files
and folders without links. Each sound field searches by path. Check the
full path under the chosen name when several files share a name. Use
**Tab** and **Shift+Tab** to move between settings. Press **Space** to open the file list, type to narrow
the results, then tab to a file and press **Enter**. **Esc** closes the
picker without changing the selected file.

## Playback and occlusion

- Enable **Strict emitters** to skip a positional request whose actor disappeared
  before playback. Existing projects keep the global fallback.
- Enable **Prefer audible weather** to let an audible layer replace a silent
  weather loop when no weather slots remain. A displaced loop starts over
  if it returns. Leave this off for loops that must stay in phase.
- Enable **Wall occlusion** to change how positional voices pass through static
  scenery. Gain per wall is the percentage that remains. Muffle per wall
  reduces high frequencies. The wall limit caps the number of layers. Corner
  muffle affects sounds that can travel around an opening.

## Room reverb and underwater

Choose the affected buses and a **Room preset** such as Hall or Cave.
New scenes send sound effects to the room. Master sends all buses.
Choosing no buses keeps the scene dry. If a **set reverb to** block
runs with no buses selected, its preset applies to sound effects.
Use the arrow keys to move between presets. Adjust **Wet mix**, size,
decay, damping or excursion to make a custom room. Switching presets
replaces these five values and keeps your bus selection.

For a recorded room, select a WAV under **Room impulse** and raise the
wet mix above 0.1%. Pick **Simulated room** to return to the preset and
its dials. Enable **Finish room echo** to let
eligible short sounds continue ringing after their recording ends. See
[Recorded echoes](audio-echo.md) for the limits. Attach Sound zone to an
actor to change the room locally.

**Underwater** reduces volume when the camera submerges. Choose the buses,
reduction percentage and fade time. Choose **Off** to leave those buses dry.

## Adaptive score

Choose **Add score** and pick a base stem and layer stem under `assets/`.
Use WAVs with matching frame counts, sample rates and channels. Enter the
tempo and beats per bar. The loop begins at the first frame, counted from
zero, and stops before the end frame. Set the end to zero to play to the
end of the file.

**Apply** checks both WAVs in the background whenever you add or change
a score. The files must match and the loop must span whole bars. If a
check fails, the editor keeps your draft open and saves nothing. Fix the
files or the loop and press **Apply** again. You can use **Check timing**
to preview the same check without saving. Unchanged scores do not need
to be checked when you edit other settings.

**Initial intensity** sets the starting level of the second stem.
Change it on a beat with the
[score intensity block](audio-score.md) in desktop Play.

## Weather loops and ducking

Choose **Add loop** and select a sound, weather reading and bus. For rain,
set **Silent at** to 0 and **Peak at** to 1. Reverse the readings to make
the loop fade out as the rain builds. Wind speed uses world units per second.

Choose **Add rule** in Ducking. Lower a bus when the game pauses or while a
selected sound plays. Enter a reduction percentage and attack and release
times in seconds. For dialogue, use **Sound playing**, choose the voice
recording, then lower **Music**.

## Hearing cues

Choose **Add cue** and select the file used by a positional one-shot.
Use one cue per file. Enter the player actor's ID or name to gate local
playback and show its caption. Set the radius in 2D pixels or 3D metres.
Zero uses the normal hearing distance. **Direct only** requires a clear
line. **Through openings** also checks an indirect route.

To alert other actors, enter their IDs or names separated by commas and
supply a listener message. Use a **When I receive** block on each listener.
See [Hearing](audio-hearing.md) for reach, priority and caption rules.
