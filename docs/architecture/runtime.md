# Runtime

The Game and scene views, simulation registration, per-frame cost, sound and cinematics. Split out of `CLAUDE.md`; the index there lists every page.

## Game view

`Backend::start_embedded` takes an `EmbeddedRuntime` host, and
`RuntimeHandle` then starts the world on a `blockloom-world` thread instead of
spawning a child - same messages, over channels. `bridge::attach` routes the
world's `send` into that channel. A panic in the world is caught and reported
as `Fatal`, ending the run rather than the editor; a native crash (a script
library, a GPU fault) still takes the editor down.

Bevy runs headless there: no winit, one update per frame the view presents
(`embed::paced` waits on `FrameExchange::presented`, which the view calls on
every swap and keeps asking for while a world runs; 50 ms at most, so a hidden
view still hears the editor), and synchronous pipeline compilation, since async compile tasks outliving the
device crash NVIDIA at exit. Cameras render at the view's real pixel size
(`FrameExchange::resize`, debounced by the view, since each size is a new
ring; a fixed resolution picked in the Game tab is sent as is at scale 1),
with `UiScale` and the 2D projection following the view's pixel density, into a ring of three Vulkan images
exported as dma-bufs (`embed.rs`, raw `ash` under wgpu). `FrameExchange` hands
slots between the world and the view: the world never draws into the one
being shown or waiting to be. The C++ `GameView` item imports the ring through
EGL. This is why Qt is forced onto its OpenGL renderer, and onto EGL on X11.

The ring's layout is negotiated. The view offers (`FrameExchange::accept`)
the tiled DRM format modifiers its EGL samples as a plain texture; the world
turns on `VK_EXT_image_drm_format_modifier` through Bevy's `raw_vulkan_init`,
allocates the ring in one of those, and has the cameras draw straight into it
(`aim_cameras` swaps the claimed slot in as their output attachment) - no copy
on either side. With no common modifier, or once the view `refuse`s one it
couldn't import, it falls back to a linear system-memory ring the frame is
copied into, which NVIDIA only samples as an external texture, so the view
copies it again through a small shader into a plain texture.

While waiting for the view, the Linux pacing loop polls the GPU once per
millisecond if a shared frame still needs its completion callback. Each
poll delivers completed frames without waiting for later submissions.
Once all callbacks have run, the loop sleeps until the viewer acknowledges
presentation or the original 50 ms deadline expires.

Status (positions, variables) and the run log reach QML through their own
`statusJson` and `logJson`, not the whole state snapshot - re-evaluating every
binding on each status or `say` stuttered the view. `AppState::push_log`
folds a line that repeats the last one into it (`count`, latest `time`), so a
`say` in a loop is one line, and `publish_log` sends the log at most every
`LOG_EVERY` (100 ms), leaving the rest for the next status. `RunLog.qml`
reconciles by line `id` rather than rebuilding its list.

GPUI's offscreen MJPEG path sends `PreviewInput::Resize` to the child
(editor/runtime protocol 41, rebuild the editor and runtime together).
`preview::aim_preview` replaces the render target on size changes. Both the
shared ring and the MJPEG target use `preview::Viewport` to fit the 2D
projection and UI scale. Pointer mapping and scene gizmos use the current
target's physical dimensions.

MJPEG schedules screenshots at least 66 ms apart. Only one request is
pending at a time. The runtime retires a missing response one second
past the next deadline and ignores completions from superseded requests.
The HTTP thread wakes on publication and takes the latest image with
its frozen UI layout. A slow write holds no lock and at most one wake
is queued. Identical pixels with a changed layout still go through.

Input is `PreviewInput`, as it is for the MJPEG preview: keys, buttons,
position, text, scroll, touch, plus `focus` (which, once sent, decides whether
the game is focused, and releases held keys and fingers when lost) and
`mouse_delta`. Keys travel by physical position: the view turns Qt's
`nativeScanCode` into a `KeyCode` name through `blockloom_protocol::keys`,
falling back to Qt's key name where there is no scan code (macOS), F1-F24
included. Blocks ask for a key by its sensor name (`f13`, `space`, ...); the
Copilot key, which arrives as Shift+Super+F23, also answers to `copilot`.
Scroll and
touch become Bevy's own `MouseWheel`/`TouchInput` messages in
`preview::drain_preview_inputs`. A windowless
world answers `lock mouse` with `RuntimeMessage::PointerLock`; the view then
locks the pointer while it has the keyboard - Wayland pointer constraints and
relative pointer (the generated glue is vendored in `blockloom-qt/src/wayland/`),
cursor warping on X11 - and forwards raw motion. Escape always releases it and
a click takes it back. While a headset drives the view, pointer lock stays
off so the mirror window leaves the desktop cursor free. The player releases
a grab once, avoiding repeated unsupported cursor requests on Android.

HDR frames can't go through the 8-bit ring or Qt's 8-bit window. On Wayland
the view makes a subsurface *under* its window (`makePlane` in
`game_view.cpp`, input passing straight through, sized by `wp_viewporter`)
and offers it through `FrameExchange::offer_hdr_surface`; the world makes a
swapchain on it (`embed::HdrPlane`), which is what `DisplayOffers` then
reports. While the frame resolves HDR, the cameras' view takes the
swapchain's format and `aim_plane` points them at its texture instead of a
ring slot, and `hdr_live` tells the view to draw a zero-alpha texture Qt
thinks is opaque, which shows through to the plane while overlays still
draw on top. That is why the window has an alpha buffer on Wayland.
`BLOCKLOOM_HDR_VIEW=0` turns the plane off.

A project runtime (engine plugins linked in) is a child, but on Linux it
still draws into the Game view: the editor passes it one end of a socket pair
as `--frames-fd`, and `embed::remote` (`embed_remote.rs`) carries its
exchange's ring calls (install, claim, finished, clear, shm) to the editor's
`FrameExchange`, the ring's dma-bufs crossing as `SCM_RIGHTS` descriptors,
while the view's size, modifier offer and presents go back. Input stays on
stdin. `RuntimeHandle::in_view` says which runtime shows there, and
`runtime_embedded` follows it, so a host that can't serve frames falls back
to the preview stream. The ignored `a_child_world_draws_into_the_view_about_as_fast`
times key press to frame both ways (build `blockloom-runtime` first).

On Linux a project with a `Script` on any actor runs as a child by default
(`commands::isolate_runtime`): a script is native code loaded into the world,
and a child costs nothing there because it still draws into the view. The
child is the ordinary runtime, not a project runtime, so nothing has to be
built first. `BLOCKLOOM_RUNTIME=embedded` asks for the in-process world
anyway.

`BLOCKLOOM_RUNTIME=process` forces the child process and MJPEG preview on
Linux and Windows too. macOS has no embedded world yet.

## Scene view

While nothing runs, the Game view is a scene view over the same world:
loaded, never started, and seen through an editor camera instead of the
game's. A run ends the same way whether the Stop button or a `stop all`
ended it (`world::end_run`): the world is rebuilt from the document, so the
scene view never keeps where the run left things. `commands::open_world` brings a world up for it when the tab is shown
(embedded, or with the preview on), so editing never waits for Play.
`blockloom-runtime/src/edit.rs` is all of it: `SceneEditor` holds the camera
(a flying one in 3D, pan and zoom in 2D), the selection and any drag.

Input is the same forwarded `PreviewInput` a game reads, but `edit::interact`
takes it in order ahead of the game's systems, so a press and its release in
one frame still make a click. A click picks the actor under the pointer
(nearest along the ray in 3D, topmost in 2D) and reports `Picked`; a drag on
it or on the gizmo's handles moves the entity's pose live, and the release
reports `Placed`. `commands::place_from_view` writes that into the document
as one undo step, which reloads the world like any other edit. A child placed
in its parent's frame reports its new `offset` too, since that, not `Place`,
is what the world builds it from, and such children follow a dragged parent
live.

An edit reaches an idle world as `EditorMessage::Patch` (`PROTOCOL_VERSION`
39): the `Change`s committed since the world's last copy (`Tracker::
take_runtime`; a run, a new world or a header change sends `Load` instead).
The world applies it to its copy, and when only open-scene actors changed
and none of them reaches past itself (`world::respawnable`: no parent or
children, camera, controller, constraint, terrain, water, room, parallax,
probe, tilemap or mesh collider) `world::respawn_actors` replaces just those
entities and rebakes the navmesh; anything else loads the patched copy, a
full rebuild.

The tool, snapping and steps are `blockloom_protocol::SceneView`, an editor
preference kept in QML `Settings` and re-sent to every world that comes up,
as is the selection (`EditorMessage::Select`). `Place` has a uniform
`scale` (the size blocks read and write) and a per-axis `stretch` in the
actor's own frame; the scale tool's axis handles move the stretch and its
centre handle the size. Handles are gizmo lines in their own `HandleGizmos`
group, drawn over the world. In 3D the editor holds the view's pointer lock
while the right button is down, so looking around reads raw motion.

The selected actor also shows its invisible parts: collider shapes (green,
triggers blue), the character controller's capsule, joint anchors, reach and
hinge or slider axes, a light's range, cone or panel, and a carried camera's
frustum. Other actors show only their lights and cameras, faintly.
`scene_gizmos::actor_lines` builds them from the document as plain line
lists, so they are tested headless; Rapier's own debug view stays a
separate toggle.

## Simulation and presentation registration

`blockloom-runtime/src/simulation.rs` is the half of `add_world` that a server
could register alone: `add_simulation` inserts the engine, `Dimension`,
`PendingEffects`, the nav mesh, both Rapier pipelines (in the fixed schedule,
with the collision hooks), motors, controllers, constraints and the whole
fixed-step simulation chain, plus `FixedPostUpdate`'s parenting, pose recording
and contact tracking. In both dimensions the authority resolves live doorway
links and joint frames before Rapier sync. It prepares dynamic contacts across
openings after sync, then moves bodies across after writeback. Followers
reset the previous pose on a room jump before interpolation. The drawing
world resolves 3D room links from interpolated transforms before driving
the camera. Both [doorway views](rendering.md#doorway-views) and split
meshes use those links, including when the server runs on a web worker.
See [doorway physics](physics.md#doorways-between-turned-rooms-study-027).
The physics debug renderer stays with presentation. Each fixed-step simulation
system sits in a `SimStep` set and the sets are chained in the order the old
single chain ran. The systems that used to sit inside that chain but present
something (interface bindings and effects, exposure, HDR, lights, ray tracing,
fx, sound, input effects) are registered by `add_world` in lib.rs and order
themselves `.after`/`.before` the steps they used to sit between, so the order
is unchanged. A new simulation system is a `SimStep` member; a new
presentation system that reads an effect goes between two steps in lib.rs.

The physics pipelines decide whether to step at the head of the fixed tick.
When `stop all` ends an active tick, explicit `set velocity` effects before
the first stop reach their bodies in queue order before the run ends. The
already enabled physics step uses those velocities. Other effects keep their
normal schedule and stop gates. The editor still rebuilds its scene view,
and the built player still receives its exit request on that tick.

`world/` is split by job: `run` (the editor link, Play and Stop, saves,
pause), `rebuild`, `scripts`, `sensors`, `ui_input`, `geometry`, `vm`,
`effects`, `lifetimes`, `status` and `helpers`, each re-exported from
`world/mod.rs` so `crate::world::name` paths don't change.

`catchup.rs` caps fixed-step catch-up by the measured step cost: after a
hitch a frame runs as many steps as fit in `FRAME_BUDGET` (100 ms), never
more than Bevy's 250 ms. A cheap sim keeps 250 ms; an expensive one turns a
hitch into slow motion instead of a spiral. A test stepping time by hand is
left alone.

Spawning is split the same way. `dim2::spawn_actor`/`dim3::spawn_actor` are
the simulation half: the entity, its pose and its body, decided from the
document alone (`has_look` says whether the actor draws at all), plus a
`world::PendingLook` holding the actor as it spawned. `realize_looks` in each
dimension is the drawing half: it turns that marker into a sprite, map, shaded
quad, mesh, LOD, model and surface, then removes it. Presentation runs it in
`Update` right after the rebuild, and twice in the fixed step, after
`SimStep::Lifetimes` (clones and new actors) and after `SimStep::ApplyEffects`
(a Look or Material attached or detached mid-run, which clear what was drawn and
mark the actor again; `PendingLook::surface` redraws only a 3D surface). The
asset stores therefore sit only in presentation: `rebuild_world` and
`apply_lifetimes` take none, colour tweens and 2D frame drawing take theirs as
`Option`, and the drawing caches a rebuild clears are optional too.

A replay must land on the same tick whatever the frames did, which the corpus
checks. Two rules keep it so. The run clock is `Time<Fixed>`: `begin_run` and
every `set_paused` caller pass the fixed clock's elapsed time, so a `wait` wakes
on the same tick. And the simulation runs Bevy's `mark_dirty_trees` in
`FixedPostUpdate` before Rapier's transform propagation, which otherwise skips
every tree Bevy hasn't marked since the last frame: a kinematic parent (any
actor with collider children) moved twice in one frame would sync last frame's
pose. Only the active dimension advances pose history after Rapier's
writeback. Both recorders visit every pose, so running both in one step
would erase the previous sample needed for interpolation.

`rebuild_world` itself is registered by `add_simulation`, in `Update` under
`world::RebuildSet`; presentation gates that set (`rebuild_ready`, a 2D world
waits for its sprite shaders) and orders it after `fx::despawn_fx` and before
`realize_looks`. The tests in `simulation.rs` run over `MinimalPlugins` with no
image or material stores at all, only the mesh store Rapier's own async
colliders read: a world rebuilds itself from the document and draws nothing, a
2D and a 3D project step on the fixed clock, the same project steps to the same
place on every run, and a project compiled to native logic steps to the same
place as the VM. Actor senses are already sampled on the tick
(`publish_simulation_actors` in `SimStep::Sample`); `publish_sensors` reuses
them while running and only gathers input per frame. Still in presentation's
`Update` chain: `pump_editor` (the editor link) and the environment blend.

`engine::SceneDocument` is the open scene's `World`, the game settings and
the project folder as a plain resource, republished by `rebuild_world`, so a
system that only reads settings needn't take the main-thread `Engine`. The
sky, fog views, moon, clouds, cloud layers, beams, post, camera quality,
timestep and the asset-folder readers (sprites, rigs, terrain, water, the
interface) read it; a test app gets it through `InsertEngine::insert_engine`.
What's left on `Engine` is run state (the VM, variables, entities, touches,
parents, spawned actors, the live weather blend); no run override lives there.

`blockloom-runtime/src/module.rs` is the module contract: a
`BlockloomModule` (`name`, `build`) added with `AddModule::add_module`
registers its own resources and systems, keeps run state in its own
resources and drops it on the `WorldRebuilt` message (written by
`rebuild_world`), and reads the run through `RunState` (synced from `Engine`
at the head of every tick and frame) and the document through
`SceneDocument`; `module::forget_on_rebuild::<T>` resets a run-override
resource on that message (`RayTracingRun`, `HdrRun`, `space::SkyRun` for `set aurora`, `set fog density`, `set clouds` and `set cloud layer`, `water::WaterRun`, `lightning::StormRun`, `lights::LightsRun` for light intensity, light shadows, shadow distance and `capture probes`, `light2d::Look2d` for every `set [look] to` dial, `volumes::VolumeRun` for `enable volume` and volume weights, `director::DirectorRun` for `set time of day` and `set precipitation`, `environment::SurfaceRun` for the `set_surface` verb, `world::InputRun` for `bind`/`clear`). `cinematic::CinePlayer` holds `set time scale` and the playing reel and clears when the run stops. `wind::WindModule` is the first: `WindRun` holds `set wind`,
and it reads the weather blend through `director::WeatherNow` and volume
specs through `volumes::LiveVolumes`, both published on the fixed tick
before it, so it takes no `Engine` at all.

`volumes::VolumeEye` says where volumes are weighed: the world camera (the
default), a named actor or a point, so a world with no camera blends the same
atmosphere for `sample_atmosphere`.

## Integrated server

`blockloom-runtime/src/server.rs`. Plan 2's Phase M moves every game onto
the Minecraft and Hytale shape: the game logic runs on an integrated server
and every player, the host included, is a client of it.
`IntegratedServer::start` builds the headless simulation (`simulation::headless`
with the document rebuilt) on its own thread, paced to the project's fixed
rate. Each fixed tick it answers with a `ServerTick`: the tick's effects in
order (captured before `ClearEffects`) and every actor's settled pose. A
client sends `ClientInput` once a frame: its sensor snapshot (the server keeps
its own actors, clock and run state) and the edges it saw, which the server
fires once each.

`server::follow` turns a world into a client: `Engine::authority` goes false,
so `fire` queues events in `Engine::forwarded` for the server, the physics
pipelines stay off, and `simulation::is_authority` keeps the blocks, scripts,
plugin gameplay stages, saves and authoritative motor updates off the client. The
rest of the fixed step still runs on the server's effects (`take_ticks` puts
them in `PendingEffects` after `Sample`), so clones, looks, sounds and the
interface happen on the client the way they did on the server, and
`pose_from_server` applies the poses except for predicted translation.
Player-owned motors take their input once a tick in
`motor::latch_tick_input`, after LAN seats are fed: guests' players
everywhere, and player 1 too on a world without frames of its own (no
`FrameLatch`), with presses as per-tick edges of `held`. A
client also sends its view (`SeatView`: camera yaw and the body yaw a
first-person camera turned), since the server has no camera: a motor moves and
turns with its own seat's view (`SeatViews::for_motor`). LAN guests reach the
same server through `lan/native.rs`, which the simulation half registers, and
a guest's world follows the host through `lan/remote.rs`, the other
`ServerLink`; its camera follows its seat's actor (`player_camera::seat_actor`).

The native integrated link numbers each input frame. The server coalesces
frames as usual and returns the last consumed frame number, Jump held
state and the first player motor's state in `SeatAck`. Native solo samples
the upcoming frame after sensor publication and pose interpolation in
`Update`, before the camera follows. It previews at most one motor step
from that baseline, even on redraws without a fixed tick. The first
movement step blends from the middle of the input frame. The preview
changes the drawn transform only. Fixed poses stay authoritative and
`Last` still sends input and events once. Worker messages stay unnumbered.

The desktop probe in `lan/remote/oracle/desktop.rs` runs the native window
and the same simulation and presentation schedules as the player. It
timestamps keyboard edges in `PreUpdate` and the runner in `Last`, then
passes that frame number to the render world. The headless oracle publishes
actions before the update. The desktop publishes them inside `Update`, after
the fixed steps. Direct play latches the new input for a subsequent fixed
step. LAN sends it at the next `sample_tick`. Solo and LAN can preview
a new press on this redraw. See [the desktop measurements](../multiplayer-lan.md#desktop-presentation-study-092-slice-11).

A guest hands its link its input once a fixed tick (`server::sample_tick`,
`ServerLink::sample_tick`), numbered, so the host applies it tick by tick and
each snapshot says which tick it had reached and where that left the seat's
motor (`SeatState`, `motor::save_state`). The host runs a seated guest's
motor once for each guest tick that came (`motor::SeatSteps`), none while the
next hasn't, so its motor sees exactly the ticks the guest did. The guest
predicts its own player motor (`predict.rs`, in `SimStep::Common`): it runs
the same motor through its own copy of the level each tick, and on a snapshot
puts the player back where the host has it, restores the host's motor state,
replays the ticks the host hasn't applied and draws any difference as an
offset that fades (`predict::show_offset`). `pose_from_server` leaves that
player's place alone. On redraws faster than the fixed tick, interpolation
starts at the predicted position from before replay. A guest's physics never
steps. After sampling the link and before sweeping, `predict::refresh` moves
kinematic bodies to their playback poses, propagates those poses to child
colliders and refreshes Rapier's queries. Replay uses the current collision
world. The visual correction also sweeps so it can stop at a blocker.

After interpolation, visual correction and input publication, the LAN
guest compares Move and Jump with the last numbered input. On a new press
`predict::preview_guest` plans a step on copies of the motor state and
sweeps the extra displacement from the drawn position. Only the drawing
transform changes. The next fixed tick still samples held actions once.
On faster displays the first sampled step blends from the fraction
already shown. Resetting prediction also clears that fraction.

For a batch of input ticks, each motor sweep starts at the position reached
by the previous tick. The host and guest add each tick's displacement to the
position separately so floating-point rounding matches direct play. When the
guest rewinds across a change of stance, the controller capsule takes the
acknowledged height before the first sweep. The headless test in
`lan/remote/oracle.rs` compares all three trajectories by input tick.

The host stamps each actor with its last spawn, `go to` or kill-tile
respawn tick (`lan::LastReset`). Reliable snapshots and motion datagrams
carry that tick until the next reset. The seat identifies the actor whose
motor it carries. Before sampling fresh input, `take_ticks` drops stale
prediction and visual offsets on a reset, scene epoch change, motor change
or seat change. The first local step starts from the new server pose.
Only the authority raises motor and collision events. LAN guests receive
the result of a `go to` through poses alone so a late effect cannot repeat it.

For other actors, the guest link keeps the last 12 samples per actor from
snapshots and per-tick pose datagrams (LAN schema 13). The playback clock in
`lan/remote/motion.rs` runs three host ticks behind. `pose_from_server` asks
the link for a transform each fixed tick, even between snapshots. Position
uses cubic Hermite interpolation with the host's linear velocities, rotation
uses slerp and scale blends linearly. Late samples allow up to six ticks of
linear and angular extrapolation. The link leaves the reliable poses intact
for the predicted player's rewind. Only snapshots set visibility and the
roster. Changing scene epoch or losing the link drops the histories.

Effects carry the host epoch too. A guest waits for the corresponding
baseline, switches the interface and then consumes that scene's effects.
On admission the host sends the new seat a bounded replay of the current
scene's public interface writes. Tile changes travel in 512-cell pages.
Guest worlds apply the pages to local maps, invalidating changed collision
and visual data. The plugin replica runs local modules with read-only project
assets and no save store. Only their presentation output reaches the guest.

For a moving floor the host derives missing velocities from the last
published pose. The guest records the supporting actor's playback interval
with each input. A rewind aligns the reliable rider and deck with that
interval before replay. Carry uses the same rigid transform and point
velocity as direct play. In the air, only the inherited velocity accounts
for the difference between the two clocks. A deck reset invalidates its old
intervals. The guest never runs the script or physics that moves the deck.

Every game runs this way, in the editor's Play and in built games, the web
player included (its server is a Web Worker, see The web player in
`shipping.md`); `BLOCKLOOM_SERVER=direct` runs the simulation in the drawing
world instead, to compare. A run whose loadout hosts world plugins also plays
in the drawing world (`server::plugins_play_here`, from `switch_link`): the
server is headless, so a plugin's presentation hook (the voxel world's
streaming, which builds, lights and queues collision pages) never runs there
and nothing carries its sections to the client. An idle world leaves its own
server when such a loadout arrives (`pump_editor` holds that run's Start a
frame for it) and follows a fresh one once the loadout is empty; a LAN guest
never switches. `SteppedServer` is the server itself, one fixed
tick per `step`: the thread paces it, and on the web `JsonServer` wraps it
in the JSON the worker's messages carry. The fixed step advances a scene
transition's cover on the wall clock even without presentation, and a
`ServerTick` carries the transition notice and scene swap to clients; a
following client shows its own veil, then swaps its active scene, loads the
incoming interface and rebuilds before applying that tick's effects.
`add_world` spawns the server and follows it, `pump_editor` forwards the
editor's messages (LAN ones go only to the server), the client's own green
flag (`begin_run`) starts the server's run, and the client quits when its
server does. On the server thread
`bridge` only passes the LAN session, script loads, plugin diagnostics and
fatal errors, since the client reports everything else as it applies the same
effects. The corpus is blessed through the server. Against the direct world
it matches on five of six entries; playground-3d's stacked crates land about
2 cm apart, most likely because the drawing world's interpolated transforms,
put back by `restore_poses`, read to Rapier as moved bodies there.

The NativeActivity manifest keeps the legacy Android Back key dispatch for
API 36. The [Android 16 migration guide](https://developer.android.com/about/versions/16/behavior-changes-16)
describes this opt-out. Back closes the multiplayer menu before a focused
field or a game's `back` event can receive it.

### Native multiplayer

The [LAN guide](../multiplayer-lan.md) covers player sessions and the
headless `blockloom-server`. `lan::native` owns admission, discovery,
snapshots and the host's input mapping. `lan::remote` applies only the
remote-safe subset of effects. `server::roster` reconciles scene membership
and supported presentation state at late join. Clients run their own camera
and predict their seat's motor against acknowledged inputs. Input frames
carry the scene epoch, so a switch discards held and in-flight actions.
Editor protocol 46 adds `OpenRelay`. Game invites and host passes are
redacted in protocol debug output. The editor only receives an invite
after the private relay has accepted the host.

`touch_controls::lobby` handles the built-in menu. Only the local host can
pause joins, remove guests and close the session. Locking stops announcements
and the admission check runs when the host processes a joining peer's hello.
The editor and player share the same commands. Android closes active games
when the activity suspends. After copying an invite, the simulation can lock
the same empty room for one switch to another app. The lock expires 60 seconds
after the copy. Only returning in time reopens the room. The integrated server
finishes one last tick and waits for resume, invite expiry or shutdown. It
does not queue frames or catch up on elapsed time in the background.
A dedicated process reserves
no local seat and keeps the world separate from its private invite file.

`blockloom-net::relay` optionally routes the same game packets. A separate
pinned QUIC connection on each side carries control on one stream and
encrypted game packets as datagrams. The relay forwards only between the
two roles in a room. The sender cannot name an IP destination. Outer
packets fit 1200 bytes. A large inner packet occupies two datagrams and
reassembles by peer and sequence in a bounded window. Loss recovery stays
with the game transport. See [QUIC DATAGRAM](https://www.rfc-editor.org/rfc/rfc9221.html)
and [QUIC datagram sizing](https://www.rfc-editor.org/rfc/rfc9000.html#name-datagram-size).

### Multiplayer input in the browser preview

The browser preview runs the project's VM on the host. Each simulation
tick samples local keys for player 1 and one control set for each connected
guest from player 2 through 8. Each seat change queues `PlayerJoined(n)` or
`PlayerLeft(n)` once. Simultaneous events targeting the same hat restart it
under the usual VM rules. Only the host can trigger ordinary key hats. Both the web VM and
the native runtime publish `Sensors::guest_players` for the player count
and connection reporters.

`PlayerKeyDown` checks the selected seat on the current snapshot. Browser
guest keys stay local to the VM and are skipped during serialization.
Native LAN uses its existing seat actions, mapping the directions to the
signed axes of `Move P2` and Space to `Jump P2`, and likewise for later seats.
Native projects need those player action copies for guest controls.

## Per-frame cost

On a headset, `xr/display.rs` samples optional native timing counters once
per second. The renderer uses the predicted display period on each frame.
See [graphics modes](vr.md#graphics-modes-and-frame-timing) for the
resolution and refresh fallback rules.

`publish_sensors` rebuilds the snapshot every frame, so it is the first thing
a crowded scene pays for. It refreshes last frame's `ActorSense` entries in
place (`sense::take_actors`, then `clone_from`) rather than building new ones,
and `Engine::actor` remembers each authored actor's slot in the document list
so per-actor lookups stay O(1). Own-actor reporters read through
`sense::with_me`, which borrows the entry; never clone an `ActorSense` to read
one field. By-name lookups (`Sensors::find`, `count_named`) scan twice and
then use a lazily built `NameIndex` for the rest of the snapshot, and a name
shared by clones answers with the smallest id. Writes through `&mut Transform`
mark it changed, so `interpolate_poses` and `restore_poses` assign only when the
value differs. `docs/performance.md` has the measurements, how to rerun them
(`cargo bench -p blockloom-core --bench vm`, the ignored `sensor_publish_cost`
test) and the open list; GPU numbers there are inferred until profiled.

## Sound

Start with [Soundscape settings](../audio-settings.md) for the editor
and [audio playback](../audio.md) for selection, ownership and platform support.
The [verification guide](../audio.md#verification) covers the actual audio
output, including the private Linux sink.

`blockloom-core/src/sound.rs` is the model: a `SoundBus` (`Master`, `Music`,
`Sfx`), a `SoundMixer` of one linear gain per bus saved in the project's `settings`, and
the 0-100 block scale both ways (`user_to_gain`/`gain_to_user`). Blocks are
`play sound` (global), `play sound at` (positional), `stop sound`,
`set sound volume` and `set sound pitch` (all ordinary copies of a file),
and `set bus volume`. Bevy pans each positional source. A retune or stop
at a particular actor matches both its ID and the bound entity.
`SoundMixer::output_gain` applies Master once, including to voices
sent straight to Master. The browser VM uses the same gain rule.

`blockloom-runtime/src/sound.rs` owns one entity per admitted voice.
It caches handles by path, with up to eight voices of one file and 128
total. At either cap a bounded waiting list protects existing players
until a new one can start. Sounds keep playing through a pause.
An empty `stop sound` also ends the [adaptive score](../audio-score.md).
Weather loops follow the scene until the run stops. Reporters
are `is playing?` and `bus volume`, read off the published snapshot.

`blockloom-core/src/soundscape.rs` (`World.soundscape`) layers rules over the
mix: weather loops follow the atmosphere's wind, rain, snow or storm, ducking
dips a bus while paused or while a named sound plays, and the underwater
muffle pulls buses down and dulls them while the camera is under water.
`drive_soundscape` steps the levels on the real clock, blends the listener's
`SoundZone`s over the project reverb (`Acoustics::apply_zone`) and spawns the weather
voices. `SoundState::bus_gain` folds in ducking and underwater gain once per bus.
`set-soundscape` writes it, and `set reverb to` / `muffle _ while underwater?`
override it for one run.

Voices don't play the file directly: `maintain_voices` waits for the
`AudioSource` to load, then gives the voice its own `FxSource`
(`sound_fx.rs`), a decoder wrapper with a lowpass and a Freeverb-style reverb
whose parameters are atomics on an `Arc<VoiceFx>` (so a parameter move never
needs the sink). Looping is done in that decoder; Bevy's `repeat_infinite`
would replay processed samples. Per frame each voice's cutoff is the
combination of underwater, zone and occlusion muffle, and its reverb is the
listener's blend for its bus. A WAV impulse response loaded on the I/O
pool swaps the comb tail for per-channel partitioned FFT convolution
(`RawIr`, `Convolver`). [Recorded room echoes](../audio-echo.md) covers
the cache, tail budget and the opt-in end of a one-shot.

`probe_occlusion` (outside the big `Update`
chain, which is at the tuple limit) asks the shared audibility query
(`blockloom-core/src/audibility.rs`) for each distinct positional endpoint through
`QueryAccess`, against static scenery only. A blocked line looks for an
opening along the wall it hit (at most `RAY_BUDGET` rays); a route that bends
round an edge sets the voice's gain and muffle and eases its sink toward the
opening's direction, at the emitter's distance, so it pans from the doorway.
Identical projected points share one answer inside that probe only.
The per-voice envelopes, controls and playback cursors remain independent.

[Gameplay hearing](../audio-hearing.md) uses simulation time and a separate
query budget for listener messages and captions. It never waits for a device
or reads volume back from a mixer.

[Sound in Loom](../audio-browser.md) describes the browser mixer, wall
queries, caption controls and phase recovery after Web Audio suspension.

## Cinematics

A cutscene is a named reel on the `World` (`blockloom-core/src/cinematic.rs`,
a `Cutscenes` scene component): shots of a camera actor, an FOV and a
length, each with an optional dolly path of look-at/roll/FOV keys eased
between, plus signal, slow-motion and volume-weight keys.
`blockloom-runtime/src/cinematic.rs` plays it on the real clock ahead of the
sensor publish, so it runs through `pause game` like UI strands do. Shots
drive the world camera after the rig and the room confine; signals fire
`when cutscene signal` strands; slow-motion keys scale the virtual clock
the fixed clock follows, so blocks and physics keep their tick; volume keys
borrow weights and restore them at the end; `skip cutscene` fires the
remaining signals before `when cutscene ends`. Trauma shakes the camera on
seeded gradient noise and decays; letterbox bars (z 45) and a black/white
fade wash (z 47) ease in over the interface but under the scene veil.
Blocks are `play cutscene`, `skip cutscene`, `shake camera by`,
`set time scale to`, `hitstop`, `set letterbox to` and `fade screen to`,
with `is cutscene playing?` and `cutscene time` reporters.

The reel edits a timeline makes (trim, split, reorder, with every marker
riding along with its shot) are in `blockloom-core/src/cinematic/edit.rs`,
with no editor in them. The editor's Cutscenes panel shows its open reel
through `EditorMessage::Cutscene` (`PROTOCOL_VERSION` 47), which
`blockloom-runtime/src/edit/reel.rs` plays on the idle world. While
`CutsceneView.follow` is on, `SceneEditor`'s own camera is put aside and its
`Fly` stands where the shot does, roll and angle of view included, so picking
and the gizmo work through it; `VolumeRun` holds the reel's weights. Steering
the view turns `follow` off in place. Once the camera is still the world sends
`SceneCamera`, in a path key's terms, which is what the panel keys a shot
with. It is only sent while a reel is open. Off, the camera moves are drawn
as gizmos. A patch that changes nothing but a scene's cutscenes doesn't
rebuild the idle world (`lifetimes::only_cutscenes`).

## Opt-in Workbench and Encounter Zones

When `project.workbench.mode` is `Off` (the default) or when `blockloom-runtime`
is built without the `workbench` Cargo feature, no Create shortcut (`F6`),
standalone shelf UI, cosmetic brush broker, or Encounter Zone rehearsal route
is active.

When enabled, `blockloom-runtime/src/workbench.rs` enforces a per-seat input
fence (`fence_workbench_input`, ordered after `preview::drain_preview_inputs`
and before `ui_systems::canvas` and `world::back_button`): Seat 0 keys,
actions, pointer, touch, wheel, screen-reader requests and `SeatView` camera
yaw are fenced while Player 2+ pads stay isolated, Player 0 motors reset via
`motor::reset_input_boundary` without synthesizing a jump-cut release, and
held controls require neutral after leaving Create mode. Cosmetic tile paint
uses `Level::touch_visual` (rebuilding meshes without bumping physics query
revisions or replacing colliders), and VOXEL cosmetic paint (`paint_preview`,
`paint_commit`, `paint_undo`) keeps terrain tile `MeshMember.shape_revision`
constant so `plugin_meshes` swaps visuals in place without touching Rapier
colliders, `collision_ready`, or `pending`.

`blockloom-runtime/src/encounters.rs` runs inside `simulation::add_simulation`
gated by `is_authority`. It latches tick simulation before `finish_step`,
samples `PhysicsPose`s in `FixedPostUpdate`, reduces multi-piece logical-union
membership and dwell via `MembershipReducer`, and delivers compiled local
prefab actions at tick N+1 through `EncounterEvaluator` and
`AdmissionLedger`. Shadow rehearsal (`rehearse_encounter`) uses a separate
`ShadowRehearsalHost` and never mutates live doors, lights, cues, or claims.
In integrated server mode, `ServerTick` mirrors encounter traces and Workbench
status to the drawing world for editor `Status` reports (protocol 42).
