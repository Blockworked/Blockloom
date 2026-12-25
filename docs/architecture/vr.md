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
- Hand tracking, and grabbing things as a ready-made behavior.
- The editor's Play doesn't use the headset.
- The window draws the scene a third time instead of showing one eye.
- Shadow cascades are drawn for each eye, and the software occlusion buffer only
  helps the window.
- Standalone headsets (Quest without a PC) and browsers.
