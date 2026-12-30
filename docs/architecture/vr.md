# VR

Playing a 3D game on a headset: through OpenXR in the Windows, Linux and Android
players, and through WebXR in the web player. It is the runtime's `xr` feature, on
by default, and does nothing until a game asks for a headset. `build.rs` turns
that into `cfg(headset)` for all four and `cfg(openxr)` for the first three.

## Running a game on a headset

```bash
just vr <built game folder>
```

That starts the player with `--play <folder> --xr`. `BLOCKLOOM_XR=1` asks the
same way. The OpenXR runtime (SteamVR, WiVRn, Monado) must be running with the
headset connected first. The loader finds it through its active runtime file, or
`XR_RUNTIME_JSON`. The Windows player has the loader built in; Linux takes the
system's (`libopenxr-loader1` or `openxr`).

With no headset, a 2D game or a player without the feature, the game runs flat
and says why once.

**From the editor**, Play on the headset (`editor.run_in_vr`, or `run-project
headset=true`) plays the open project with nothing built first. OpenXR makes the
graphics device, so a world that is already running can't move to a headset:
`RuntimeHandle::spawn` starts a child with `--xr` in its own window, which
mirrors what the player sees, and Stop drops it and brings the editor's own world
back. The child says how it went (`RuntimeMessage::Headset`, `xr::Answer`), which
the state's `headset` and the Game view show. Status, the run log, pause and step
are the ordinary editor link.

**In a browser**, a 3D game's web page has a Play in VR button when the browser
has a headset, such as the one in a Quest: on the cover, and in the corner of the
running game. Nothing is built differently. Players go in and out of VR as they
like, and the game carries on flat in the page. A page that isn't on HTTPS or
localhost never sees a headset, and a site that shows games in an iframe has to
give it `allow="xr-spatial-tracking"`.

**On the headset itself**, with no PC, a Quest or another standalone headset runs
an ARM64 Android build with **VR headset** on in Project settings, Android
(`AndroidSettings.headset`, `set-android-settings headset=true`). It opens in VR.
The build adds what such a headset asks for: its manifest rows
(`QUEST_NEEDS` in `blockloom-core/src/android.rs`; the store wants API level 34
for these) and Khronos's OpenXR loader, downloaded once from Maven Central and
checked against its SHA-256. The game waits while the headset shows its own menu
or is off the player's head, since its window never has focus, and draws nothing
on that window. Android players with multiplayer enabled can also join games. Standalone headset
APKs use the Quest manifest. [Android XR bundles](../android-play.md#android-xr)
use Google's OpenXR feature and require controllers. Turn off VR headset
for a phone or tablet Play bundle.

Standalone Android draws each eye separately and prepares mesh instances on
the CPU. It runs simulation and rendering in sequence. These precautions follow
a Vulkan GPU hang on Quest 3. The driver log did not identify a single cause.
Start with Low quality and dynamic resolution. In that combination the working
resolution is capped at 70% per axis within the project's minimum and maximum.
The OpenXR output stays at the headset's requested size.
Android handles session changes in the same frame that polls them. The
activity can sleep after `STOPPING`, so deferring `xrEndSession` by even
one frame can leave the old session open until the next wake.

For an unworn check, look in logcat for `OpenXR session FOCUSED` and
`GPU completed stereo frame`. The last marker is at frame 1200. Check for
session stops, stale frames and GPU faults too. A window recording can be black
even while the eyes draw.

Capture a short run from before launch with `adb logcat -b all -v threadtime`.
Pipe the log to `python3 scripts/quest_frames.py` or pass a saved log as its
argument. It separates startup from later samples for each focus interval,
groups by actual Hz and ignores other apps' compositor counters. It lists
frame submission failures and cursor errors for the focused player. If
the headset logs session calls, it times `READY` to `xrBeginSession`
and `STOPPING` to `xrEndSession`. GPU faults cover the whole capture.

Use `--check` to reject a startup-only log or repeated stalls. After the
first three seconds of focus, two consecutive samples below 40% of the
display rate or above 55% stale frames trigger this check. It's a way to
flag severe slowdowns. A passing log cannot confirm a smooth image.

## Graphics modes and frame timing

In Project settings, Performance, choose **VR graphics mode** and leave
**VR refresh rate (Hz)** at 0 to use the mode's target. An explicit whole
number overrides the target. A new VR Starter uses Balanced. Point the
right hand at the left wrist to change modes while playing. The wrist shows
the active display rate and the game's measured FPS separately.

| Mode | Target | Android working scale per axis | Compositor sharpening |
| --- | --- | --- | --- |
| Default | Headset choice | Project settings, with the Low cap above | Off |
| Battery | 72 Hz | Up to 55% | Off |
| Clarity | 72 Hz | Up to 70% | Quality |
| Balanced | 90 Hz | Up to 60% | Normal |
| Performance | 120 Hz | Up to 50% | Normal |

The four named modes enable dynamic resolution and automatic quality drops
in VR. On standalone Android they use Low and respect the project's scale
range. The scale is relative to each eye target. Changing modes restores the
project's limits before applying the new ones. Flat play keeps its own settings.

`xr/display.rs` uses `XR_FB_display_refresh_rate` to enumerate rates on each
new OpenXR session. Requests use the highest advertised rate at or below the
target, allowing for fractional rates. A headset can decline. Zero in Default
releases a previous request. On WebXR the page serializes requests through
`updateTargetFrameRate` where available and remembers the starting rate.
The actual frame period sets the rendering budget. 120 Hz gives the game
8.33 ms per frame before reserving compositor time. It does not guarantee
120 rendered frames per second.

The Android player identifies its main thread via `XR_KHR_android_thread_settings`.
With `XR_EXT_performance_settings`, Battery requests sustained low CPU and
GPU levels. Other named modes request sustained high. Thermal warnings lower
the hints and limit the requested rate to 72 Hz.

On Android, the game measures one second of frames before requesting a
higher startup rate. Targets above 90 Hz start at a supported rate up to 90 Hz
when available. Two consecutive one-second samples must reach 98% of this
rate. Each available CPU and GPU timer must fit within 95% of the faster
frame budget. This check repeats on focus, mode changes and thermal recovery.
The menu can show 90 Hz in Performance mode if the scene needs more time.

OpenXR players step down one rate after a full second below half speed
above 90 Hz. At lower rates two full seconds below half speed count after
two settling samples, so waking the headset can finish first. Less severe
misses below 97% get two samples to settle, then four seconds at minimum resolution
or six seconds with room to scale. The ceiling lasts until the next mode or
target change. Losing focus resets the measurement window.

The **VR** performance reporter and the profiler's `xr/` rows expose local
readings. FPS counts renderable game frames over real time. The active and
maximum rates come from the session. CPU time, GPU time and cumulative
compositor drops use supported `XR_META_performance_metrics` counters once
per second. Missing readings are zero. For device checks compare the
`OpenXR display` logs with the compositor's `VrApi` FPS and stale counts.

`xr/meta.rs` requests optional Quest extensions. It adds sharpening to the
stereo projection layer with `XR_FB_composition_layer_settings`, offers
Touch Plus and Touch Pro bindings, and reads the hand aim ray alongside
the joints when `XR_FB_hand_tracking_aim` returns a valid pose. Other
headsets keep ordinary bindings and joint-based pointing.

## How it draws

`blockloom-runtime/src/xr.rs` holds what every build has: the `Headset` resource,
the reasons for running flat, the comfort settings and `PlayerSpace` (where the
player's space stands, their head and both hands in it). `xr/eyes.rs` (the
cameras) and `xr/hands.rs` (the controllers) follow whatever headset there is, on
the types of `bevy_mod_xr`. `xr/native.rs` and `xr/controls.rs` feed them from
OpenXR, on the crates vendored in `third-party/bevy_oxr`, and `xr/web.rs` from a
browser (see The browser's side).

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
- **A VR player's head is the camera.** Standing as an actor (below), the camera
  rig rests (`drive_camera`) and there is no game pose to give back.
- **The eyes copy the camera's look.** `copy::<C>` in `Last` keeps one component
  the same on both eyes. A new effect that puts a component on the world camera
  needs a line there, or the eyes won't show it.
- **`comfort` changes the blended environment**, so it covers the eyes and the
  window: no motion blur, depth of field, vignette, chromatic aberration, grain,
  screen-space reflections or ambient occlusion. Temporal anti-aliasing, DLSS,
  ray tracing and planar water reflections are off too.
- **The desktop window shows the left eye** (`xr/mirror.rs`). While the headset draws,
  the world camera is switched off (`is_active`) and a 2D camera copies that
  eye's finished picture to the window, cut to its shape, so the scene is drawn
  twice and not three times. The world camera keeps its place: read it from
  there, and count what is drawn from the camera marked `Mirrored`.
- **The sun's shadows are drawn once** (`xr/sun.rs`). The left eye's cascades
  are fitted around what both eyes see, and the right eye reads them
  (`SharedSunShadows`). The clouds' shadow on the ground goes the same way.
- **Both eyes in one pass** (`xr/pair.rs`), where the GPU can draw two layers at
  once. See below.
- **What neither eye can see is skipped.** `culling::cull_views` looks past each
  eye's own depth buffer, and `cull_casters` trims the sun's shadow maps to what
  the two see together (`BothSee`).
- **What a lens can't show is never drawn** (`xr/edges.rs`). The headset says
  which part of each picture its lens hides (`XR_KHR_visibility_mask`), and
  that goes into the depth first, nearest of all, so nothing drawn after it
  shades there.
- **The rest of the edges are the game's choice**: `quality.vr_edges`, in Project
  settings under Performance, or the block that sets rendering. `Softer` and
  `Softest` draw every pixel only near the middle (35 and 25 degrees). Past that,
  every other block of 2x2 pixels is left out the same way and colored from the
  ones around it before the post effects. wgpu has no variable rate shading,
  which would be the GPU's own way.
- **Resolution scaling reaches the eyes too** (`quality::scale_views`). With a
  headset on, dynamic scaling aims for 85% of the time the headset gives each
  picture (`Headset.frame_ms`), or the project's frame budget if that is less.
  The VR starter has it on.
- **The headset sets the pace.** The window's vsync is off and it keeps drawing
  without focus. The simulation stays on its fixed step.

OpenXR makes the Vulkan device, so the extensions `display.rs` and `embed.rs`
ask for are missing under VR. The window stays SDR for that reason.

### One pass for both eyes

Opaque meshes are most of a scene, and both eyes see nearly the same ones. So
while `pair` finds that the GPU and the settings allow it, the left eye's depth
prepass and opaque pass draw both eyes with Vulkan's multiview (D3D12's view
instancing), and the right eye's skip the meshes.

- **The eyes are still two cameras.** Their main and depth textures are two
  layers of one texture (`StereoEye` on both cameras asks for that), and each
  camera has a view of its own layer. So skies, fog, water, transparent meshes and
  post effects draw for one eye at a time, and need to know nothing.
- **Shaders need to know nothing either.** A pipeline for both eyes has the
  `MULTIVIEW` shader def. Once a shader's imports are in, `per_eye` in
  `patches/bevy-render` turns `view` and `lights` into one per eye and has every
  use read the eye being drawn. That covers a game's own shaders and plugins'.
- **The left eye keeps what either sees.** Its frustum goes round both
  (`BothSee`), for the CPU's culling and the GPU's. Each eye still has its own
  light clusters.
- **Two passes** are used on standalone Android, in browsers and on GPUs
  without multiview. MSAA without `MULTISAMPLE_ARRAY` (D3D12) and certain
  prepasses (normals, motion vectors, deferred, GPU occlusion) also need them.
  `BLOCKLOOM_XR_TWO_PASSES=1` asks for them, to compare.
- **Look out for whole textures.** A layer's view is fine anywhere, but copying
  the eye's main or depth *texture* has to say which layer (`StereoEye::layer`).

`one_pass_draws_what_two_do` compares the pictures, and the tests in `xr/edges.rs`
do the same for what is left out (`cargo test -p blockloom-runtime xr:: --
--ignored --test-threads=1`, on a GPU or lavapipe). `xr/pictures.rs` is the scene
they draw.

## The browser's side

Bevy has no WebXR, so the page runs the session: `blockloom-core/src/web_build/xr.js`,
the `blockloomXr` object every web page carries.

- **It hands over one array a frame** (`frame`): the size of an eye, the floor,
  and both eyes' and hands' poses and buttons. `xr/frame.rs` reads the same
  numbers in the same order, so change both together.
- **The headset comes and goes.** `Headset` and `PlayerSpace` are there only while
  the page has a session (`wear`), so check for them each frame, and give a system
  that needs them `run_if(resource_exists::<PlayerSpace>)`. The desktop players
  have both from start to end.
- **Entering from the cover.** Before the game runs, the page reads the local
  player's real room setting from the pack and checks which sessions are available.
  The click requests a session immediately. Later entries use the running game's
  setting. Check the choice with `node --test scripts/test-web-xr.mjs`.
- **It paces the game.** A page's own frames stop while a headset shows it, so
  `requestAnimationFrame` answers from the session's frames until it ends. A
  simulated headset (IWER, the Immersive Web Emulator) paces itself on the
  window's frames, and keeps those.
- **Each eye is drawn on a canvas of its own** and copied to the headset with
  WebGL. WebXR can take WebGPU's pictures directly (`XRGPUBinding`), but no
  browser has that on without a flag yet. When they do, `show` in `xr.js` and
  `draw_on` in `xr/web.rs` are what it replaces.

The browser keeps the controllers' menu button for itself, so `start` and
`select` are never pressed there: give a game another way to its menu.

## Controllers

Grip and aim entities require a transform from spawn. WebXR writes each pose
directly, and native controller meshes need a parent transform before the
OpenXR session attaches its action spaces.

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

`PROFILES` in `xr/controls.rs` names each control on Quest Touch, Index, Windows Mixed Reality and
Vive controllers, and the two every other one has. A path a runtime doesn't know
loses that whole profile, so add one only from the OpenXR specification.

### Bare hands

A headset that sees hands (`XR_EXT_hand_tracking`, or a browser's
`hand-tracking`) plays with no controllers. `native` and `web` read where each
joint is into `Bare`, and `xr/bare.rs` turns that into the same grip, aim, trigger
and grip strength a controller has, so grabbing, throwing, two-handed holds and
menus need nothing of their own:

- **Grip:** a fist, from how far the last three fingers bend.
- **Trigger:** the thumb and index finger pinching. In a fist it is the index
  finger bending again after it was out, so closing the hand on a tool doesn't
  fire it.
- **Aim:** the browser's own ray, or a line from the shoulder through the
  knuckles, which a pinch doesn't move.

There are no sticks or buttons. A game for bare hands moves its players some
other way: `aim VR teleport` and `make the aimed VR teleport`, climbing, or their
own steps. Whichever hand picks a controller up is that controller again.

`how far VR _ bends its _` reads each finger from 0 to 1 and works around a
controller too (its trigger and grip), so one glove does for both. `is VR _
without a controller?` tells a game which it is. The hand is drawn as plain
joints and bones until a `VrWorn` dresses it.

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
up and nothing fires; its stick scrolls the list it points at. Off the
interface, a pull also clicks the actor pointed at. A wall in front of a screen
stops the click (`panels::Walls`), unless the screen shows on top.

While a text input has the keyboard, `xr/keyboard.rs` puts one under the
player's eyes to point at with either hand. It sends `KeyboardInput` like real
keys, so the input's own rules hold, with no key code, so nothing the game binds
to a key fires.

## Fades and flashes

What covers the window flat covers the whole view on a headset: the screen cover
and flash (`ScreenFx::washes`), a cutscene's fade (`CinePlayer::wash`), a scene
transition (`SceneVeil::cover`) and the head in a wall. `xr/veil.rs` lays them
over each other in one colour. Wipes, irises and circles become fades there, and
a cutscene's bars aren't drawn. A new wash needs a line in `draw_veil`.

## Standing as an actor

A `VrPlayer` component (`blockloom-core/src/vr_player.rs`, 3D only) plays its
actor from the headset. It maps the player's room onto the actor and moves them
through the game by nothing at all: how players get around is the game's. The
actor is an ordinary one, so the same player can be played flat, and a flat run
ignores the component. Without one, or while it is detached or off, the player
sits at the game's camera as How it draws says, which is right for a cockpit.

The component says whether they stand on their own floor or play seated at an
eye height, and how much of the view the vignette takes while the game moves
them. The body can be a CharacterController (the usual one), a physics body or
an actor with neither.

**Their own steps are theirs, everything else is the simulation's.** Each frame
the client adds up how far the head moved over the room's floor
(`PlayerSpace.walked`, turned into the world) and sends the sum with the head's
height (`Sensors.vr`). On the authority, `vr_player::follow` moves the body to
under the head, through its controller if it has one. What a wall refuses is
kept as `Room.lag`, so leaning over a table or through a wall never pushes the
world around: the body waits, and catches up when the head comes back.

`vr_player::stand` then says where the tick left them (`VrStand`): `origin` is
the body plus the lag less `walked`, at its floor. It only moves when the game
moves the actor, by whatever means. The client stands the head at `origin +
walked`, with its own newest `walked`, so a real step or lean shows with no
delay whatever the simulation is doing. The space turns about the head, so a
turn never shifts it either.

`VrTrack` plays the ticks back about one late on a clock of its own. They come
from the server's thread at the fixed rate, and at 90 Hz drawing each as it
arrives moves the whole world by nothing one frame and two ticks the next. A
jump (`VrStand.jumps`) or a new start (`epoch`) isn't blended. The actor is
drawn on the same clock (`stand::wear`), and the motor's local prediction rests.

**The simulation reads the hands where it has the player.** The client's poses
are a few ticks behind it. `vr_player::rebase` shifts them to the newest
`origin` before any block runs, so a game that pulls the player along by a hand
sees the hand it just moved, and doesn't shake or overshoot.

- **Height.** The session's space is seated (LOCAL); the floor is read from the
  headset's STAGE space as a height in it, so a menu can switch between sitting
  and standing mid-game. A headset with no floor is guessed at the eye height.
  With a CharacterMotor the capsule follows the player's real height up to the
  controller's (`motor::set_stature`), and below 0.7 of the tallest they have
  been they are crouching to the motor.
- **What they hold** jumps along: `Sensors.vr.jumps` and `VrStand.jumps` count
  the times the space leapt, and `grab.rs` puts a held body in the hand instead
  of pulling it there.
- **Comfort.** `xr/veil.rs` draws one sphere round the head, over the world and
  under the panels: the vignette, for any movement the game makes, a blink after
  a jump, and black while the head is through scenery (`stand::walled`). It
  works by direction from the head, so both eyes see the ring in the same place.

`turn VR player` turns them, and `recenter VR player` sits a seated player at
the eye height again. `xr/stand.rs`, `xr/veil.rs` and `vr_player.rs` know nothing
of OpenXR: they need `PlayerSpace` filled in (head, hands, floor) before
`xr::Stood`.

## Getting around

Two ways, and a game can use both or neither.

**Its own.** Anything that moves an actor moves the player: `move controller`,
the motor's blocks, `go to`, `set velocity`. What the player does comes from
`_ of VR _` (where a hand is), `_ speed of VR _` (how fast they move it
themselves, without the game's own movement), `how far VR _ squeezes its _`,
the gamepad's sticks and buttons, and the physics queries. While a VR player has
no sticks component, the project's actions leave their CharacterMotor alone too
(`Drives`), so a flat player's Move, Jump and Crouch don't leak in and blocks can
steer it. `simulation/tests/vr_player.rs` makes three of these from blocks only:

- *Climbing*: when the grip closes with `overlap ball` finding something at the
  hand, keep the hand's place and switch the motor off. Every tick, move the
  controller by the kept place less the hand's. When the grip opens, switch the
  motor back on and push it by the hand's speed backwards.
- *Solid hands (Gorilla Tag)*: every tick, `cast ball` from where the hand was to
  where it is. A hit stops the hand there, a hair off the surface: move the
  controller by where it stopped less where it is, with the motor off, and keep
  the hand's speed. No hit after one: motor on, and push by the kept speed
  backwards.
- *A joystick*: steer the motor from the stick's axes.

The teleport is made of pieces as well: `aim VR teleport from _ up to _` shows
the curve, `does the aimed VR teleport land?` and `_ of the aimed VR teleport`
say where it comes down, and `make the aimed VR teleport` goes there. The client
draws the curve (`vr_player::aim`) and the authority aims again from the same
hand. It lands on ground within the controller's slope limit with room for the
body, and never past a wall the hand is through.

**The usual sticks.** A `VrSticks` component beside the `VrPlayer` ("VR stick
movement"): the left stick walks the actor's CharacterMotor towards the head or
the left hand, the right turns in snaps or smoothly, and pushing it forward aims
a teleport that letting go makes. Each is optional, and with walking off either
stick turns and teleports. The crouch action crouches a standing player by
lowering their view.

`set VR player's _ to _` changes any of either component for a comfort menu, and
`VR player's _` reads it. What the player chose is kept per run over any actor's
own settings, so it survives scenes and respawns.

## Hands of the game's own

Until a game dresses a hand, it is drawn as a plain controller. A `VrWorn`
component ("VR hand", `VrWornSpec` in `blockloom-core/src/grab.rs`) wears its
actor on one of the player's hands: a model, a glove, a claw. Position and
rotation are from the middle of the closed fist, with -Z out of its front. A hand
can wear any number of actors.

It is an ordinary actor in everything else. `grab/worn.rs` puts it on the hand
each tick on the authority, so everybody in the game sees it, a collider on it
touches things (with a dynamic body it is pulled there and stops at walls, as a
held actor is), and blocks play its animations or turn its parts. How far a grip
or trigger is squeezed is `VR squeeze`, so fingers that close are a few blocks:
the VR starter's gloves are the example. It is out of sight, with what hangs off
it, while the headset doesn't see that hand and in a game played flat.

`xr/held.rs` draws what a hand holds or wears from the hand's newest pose, and
brings along what hangs off it.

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
measured to its colliders (or its look's box with none). Opening throws it with the hand's velocity over the
last 0.1 s, fitted by least squares (`HandPath`), and the hand's spin, which
also swings the body's centre around the wrist (`throw_velocity`). Losing
tracking, a disabled or detached component, or a deleted actor drops it
without a throw. A held child of another actor is placed in its parent's
frame.

While a player holds an actor, it cannot push them or carry them as a platform.
After each grab step, `vr_player::held_pairs` matches held actors to the player
body for their seat. Controller sweeps, platform carry and Rapier contacts skip
that pair until release. Physics holds still collide with scenery and other players.

**Both hands on one actor** (`other_hand`). `Takes` moves it to the second hand
and is what a game gets without asking. `Steers` keeps it in the first and turns
it towards the second: a rifle, a bat, a broom. `Shares` carries it midway
between them: a box, a wheel. `between_hands` puts the two places they hold on the
line between the hands, which it can't always meet exactly, since hands move
apart and the actor doesn't stretch. When one lets go the other keeps it where it
is, and the last one throws it.

**From afar** (`far`, off at 0). A hand that touches nothing and closes while it
points at such an actor, with nothing solid between, calls it: it flies there,
collides on the way, and the hand has it once it arrives. Opening the grip lets
it fall. `make VR [hand] call [actor]` does the same for anything, to an open hand
as well, so a flick, a word or a button of the game's own can do the calling.

**What a hand would take** if it closed now is `actor VR [hand] can grab`, and
actors hear `when I'm [InReach / OutOfReach] in VR`. The engine shows nothing by
itself; a game glows, grows or rumbles there.

`HeldNow` says whose hands are on what, and where it sits in each grip. The
server sends it in `ServerTick.held` when it changes. A headset's drawing
world draws a held actor in the hand from the hand's newest pose
(`xr/held.rs`), so it never trails by the tick and the server's
interpolation; where the simulation's body is held back by more than 5 cm
(against a wall), the drawing slides to the body, wholly at 25 cm.

Games hear `when I'm [Grabbed / Released] in VR` (`Event::Grab`, scripts'
`EVENT_GRAB`, the phase's name as subject, the hand as detail), once for two
hands on one actor, and read `actor in
VR [hand]`, `is [actor] held in VR?` and `VR hand holding [actor]`
(`grab::held`, `grab::holder`, kept per thread on the authority). `make VR [hand] grab [actor]` puts one in a hand
from anywhere; `make VR [hand] let go` drops it, and that hand picks nothing
up until its grip opens. What a held thing does (fire, swing, open) is the
game's: the hand's trigger still reaches it as `righttrigger2`.

A model's own hands take the same grip: `put in my hand` and `hold onto` sit a
snapping Grabbable at its grip point and turn, with no headset. See the model
notes in [rendering](rendering.md).

## The real room

`VrPlayer.real_room` (setting `real room`) shows the player the room they are in
wherever the game would draw sky, so a scene with no floor of its own stands on
theirs. `xr/room.rs` starts the eyes' pictures see-through and leaves out the sky,
clouds and air (`copy_outdoors`); every finishing pass keeps a pixel's alpha.
Under them goes a layer of the headset's cameras on Meta's headsets
(`XR_FB_passthrough`), a blend on others that offer one, and in a browser an
`immersive-ar` session, which has to be asked for: the setting must be on when
the player puts the headset on. Where none of those works the sky stays, and
`does the VR player see their real room?` answers no. The window and other
players see the game as ever.

The optional [Meta room surfaces plugin](../../plugins/meta-room/README.md)
provides a local hit point and normal. A live pointer uses
`XR_META_environment_raycast` and a saved layout uses
`XR_META_spatial_entity_discovery`, `XR_FB_spatial_entity` and `XR_FB_scene`.
It requests access only after an explicit start in an opted-in Android game
with a visible room. Stopping, pausing or losing focus releases the live
raycaster and any open scene spaces. No room geometry goes into LAN poses.

## Other players

A LAN game can have up to 16 guests, each in a headset or at a desk
([multiplayer](../multiplayer-lan.md)). Everything above is per player: hands,
holding, sticks, comfort settings and where a player stands are kept by seat, 0
for the host. A block means the headset of the player whose actor it is on: the
`VrPlayer`, its motor or camera's player number, what a `VrWorn` is worn by, or
whoever holds it (`vr_player::seat_of`). On anything else it means the host's.

A guest's machine sends its head, hands, grips, fingers and sticks each tick
(`lan/headset.rs`, under 140 bytes, newest tick only). The host's simulation puts
them where it has that player (`rebase`), so a guest's hands do all that the
host's do, and tells everyone where each player stands and holds what. A guest's
own steps, leans and hands show at once. What the game moves them by (a stick, a
climb, a teleport) shows once the host has answered: motors in a headset aren't
predicted.

If a guest's [input expires](../multiplayer-lan.md#seats-and-input), the
host drops the stale headset. A grip already closed must open while tracked
before it can pick up again. Missing tracking does not count as opening.

`vr_seen.rs` draws the others: a plain head and two plain hands for each player
in a headset, less whatever `VrWorn` actors dress. `VrWorn.player` says whose head
or hand it is on. A player at a desk is their actor's look, as ever.

The `vr-co-op` template is the VR starter with this set up: copies of the player
for seats 1 to 3, each with a visor and gloves of its own colour.

## Checking it without a headset

`BLOCKLOOM_XR_SHOT=<folder>` saves what each eye and the window saw after 240
frames, prints the camera poses and quits. Monado's simulated headset needs no
display:

```bash
XR_RUNTIME_JSON=<monado>/openxr_monado-dev.json XRT_COMPOSITOR_NULL=1 \
SIMULATED_ENABLE=1 BLOCKLOOM_XR_SHOT=/tmp/eyes just vr <built game folder>
```

## Not there yet

- Speech bubbles are flat, so they are on the flat panel rather than over their
  actor. The keyboard has one layout (US letters and common signs).
- Physical occlusion, a full room mesh and persistent shared placements.
  The optional pointer only reports the current hit.
- Transparent meshes are drawn for each eye, and a browser draws every mesh
  twice: WebGPU has no multiview.
- Verification of LAN play on standalone headsets. Test with two players to
  check grabbing, walking, switching scenes and resuming after removing the headset.
