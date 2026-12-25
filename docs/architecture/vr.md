# VR

Playing a 3D game on a headset through OpenXR. Desktop only, and off unless the
player is built with the `xr` feature.

## Running a game on a headset

```bash
just vr <built game folder>
```

That builds the runtime with `--features xr` and starts it with
`--play <folder> --xr`. `BLOCKLOOM_XR=1` asks the same way. The OpenXR runtime
(SteamVR, WiVRn, Monado) must be running with the headset connected first. The
loader finds it through its active runtime file, or `XR_RUNTIME_JSON`.

With no headset, a 2D game or a player without the feature, the game runs flat
and says why once.

## How it draws

`blockloom-runtime/src/xr.rs` holds what every build has: the `Headset` resource,
the reasons for running flat, the comfort settings and `PlayerSpace` (where the
player's space stands, their head and both hands in it). `xr/eyes.rs` (the
cameras) and `xr/hands.rs` (the controllers) are the OpenXR side, on the crates
vendored in `third-party/bevy_oxr`.

- **The world camera is the player's head.** Everything in the runtime looks for
  one `WorldCamera`, so there is still one. After the game has placed it,
  `put_on` stands the player's space there and moves the camera to the head.
  `take_off` gives the game its own pose back before the next frame, so camera
  smoothing never sees the head. So gameplay (`Update` and the fixed step) reads
  the game's pose, and drawing (after `PostUpdate` propagates) reads the head.
- **The space is always level.** It takes the camera's place and yaw and drops
  its pitch and roll. `turn VR player` and `recenter VR player` move it from
  there (`Rig.moved`).
- **The eyes sit where the headset says**, so the distance between them (IPD) is
  the player's own, set on the headset. A metre is a metre: the space is never
  scaled, whatever the game does to its camera.
- **The eyes copy the camera's look.** `copy::<C>` in `Last` keeps one component
  the same on both eyes. A new effect that puts a component on the world camera
  needs a line there, or the eyes won't show it.
- **`comfort` changes the blended environment**, so it covers the eyes and the
  window: no motion blur, depth of field, vignette, chromatic aberration, grain,
  screen-space reflections or ambient occlusion. Temporal anti-aliasing, DLSS,
  ray tracing and planar water reflections are off too.
- **The headset sets the pace.** The window's vsync is off and it keeps drawing
  without focus. The simulation stays on its fixed step.

OpenXR makes the Vulkan device, so the extensions `display.rs` and `embed.rs`
ask for are missing under VR. The window stays SDR for that reason.

## Controllers

`xr/hands.rs` makes the two controllers one ordinary Bevy gamepad
(`as_gamepad`), so input actions, gamepad blocks, rumble and D-pad menus work
with nothing new in the game:

| Controller | Gamepad |
| --- | --- |
| A, B (right) | south, east |
| X, Y (left) | west, north |
| Triggers | `lefttrigger2`, `righttrigger2` |
| Grips | `lefttrigger`, `righttrigger` |
| Sticks and their clicks | sticks, `leftthumb`, `rightthumb` |
| Menu (left, right) | `start`, `select` |

`PROFILES` names each control on Quest Touch, Index, Windows Mixed Reality and
Vive controllers, and the two every other one has. A path a runtime doesn't know
loses that whole profile, so add one only from the OpenXR specification.

Blocks and scripts read poses through verbs (`vr_on`, `vr_tracked`,
`vr_position`, `vr_direction`), published as `Sensors.vr`. A flat game answers 0
and false rather than an error, so one project plays both ways.

## Screens in the world

A screen says where it is drawn in its layer's `space` (see Screens in the world
in `docs/architecture/interface.md`): anywhere in the world, on an actor, on the
head or on a hand. Everything flat goes on one more panel, which follows the
head loosely (`panels::FLAT`, `flat_space`).

The hand that last pulled its trigger points. While its ray is on something
clickable a beam shows, and pulling the trigger clicks it. That pull belongs to
the interface until it lets go (`Aimed.claimed`), so the gamepad's trigger stays
up and nothing fires; its stick scrolls the list it points at. Off the interface, a pull also clicks the actor pointed at.

## Holding things

A `Grabbable` component (`blockloom-core/src/grab.rs`, 3D only) lets a hand
pick the actor up. It says whether it can be held now, how it follows the hand
(`Physics`: pulled by its velocity, so it still collides and a wall stops it;
`Exact`: made kinematic while held and moved to the hand), how close the hand
must come to its surface (`reach`), whether it snaps to a grip point and turn
(tools, handles: at 0 its -Z points out of the front of the fist, as OpenXR's
grip pose does) and how much of the hand's speed a throw keeps.

The hands are players' input, so holding runs where the simulation runs:
`blockloom-runtime/src/grab.rs` is a `SimStep::ApplyEffects` system on the
authority, after forces. It reads each hand from `Sensors.vr`, which the
client sends like any other input: position, grip rotation, and how far the
grip and trigger are squeezed. A grip past 0.7 closes the hand and below 0.35
opens it. Closing picks up the nearest enabled grabbable within its reach,
measured to its colliders (or its look's box with none); the other hand drops
it first if it held it. Opening throws it with the hand's velocity over the
last 0.1 s, fitted by least squares (`HandPath`), and the hand's spin, which
also swings the body's centre around the wrist (`throw_velocity`). Losing
tracking, a disabled or detached component, or a deleted actor drops it
without a throw. A held child of another actor is placed in its parent's
frame.

`HeldNow` says what each hand holds and where it sits in the grip. The
server sends it in `ServerTick.held` when it changes. A headset's drawing
world draws a held actor in the hand from the hand's newest pose
(`xr/held.rs`), so it never trails by the tick and the server's
interpolation; where the simulation's body is held back by more than 5 cm
(against a wall), the drawing slides to the body, wholly at 25 cm.

Games hear `when I'm [grabbed / let go] in VR` (`Event::Grab`, scripts'
`EVENT_GRAB`, subject `grabbed`/`let go`, detail the hand) and read `actor in
VR [hand]` and `is [actor] held in VR?` (`grab::held`, `grab::holder`, kept
per thread on the authority). `make VR [hand] grab [actor]` puts one in a hand
from anywhere; `make VR [hand] let go` drops it, and that hand picks nothing
up until its grip opens. What a held thing does (fire, swing, open) is the
game's: the hand's trigger still reaches it as `righttrigger2`.

## Checking it without a headset

`BLOCKLOOM_XR_SHOT=<folder>` saves what each eye and the window saw after 240
frames, prints the camera poses and quits. Monado's simulated headset needs no
display:

```bash
XR_RUNTIME_JSON=<monado>/openxr_monado-dev.json XRT_COMPOSITOR_NULL=1 \
SIMULATED_ENABLE=1 BLOCKLOOM_XR_SHOT=/tmp/eyes just vr <built game folder>
```

## Not there yet

- Typing: a text input takes a real keyboard only.
- Flashes, fades and speech bubbles are flat, so they are on the flat panel
  rather than over the whole view or over their actor.
- Hand tracking. Two hands on one held actor (the second takes it).
- Only the local player's hands: a LAN guest in VR sends none yet.
- The editor's Play doesn't use the headset.
- The window draws the scene a third time instead of showing one eye.
- Shadow cascades are drawn for each eye, and the software occlusion buffer only
  helps the window.
- Standalone headsets (Quest without a PC) and browsers.
