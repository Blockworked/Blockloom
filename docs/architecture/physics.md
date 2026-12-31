# Physics

Rigidbody and Collider documents, the Rapier runtime, queries, character controller and motor, player camera, constraints, upgrade and samples. Split out of `CLAUDE.md`; the index there lists every page.

## Physics document (Rigidbody, Collider)

Phase 1 of the physics plan, `blockloom-core/src/physics/`. It is the saved model
and its rules. **Actors with a legacy `Body` still play through the old path**
(unchanged, byte for byte); actors with Rigidbody/Collider components play through
the Phase 2 installer below. Nothing converts a project until a later phase wires
migration into the editor, and an actor may not have both.

- `ActorComponent::Rigidbody { rigidbody }` (`RigidbodySpec`: body type, mass
  or density, damping, gravity, interpolation, collision detection, constraints,
  velocity caps) and `ActorComponent::Collider { collider }` (`ColliderSpec`: a
  `ColliderGeometry` of a saved `ColliderShape` or `FromLook`, center, rotation,
  material, trigger, layer, overrides). One body per actor; **colliders repeat**,
  so `Components::collider(id)`/`colliders()` address them by `ColliderId` and the
  name-based `get`/`remove` refuse an ambiguous repeated name. Ids are generated,
  unique per scene, and kept by undo (snapshots), save/load and reparenting;
  `Actor::refresh_physics_ids` gives a duplicate its own. A capsule's `height` is
  end to end.
- Ownership (`ownership.rs`, `PhysicsOwnership::resolve`): a collider belongs to
  its own actor's Rigidbody or the nearest ancestor's (via `Parent`); no body above
  it makes it static; a nested Rigidbody starts a separate body. The shape's pose in
  the body's frame is derived from the same world matrices `place_authored_children`
  builds, honoring `Parent` offsets. Static colliders need no Look and a body may
  have no shape; both are valid.
- Settings and materials live on `Project.physics` (`PhysicsSettings`: schema
  version, `CompatibilityProfile` Legacy or Unity, `MaterialLibrary`), written only
  when not default so an untouched legacy project re-saves byte for byte. A newer
  `schema_version` fails to load with a clear error. Built-in materials (Default,
  Ice, Rubber, No Bounce) are referenced by name; stored ones by `MaterialRef::Asset`.
  3D combine priority is Maximum, Multiply, Minimum, Average; 2D uses the geometric
  mean of frictions and the larger bounce.
- `meta.rs` holds one property table per component (unit, bounds, world, advanced);
  a test keeps it in step with the serialized defaults, so a new field needs a row.
  `validate.rs` checks specs and a whole scene (shape in the wrong dimension, a
  solid concave shape on a dynamic body, a trigger that is also one way, an
  unresolved material, a legacy `Body` beside the new components, ...).
- Edits (`edit.rs`) run on one actor, validate and roll back that actor on failure;
  only errors on the edited actor or its touched ids refuse an edit, so a
  hand-edited bad actor elsewhere does not lock the scene.
- Migration (`migrate.rs`): `Scene::physics_migration_preview` shows what each legacy
  `Body` becomes (Rigidbody plus `FromLook` collider plus a stored legacy material,
  ids `{actor}-rigidbody`/`{actor}-collider`); `migrate_physics` applies it
  idempotently. See Upgrade, samples and shipping below for the backup and undo path.
- Commands (`blockloom-app/src/commands/physics.rs`): `add-collider`,
  `set-collider`, `remove-collider`, `fit-collider-to-look`, `set-rigidbody`,
  `remove-rigidbody`, `set-physics-profile`, `add|set|remove-physics-material`, and
  the reads `physics-check`, `physics-ownership`, `physics-properties`,
  `physics-migration-preview`. A refused edit leaves no undo step. The generic
  `add|set-actor-component` refuse these two components and point at the typed
  commands. The wire spelling is `{"kind": "Shape", "shape": {"kind": "Sphere", ...}}`.
- `DEFAULT_MAX_LINEAR_VELOCITY` and the sleep and solver defaults are Blockloom
  choices. Their Unity equivalents remain unverified.
  Tests: `cargo test -p blockloom-core physics` (`tests/physics_gate.rs` holds the
  gate fixtures) and `cargo test -p blockloom-app --test physics`.

## Physics runtime (bodies, shapes, filtering)

Phase 2 of the physics plan. Core decides, the runtime installs.

- **Core** (`blockloom-core/src/physics/`): `plan.rs` `PhysicsPlan::build(actors,
  mode, settings)` (also `Scene::physics_plan`) turns a scene into `BodyPlan`s and
  `ColliderPlan`s and carries every problem (`issues`, a superset of
  `validate_scene`). `geometry.rs` applies Unity's scale rules (a box scales per axis, a
  sphere by its largest axis, a capsule's radius by the larger of the two axes across it
  and its length by its own axis; negative scale only mirrors) and never turns a
  primitive into a hull. `layers.rs` is the 32-layer matrix per dimension
  (`LayerSettings`, saved on `PhysicsSettings.layers`, written only when changed) plus
  `ColliderFilter`/`pair_collides`: a collider's include/exclude overrides decide first
  (exclude beats include, the higher priority wins between two, a tie excludes),
  then the matrix, then each side's legacy mask. `needs_exact` says when two group
  masks cannot say it (an include, or an exclude with a priority) and the plan sets
  `exact_filtering`. `ops.rs` is the `ForceMode` math (every mode reduces to an
  impulse for one fixed step, so a force never lingers).
- **Mass**: shapes carry it. An explicit body mass becomes density `mass / volume`
  over the shapes that count (enabled, not triggers, with volume), so the total is exact
  whatever the shape count and COM and inertia come from the shapes. A body with
  nothing to carry it holds its own mass (`ExtraMass`; default 1 kg). A custom
  inertia (or center of mass, which needs an inertia too, else an error) moves the whole
  mass onto the body. Static and kinematic bodies carry no density.
- **Positions**: a collider's pose is solved in its frame actor's space (the body actor,
  or its own actor for scenery) from the same world matrices ownership uses, in
  metres (`position`) and as the local translation under the frame entity (`local`,
  which bevy_rapier multiplies by the frame's scale). A rotated shape under a stretched
  frame would shear and is an error. Zero scale is an error.
- **Unsupported on purpose** (errors, not silent): convex hull, triangle mesh,
  terrain and tilemap colliders (Phase 3: cooking), a polygon that is not convex, a
  shape for the other dimension, a concave solid on a dynamic body, a custom center of
  mass without an inertia. A collider's `contact_offset` is Rapier's `ContactSkin`
  (times pixels per metre in 2D), `queryable` filters ray/cast/overlap queries, and a
  body's `interpolation` is a `PoseSmoothing` component read by `world::blend_pose`
  (None draws the fixed-step pose, Interpolate blends, Extrapolate carries the last step on;
  an actor with no Rigidbody keeps blending, and migrated bodies are Interpolate).
- **Runtime** (`blockloom-runtime/src/physics_install.rs`): `install` runs at the end
  of `rebuild_world` for the scene's plan (an erroring plan installs nothing and logs).
  A body gets `RigidBody`, `Velocity`, `ExternalImpulse`, gravity scale (Use Gravity off is
  scale 0), damping, `LockedAxes`, `Sleeping`, CCD, extra mass and
  `RigidBodyDisabled` for Simulated off. **Each collider is its own child entity**
  of its frame entity (`PlannedCollider`), with `ColliderScale::Absolute` (the shape is
  built at its final size), density, `Friction`/`Restitution`, collision groups, `Sensor`
  for triggers (`ActiveCollisionTypes::all() - STATIC_STATIC`), `ColliderDisabled`, and
  one-way (2D). Removing a collider entity is how a shape goes away;
  `refresh_masses` nudges every planned body so the mass totals again (Rapier keeps
  the old one otherwise). Contacts on a collider entity are tracked as touches on the
  actor that owns the component (see Contact lifecycle below).
- **Hooks**: 3D uses `Hooks3` (`RapierPhysicsPlugin::<Hooks3>`) for the stick/slip
  friction (static friction below `STICK_SPEED` of sliding at the contact point,
  dynamic above; only on colliders whose two coefficients differ) and the exact pair test;
  2D reuses `OneWayHooks` (now also the pair test). 2D friction is Rapier's geometric
  mean and bounce its maximum, set per collider. `PhysicsLayers` is the resource the
  hooks read. Velocity caps and frozen axes are enforced by `clamp_velocities` before
  each step (a 2D body has no angular cap; Unity 2D has none comparable).
- **CCD**: Discrete and Continuous both leave Rapier's own sweep against fixed colliders
  (a true Discrete would need `max_ccd_substeps = 0`, a world switch, so it is not
  applied while legacy bodies exist); Continuous Dynamic is `Ccd`; Speculative is
  `SoftCcd` with a 0.5 m prediction. See the ledger's CCD table for what each holds.
- **Solver overrides**: `solver_iterations` becomes Rapier's `AdditionalSolverIterations`
  on the body (Rapier's solver has no per-body iteration count, so this is extra
  substeps, not a Unity iteration count). `max_depenetration_velocity` caps how fast a
  contact pushes the body out of an overlap: Rapier's soft contacts correct position at
  the world's `normalized_max_corrective_velocity` (3 m/s) without touching velocity, and
  the per-body cap clamps each `SolverContact.dist` to at least `-cap * dt` in the
  `modify_solver_contacts` hook of both dimensions (`depenetration_cap`, the slower of
  the two bodies wins). A cap at or above 3 m/s changes nothing and installs no hook.
- **Force blocks**: `add force` and `add torque` (`Action::AddForce`, `Effect::AddForce`,
  `Act::AddForce`, `ACT_ADD_FORCE` 123 in the logic ABI and 101 in the script ABI, a
  script's `add_force`/`add_torque`) pick a `ForceMode` and a vector. `d2/d3::apply_forces`
  reduces the mode to one impulse for the fixed step (`ForceMode::linear_impulse_array`,
  `torque_impulse_3d/2d`, with the body's mass and world inertia from
  `ReadMassProperties`) and adds it to `ExternalImpulse`, so nothing lingers. Only dynamic
  bodies answer; the 2D world is in pixel units, so a 2D impulse is not rescaled.
- **Contact lifecycle** (`physics/contacts.rs`, `blockloom-runtime/src/contacts.rs`):
  `ContactTracker` is pure core. The runtime's `track_contacts` (`dim2`/`dim3`, in
  `FixedPostUpdate` after the writeback) feeds it Rapier's Started/Stopped reports once
  per fixed tick (sensor pairs are `ContactKind::Trigger`, with no payload; solid ones carry
  normal, points, relative velocity and impulse read from the contact pair), closes the tick
  and queues Enter, Stay (at most once per pair and tick, while either body is awake) and
  Exit in tick/pair/phase order. `step_vm` hands the VM what earlier ticks made
  (`world::deliver_contacts`), so an event made in tick N is heard in N+1 whatever the
  render rate. A pair is keyed by its two collider ids; the actor-level answer is a
  refcount over pairs (`touching`, `pairs_between`, mirrored into `engine.touching` for the
  `touching?` reporters), and `ContactEvent::edge` marks the actor-level transition that
  `when I touch` listens to, so a compound wall is one Enter and one Exit. A pair that
  ends because an actor was deleted (`delete_actor`) or a collider was removed/disabled
  (Rapier's REMOVED flag, `ColliderDisabled`) or a filter changed (`engine.filter_touched`)
  gets an Exit with an `ExitReason`; a run reset clears the tracker without delivering.
  `when I touch` gained `phase` (Enter/Stay/Exit, default Enter) and `scope` (Any/Collision/
  Trigger, default Any) so old documents behave as before; scripts hear `Event::Contact`
  (`EVENT_CONTACT` 21) for every phase. Still open: the shape-replacement and teleport
  reasons (a replaced collider entity ends its pairs as Separated).
- **Legacy effects**: `world::is_dynamic` also recognizes a simulated dynamic
  Rigidbody, so `push`, `set velocity` and the like act on planned bodies. The navmesh
  and fracture still read the legacy `Body` only.
- **Commands**: `set-physics-layer-name`, `set-layer-collision`, `physics-plan`;
  `physics-check` now includes plan-level errors, and Play and Build refuse a scene
  with a physics error (`commands::physics::preflight`).
- Tests: `cargo test -p blockloom-core physics`, `cargo test -p blockloom-runtime
  --lib physics_install` (headless mini-apps with a real Rapier world: resting, mass
  totals and removal, modes, triggers, layers, exact filtering, stick/slip on a slope,
  CCD, one-way, caps, forces, depenetration caps, contact events at two frame rates), `cargo test -p blockloom-app --test physics`.

## Physics queries (Phase 3)

`physics/query.rs` holds the request types (`QueryRequest`: ray, cast and overlap of
ball, box and capsule, closest), `QueryFilter` (layer mask, trigger policy, ignored
actor) and `QueryOutcome`. The runtime answers them from the live Rapier world
(`blockloom-runtime/src/queries.rs`) through a `QueryService` installed for the
frame. A query block (`CastRay`, `CastBall`, `OverlapBall`, `FindClosest`) asks on the
spot as the running actor and files the answer as that actor's query result;
`QueryNumber`/`QueryText` read hit N back by field (a miss reads zero or empty). The
VM, compiled logic (`ACT_PHYSICS_QUERY` is the script ABI's) and scripts
land on the same answers;
`tests/codegen.rs` holds them together with a one-wall harness world.
`RayHit`/`RayDistance`/`CircleHit` reporters ask the same service. With no world
installed a query reports an error and reads as a miss.

## Physics inspector

The GPUI inspector (`blockloom-gpui/src/sidebar/inspector/physics.rs`) uses
Blockstitch property forms for legacy Body, Rigidbody and collider cards. A card
keeps its form while unrelated properties change, keyed by actor and component
or collider ID. A single field edit updates a copy of the saved spec so hidden
axes, project material references and collision masks survive the round trip.
The app validates the result and returns the next snapshot through actor patches.

Creators can add and remove a Rigidbody and multiple colliders, fit simple shapes
to the look, or switch between following the look and authored primitives. GPUI
leaves polygon, chain and mesh source data intact when editing other properties.
Legacy Body actors keep their existing controls until the creator chooses
**Upgrade physics** for the selected actor. Run the inspector tests with
`cargo test -p blockloom --bin blockloom sidebar::inspector`.

## Character controller (Phase 4)

A `CharacterController` component (`ActorComponent::CharacterController`,
`physics/controller.rs`, `CharacterControllerSpec`) is a capsule that blocks sweep
through the world, Unity-style: radius, height, centre, slope limit, step offset, skin
width, minimum move, detect collisions, overlap recovery, layer and up. It needs no
Rigidbody (the runtime gives the actor a position-based kinematic body when it has
none). `Scene::set_character_controller`/`remove_character_controller` edit it and
the plan carries `PhysicsPlan::controllers`; the shell has `set-character-controller`
and `remove-character-controller`.

Pilot seats use `controller::set_suspended` while they own the pose.
Movement and the capsule stay disabled. A game can still set the desired
enabled state during the ride. Releasing the seat applies the most recent
write, including a disconnect handler that disabled an absent guest.

- **Contract**: core decides, the runtime installs. `controller::move_call(actor,
  MoveMode, vector)` runs through a `ControllerService` (installed per frame by
  `controller::with_service`, the way queries are). `Move` is a displacement without
  gravity, `Simple` a speed with gravity (fall speed builds while airborne and is
  zeroed on a floor or ceiling). Moves run in order on the spot with a `pending`
  displacement; the pose is written once per fixed step by
  `blockloom-runtime/src/controller.rs::apply_motion`. A move below
  `min_move_distance` skips moving but still probes the ground and recovers overlap.
  Hits are classified by normal against the slope limit into sides, above and below
  (`CollisionFlags`, Unity's 1/2/4); triggers are never obstacles.
- **Runtime** (`blockloom-runtime/src/controller.rs`): `KinematicCharacterController`
  (`move_shape`) over a capsule child collider, 3D and 2D. Its hit normal points at the
  controller. `ControllerAccess` is folded into `QueryAccess::scope`, so a VM tick,
  compiled logic or a script can move a controller where it already asks queries.
  Fixed obstacles the controller meets fire `Event::Collision` (Enter, Stay, Exit by
  move); moving bodies are left to the contact lifecycle.
  A VR player's sweeps and ground probes exclude what they hold, including child
  colliders on the held body. The 3D contact hook filters the same pair on
  grabbable bodies. See [Holding things](vr.md#holding-things).
- **Blocks**: `ControllerMove` (mode Move or Simple, x y z) and `SetController`
  (property, value) are both `Action::Controller { op, vector }`, `Effect::Controller`,
  `Act::Controller` (`ACT_CONTROLLER` 125 in the logic ABI, 103 in the script ABI) and
  `controller::run_op`, the one entry every adapter calls. `ControllerNumber` and
  `ControllerText` read `(hit index, field)` of the last move (`grounded`, `flags`,
  `moved x`, `normal y`, ...; see `controller::read_number`). Scripts get
  `move_controller`, `simple_move_controller`, `set_controller`, `controller_number`,
  `controller_text` and `is_grounded` (`READ_CONTROLLER` 55, `TEXT_CONTROLLER` 23).
  `tests/codegen.rs` holds the VM and
  compiled halves together against a flat-floor harness.

- Tests: `cargo test -p blockloom-core controller`, `cargo test -p blockloom-runtime
  --lib controller` (headless Rapier worlds in 3D and 2D: floor, step, slope, wall,
  trigger, overlap recovery, idle then move).

## Character motor and input actions (Phase 5)

A top-down 2D motor uses its ordinary acceleration and braking in the plane
even without floor contact. Side-view and 3D jumping motors keep their air
control rules. Host simulation and guest prediction call the same motor.
The 2D and 3D LAN co-op samples in `physics/genres/coop.rs` park disconnected
actors outside the play area because visibility alone leaves collisions active.

A `CharacterMotor` component (`ActorComponent::CharacterMotor`, `physics/motor.rs`,
`CharacterMotorSpec`) is the reusable gameplay layer over a `CharacterController`: walk,
sprint and crouch speeds, ground and air acceleration, air control, turn speed, gravity
scale, terminal speed, ground snap, steep-slope sliding, jump height, max jumps, jump
cut, coyote time, jump buffer, crouch height and knockback drag. `owner` says who steers
it (`Player` reads the project's actions, `Script` is blocks and scripts, `Ai` is for
brains), `space` what a direction is measured against (`World`, `Actor`, `Camera`), and
`player` which local player's actions drive it. `validate` and the `set_character_motor`
edit refuse a motor without a controller, a second motor, or bad numbers.

- **Split**: `MotorState::plan` is pure (intent and environment in, displacement and
  events out) and `settle` takes the move's hits back (landing, head hits, slope,
  sliding, support). `motor::drive` is the glue that calls the controller service
  (`probe` for crouch headroom and `sweep` for the displacement).
- **Ground snap**. On native desktop 3D, `View3::ground_snap` casts the actual
  capsule down from the resolved pose, including recovery. It checks contact
  against the same Rapier handle at the endpoint. Only a walkable normal within
  skin and reach can amend the original pending motion, velocity and floor flags.
  An unavailable extension, steep slope or miss preserves the base move and its
  leave-ground event. The probe emits neither a second move nor extra hits.
  Services without endpoint queries retain the two-move behavior.
- **Level ground**. A grazing triangle hit while walking can push a capsule up
  by a fraction of its skin width. On native 3D a grounded step can shed this
  excess when both center rays find the same fixed mesh at the same level.
  All contacts must point up and the padded capsule must fit at the result.
  Recovery moves, slopes, steps and moving bodies keep their swept motion.
- **Moving support**: while grounded, `env.carry` moves the rider by the support's
  rigid pose delta. `env.support_sample` carries the support episode, fixed tick and
  point velocity for that same interval. The first resolved ground-to-air transition
  seeds `MotorState::carrier` once; air steering stays relative to it, gravity and
  sweeps see total motion, and walls clip the carrier with the other velocity channels
  so blocked motion cannot reappear. Landing rebases the preserved velocity onto the
  new floor once. A successful native snap takes its support identity from the
  endpoint. Static terrain without an actor leaves the support ID empty so
  ordinary gravity can detect a newly opened hole on the next fixed step.
  A legacy service can retain held support on a hitless landing. Stale samples,
  support swaps, teleports and replacement start a new episode and do not seed a
  departure. An explicit `go to` breaks carry even below the distance limit.
  For purely vertical carry with no relative movement, the sweep excludes
  the lift and preserves ground contact. Ceilings still block the rider.
  The host uses the same sweep when no input arrived for a seated rider.
- **LAN replay**. When a host catches up or a guest replays unacknowledged input,
  `controller::take_pending_of` consumes only that motor's displacement between
  ticks. `ControllerAccess::scope_at` starts the next sweep there. The normal
  motion pass applies the final tick. Restoring the motor's stance also adjusts
  capsule height around its feet so a low ceiling still blocks standing up.
  When a remote controller moves into the predicted player between samples,
  overlap recovery separates their capsule axes by the two radii plus skin.
  Rapier then checks the adjusted position against the rest of the scene.
  This uses the normal sweep filter and leaves authority contacts unchanged.
  For a new Move or Jump press between guest ticks, `preview_guest`
  compares two `MotorState::plan` results and uses `controller::probe_move`
  to limit the visual displacement. The probe leaves the motor, stance,
  pending displacement and event queues alone.
- **Runtime** (`blockloom-runtime/src/motor.rs`): `latch_player_input` (Update, after
  `publish_sensors`) copies the Move/Jump/Sprint/Crouch actions (`Move P2` for the
  second player) into the intent of every player-owned motor; `drive_motors` runs first
  in the fixed chain, before `controller::apply_motion`, with the camera's yaw, the
  actor's facing, platform carry and point velocity (the support actor's movement since
  last tick, ignored as a discontinuity past 5 m, on a skipped tick, changed entity,
  aliased turn or mismatch with a kinematic plugin body's declared velocity) and
  turning towards the move at `turn_speed`. Without rotation, carry is the
  difference of the two platform positions. This keeps a stationary floor's
  carry exactly zero even far from its origin. The carry is the only one: the sweep in
  `controller.rs` sees colliders but not body velocities, so Rapier's own platform
  following never adds a second. A plugin's kinematic body (`PluginBody`) carries by
  its `Transform`, which `plugin_meshes::apply_poses` sets in the fixed step, between
  the plugin stage and the motor. A solver-owned dynamic `PluginBody` carries by its
  solved pose; its velocity is the next step, not the step just integrated, so it is
  not treated as a stale declared sample. When Rapier reports ground without a floor id,
  a downward probe of two skin widths identifies the supporting actor without
  moving the rider or raising hits. A rider with known support can move flat.
  On a LAN host the deck carries a seated player even while input is late.
  Catch-up steps share the point velocity and only the first gets the deck delta.
- **Routes**: `motor::walk` steers a motor for its next tick at a world velocity, in
  place of its intent. `world::walk_controllers` calls it for `navigate to`, Brains and
  approaches just before `drive_motors` (see Walking in `characters.md`).
- **Top-down**: a `top_down` motor always has ground to push and brake on, and what it
  touches is a wall whichever way it faces, never a floor to stand on or ride.
- **Blocks**: `MotorAct` (steer, jump, let go of jump, sprint/crouch on and off, push,
  stop) and `SetMotor` ride the controller op channel (`"motor <op>"` through
  `controller::run_op`, so no ABI change); `MotorNumber`/`MotorText` read the motor
  (`grounded`, `speed`, `jumps left`, `jumped`, `landed`, ...). Scripts get
  `motor_steer`, `motor_jump`, `motor_sprint`, `motor_crouch`, `motor_push`,
  `motor_stop`, `set_motor`, `motor_number` and `motor_text`. Events are exposed as
  one-tick reporter flags (`jumped`, `landed`, `left ground`, `hit head`); there is no
  `when I land` hat yet.
- **Input** (`input.rs`): actions have a `kind` (Button, Axis, Vector2), a four-key
  `composite`, `processors` (dead zone, scale, invert, normalize), a `map` that can be
  switched off with `set_map_enabled`, and a `player`. `InputBinding::MouseDelta` binds
  look. `InputConfig::add_player_actions` adds the standard Gameplay map (Move, Look,
  Jump, Sprint, Crouch, Interact) and `player_copy` makes per-player copies. The
  runtime publishes each pad on its own, so a second player reads only their pad.
  A key, mouse button or gamepad button tapped entirely between redraws drives
  its bound action for one frame. Raw held-button reporters still read released.
  On a touch screen the player draws a stick and buttons that drive these actions by
  name (On-screen touch controls in `shipping.md`).
- **Shell**: `set-character-motor`,
  `remove-character-motor`.
- Tests: `cargo test -p blockloom-core motor input`, `cargo test -p blockloom-runtime
  --lib controller_tests_2d` (a headless 2D motor walking, braking and jumping),
  `deck_ride_tests` (study 037: a rider on a deck sliding at 4 m/s and turning
  30 degrees/s drifts under 0.1 m in 300 ticks; study 219: jumping and walking off a
  moving VOXEL deck keep its point velocity, survive later deck braking, and follow
  the tangent off a turning deck). `plugin_joints::voxel_integration_tests` holds the
  220 gate 1B regressions on the real dynamic VOXEL lift: named support, carry, jump
  and walk-off inheritance, blocked-wall sweep, and loaded stall/resume after removing
  the stop.

## Player camera, presets and profiles (Phase 6)

`blockloom-core/src/player_camera.rs` is `PlayerCameraSpec`, the
`ActorComponent::PlayerCamera` that *configures* the actor's existing `Camera`
(it never adds one): look sensitivity and stick speed, invert Y, pitch limits,
`turn_body`, smoothing, wall avoidance (`collision`, radius, `min_distance`),
scroll zoom, a 2D dead zone and look-ahead, and `eye_follows_stance`. The maths
(`look_turn`, `clamp_pitch`, `clear_distance`, `follow_2d`, `lead`) is pure and
tested in core. The generic `add_actor_component`/`set_actor_component` path
carries it and refuses a bad setting by field name (`check_player_camera`).

`blockloom-runtime/src/player_camera.rs` installs it inside `world::drive_camera`.
The stored `rig.pitch` is the look state, so `set camera pitch` blocks and look
input share it. Yaw lives in `RigState`. `look_turn` reports rightward input as
positive and `turned` subtracts it from world yaw because positive Y rotation
turns -Z toward -X. The web preview converts world yaw to clockwise degrees
when emitting `orbitYaw`. Mouse look applies only while
`mouse_locked`; sticks use the "rightstickx/y" axes (0.1 dead zone). Third-person
pitch is elevation. Wall avoidance is a swept ball `QueryRequest::Cast` from the
pivot that skips the target and triggers. `BodyFacing` (actor to yaw) is how a
first-person `turn_body` camera hands its yaw to `motor::drive_motors`.
`Engine.look_lock_offered`: `apply_cursor_lock` takes the pointer once per run
when a `PlayerCamera` with look sits beside a `Camera`.

`blockloom-core/src/physics/presets.rs` is `PlayerPreset` (first person, third
person, top down 3D, platformer 2D, top down 2D). `Scene::preview_player_preset`
lists what applying would add, replace, keep, remove or convert;
`apply_player_preset` installs a visual, controller, motor, camera, player camera
and the input actions in one undo step. A dynamic Rigidbody or legacy Body is a
conflict that needs `convert`, and a refused apply leaves no trace.
`PlayerProfile` (version 1) captures a finished setup as
`assets/profiles/<name>.profile.json` and applies it to another actor.

Commands (dispatch, shell and MCP): `preview-player-preset`,
`apply-player-preset`, `save-player-profile`, `list-player-profiles`,
`apply-player-profile`, `import-player-profile`.

Open: no collision gizmos in the scene view, profile instance overrides and
reset-to-profile, GPU paths not run.

## Constraints and integration (Phase 7)

`blockloom-core/src/physics/joints.rs` is `ConstraintSpec`, the repeatable
`ActorComponent::Constraint` (addressed by `ConstraintId`; the old single
`Joint` component is untouched). Kinds: Fixed, Hinge, Ball (3D), Slider,
Spring, Distance, Wheel, Configurable. An empty `target` anchors to the world.
Both ends need Rigidbodies. Lengths are document units (2D pixels), angles
degrees. With `auto_configure` the other end's frame is worked out from where
the actors stand, so Play starts with no snap. `blueprint()` is the backend
neutral recipe (locked axes, limits in radians, motors, `coupled_linear`), and
`plan_constraints` validates and resolves frames into `PhysicsPlan.constraints`.
Break force/torque thresholds snap the joint and may broadcast `break_message`.

`blockloom-runtime/src/constraints.rs` maps the recipe onto Rapier's
`GenericJoint`, one child entity per constraint (an `ImpulseJoint` is one per
entity). `drive` runs after `PhysicsSet::Writeback`: queued commands, rebuild on
motor/spring change, break detection off `ImpulseJointImpulses`, and status
(`position`, `speed`, `force`, `torque`) published for reporters.

Blocks/scripts use the op channel, so `ABI_VERSION` and `LOGIC_ABI_VERSION` are
unchanged: `JointAct` lowers to `Action::Controller` op `joint <verb>|<name>`
(`controller::run_op` routes the "joint " prefix) and `JointNumber` is an
ExtOperator over `joints::read_number`. A name is the constraint's `name` or its
1-based place. Scripts: `Actor::joint`, `joint_number`. Commands (dispatch,
shell, MCP): `add-constraint`, `set-constraint`, `remove-constraint`,
`list-constraints`.

Plugin members (`blockloom-runtime/src/plugin_joints.rs`) use the same Rapier
recipe without becoming project actors. A `mesh_joint` effect names two
`(plugin, member, socket, incarnation, shape_revision)` endpoints; the native
joint resolves them at `SimStep::Joints`. Missing members can wait up to
600 fixed ticks. A stale endpoint fails immediately unless its exact new
incarnation and revision are in the pending mesh batch. In that case the
fixed step retries the new joint after mesh sync. Only the last command
for each joint can create a solver link. Adding a joint that disables
contacts or changing its collision rule marks one collider changed so
Rapier reevaluates an existing touching pair. Motor changes and shape-only
edits preserve the joint entity and member body. `publish_fixed_joints` runs after
`PhysicsSet::Writeback` and publishes angle or travel, speed, force and torque to
`world.mesh_joint`. `publish_fixed_poses` publishes the fixed pose and collider
generation to `world.mesh_pose` before post-physics plugin hooks. Removing or
replacing a member drops its installed joints, and old endpoints never rebind.

Native plugins can opt a dynamic member into explicit mass properties with
a version 1 `mesh_mass` effect. Bind with `after_tick=0` immediately after
its fresh mesh. Later changes require the installed incarnation, geometry,
next material revision and the last accepted fixed tick. Mesh order is
preserved through `SimStep::Joints` before the next Rapier solve, including
when several fixed steps run in one frame. The existing collider receives
one replacement mass, local COM and symmetric local inertia at that COM
(`xx yy zz xy xz yz`, kg m²), together with world linear and angular
velocities. A request to `world.mesh_installation` with `material:true`
reports the installed revision only after validating the actual parent's
mass, COM and full inertia. Rapier's f32 inverse mass must match exactly.
The COM tolerance is 1e-5 m and the tensor tolerance is 1e-4 of its largest
absolute entry. A load wakes a sleeping body and refreshes its contact
anchors because Rapier stores them relative to the COM.

The [VOXEL tank](plugins.md) models an attached point load inside a dry
uniform cuboid. The source is an external injector at the bearing. At
event time add the signed parcel momentum to linear momentum and its
moment about the new centre to angular momentum. Solve the full tensor
for spin. An outgoing parcel takes the velocity of the rotating bearing.
`work_j` is signed parcel kinetic energy at the boundary and
`dissipated_j` is the inelastic intake loss, reported separately from
the game's heat inventory. Subsequent gravity, contacts and supports
run in the ordinary solver. Inventory is integer, projection uses f64
and the live solver uses f32. Transfers below the solver's mass resolution
are refused. Linked rooms, moving-source reactions, slosh, buoyancy from
the parcel and deterministic rollback of this solver are unsupported.
For a [carried field cell](materials.md#carried-water) the host reads the
inverse mass at both solves. The signed change in kg must agree with
`(after - before) * grams_per_drop / 1000` within four f32 epsilons
times the larger total body mass. The change must itself exceed this
tolerance. A tiny last partial transfer can therefore fail. Choose a
drop size that the heaviest body can resolve.

Run `cargo test --locked -p blockloom-runtime --lib voxel_integration_tests::material`
to check installed properties, point velocities, momentum about two
origins, energy, support and custody across a rotating split and restore.
The rotating fixture limits point velocity error to 1e-5 m/s. Per kg
of moving mass including the exchanged parcel, it requires linear and
angular momentum errors below 2e-5 m/s and 2e-4 m²/s and a kinetic
energy residual below 2e-4 J/kg. It checks the installed twist before
Rapier's gyroscopic step. The support fixture compares the same sleeping
beam with and without an off-centre intake and inspects solver contacts.

A slider constrains the two sockets to translate along their common axis.
For each end, the runtime looks up its actual contact pairs. A contact
can support the member if it has a positive upward impulse, a separation
of at most 0.005 world units and a current collider in the same plugin.
The strongest upward load wins. The result carries the contact in world
and support-local coordinates, the world normal pointing into the supported
member, the impulse and the support's identity and collider generation.
The local point follows a rotating deck. A predicted target or a side wall
alone cannot supply a planted foot.

In VOXEL, adding a socket and editing a board advance the shape revision
separately. The lift tests check that the board edit keeps the same native
body and joint. Repeated pilot input refreshes the lease without restarting
the stall counter. A checkpoint parks that drive without resetting the
body's motion. Splitting either endpoint of a piloted joint revokes the
lease, even when the driver sits on the member that stayed intact.
Changing draw visibility leaves the Rapier handles, collision and fixed pose
updates intact. The native VOXEL test `a_hidden_deck_moves` checks this
through a turn and return to view.

Integration: a buoyant body is sized by its colliders (`water/buoy.rs`
`collider_extents`), falling back to its Look, so it needs no Look. Fracture
shards keep the source collider's `CollisionGroups`, `SolverGroups`, friction and
restitution and share its body mass (`destruction.rs` `Sources`). A clone made
mid-run gets its Rigidbody, colliders and constraints through
`physics_install::install_actor` (fresh ids from `Actor::refresh_physics_ids`,
constraints appended with `constraints::install_more`); its mesh colliders and
CharacterController/Motor are not installed.

Physics Debug: `SceneView.physics` (`PhysicsDebug`: shapes, aabbs, contacts,
joints, axes; `PROTOCOL_VERSION` 30) switches Rapier's own debug renderer
(`physics_debug::sync`), off by default. The profiler gets
`physics/{bodies,active_bodies,sleeping_bodies,colliders,joints,step_ms}`.
The fixed systems share a per-world timer. It starts after gameplay logic
and before Rapier sync, then samples after writeback. The profiler smooths
the elapsed time with a weight of 0.1. The walker benchmark samples the
unsmoothed interval and the entire headless update separately.
The scene view has a box button that opens the panel.

Open: no joint gizmo editing, no ragdoll handoff from animation, collision streaming is not
separate from visual LOD, no single-step or fixture replay, no pair/contact
counts in the profiler, GPU paths not run here.

## Upgrade, samples and shipping (Phase 8)

Docs: `docs/physics.md` (creator guide), `docs/physics-api-coverage.md` (what
each surface does and what is open), `docs/physics-compatibility-ledger.md`.

Upgrading legacy `Body` actors: `physics-migration-preview [actorId]` previews
across every scene; `migrate-physics [actorId]` converts them (`Scene::migrate_physics`
or `migrate_actor_physics`) as one undo step and copies `project.blockloom` to
`.blockloom/backups/` first. A call with nothing to convert files no undo step
and no backup.

Samples: `blockloom_core::physics::sample::build` (`physics-playground`: player
preset, crates, rope pendulum, motor wheel, 3D door, snapping weld, trigger zone,
all components). `create-project ... sample=physics-playground` and the New
Project dialog's "Start from" use it. Tests: core (plans clean in both
dimensions, pack round trip), app (opens runnable), runtime (plays 240 ticks).

[Sluice yard](../sluice-yard.md) is a 3D sample in `physics/sample/sluice.rs`.
The host drives four kinematic actors from finite stores. The parcel is a
dynamic body. Only contact with its trigger can set the cargo flag. The
recipe and block controls live in the project. `tests/sluice_yard.rs`
compares the button and key paths after reopening the project, and the
sample's playmode test adds gravity, deck motion and trigger events.

`living.materials.terrain_supports` names unparented static Terrain actors
by ID. Where no window draws the world (the server every Play runs on,
headless Play and tests) `terrain::mount_grounds` gives every Terrain with
collision its stock Rapier heightfield, and its solid scatter, as children
when its actor spawns or its terrain changes. The rendered path builds its own
children as usual. Both paths use `terrain::ground_bundle` for sampling and
cutout cells. Empty height and hole references mean a flat, uncut surface. A
nonempty reference of a named support must load with the correct type and
stored identity before Play or Build; any other terrain falls back to flat. Sculpting
is an editor operation. The material field does not remesh a terrain.

Genre templates live in `physics/genres.rs` beside it and go through the same
`sample::build`; `sample::modes` says which dimensions each fits, and the dialog
offers only those. `platformer` (2D: platforms a jump apart, coins, a flag),
`top-down` (2D, no gravity: walls, gems, a guard gliding on a kinematic trigger
body who sends the player back and costs a life), `first-person` (3D: orbs,
stairs to a ledge, a door that glides open on the fourth orb) and `ui-puzzle`
(either: a 3x3 lights puzzle of `show button` blocks and `when ui clicked`
strands; `LIGHTS_SOLUTION` solves it). Pickups are triggers whose own strand
counts a global and deletes itself. `simulation::tests` walk the player into
each first pickup and click the puzzle solved; all four are corpus entries.
`vr-starter` (3D, `physics/vr_starter.rs`) is what a VR game starts from: a
first-person player with `VrPlayer` and `VrSticks`, grabbables on a table, a
popper that shoots, a frame to climb, and two `.blockui` screens (a comfort menu
on the left wrist, a sign). Shooting, climbing and scoring are its own blocks.
`vr-co-op` adds three more players to it over LAN, each a copy of the first with
a head and gloves of their own (`genres::add_guests`, shared with `lan-co-op`).
`third-person` is not: `go limp` starts each body at the bone pose last drawn,
so where the figure falls depends on frame timing.

Packs carry the whole `Project`, so physics settings, components, constraints
and cooked collision data ship in `game.pack` with no extra format.

## Doorways between turned rooms (study 027)

A 2D room's `room.doorway` links two edges by actor id, offset and width. The link
works both ways. `blockloom-core/src/physics/doorway.rs` builds the openings and
the rigid map between them. Plain openings in a shared frame need no extra physics.

Before Rapier syncs, `blockloom-runtime/src/doorways.rs` reads the live room bounds
and maps nearby solid fixed and kinematic colliders through each opening as
kinematic `DoorProxy` entities. A dynamic body stays whole in the room containing
its centre. While it straddles the opening, `OneWayHooks` clips solver contacts
using the anchor on the scenery, including on the first step. The local surface
counts inside the room and the proxy counts beyond the plane within the opening.
`dim2::track_contacts` reads the actual manifold but reports the source collider.
A stop and start on the same source in one tick cancel at handover.

Each tick checks the live openings and room bounds. A change rebuilds the
sorted links and their normals, which the contact hook uses for both anchor
tests. Sync reads Bevy's component columns in batches. For distant scenery
it checks the collider and body ids, scale override and change ticks for the
shape and both transforms. A different entity in the same row or a moved
opening forces a fresh bounds test. Only sources with live proxies keep the
full pose, scale, surface and filter cache. Moving bodies always use the
current velocity.
Dynamic colliders opt into clipping only while they reach through a lip.
This lets Rapier reuse ordinary contact manifolds elsewhere. The runtime preserves
hooks installed for one-way surfaces, layer overrides and depenetration limits.

While a body spans an opening, the Rapier 2D pipeline can join two flush supports
into one two-point constraint. It checks adjacent solver colors that each hold
one manifold, in a single solve group. The faces must be stationary, meet in
both world and body space, and have matching friction, zero bounce and no
conveyor velocity. The outer points carry the load. After the solve, each pair
gets its own endpoint impulse and warm start back. Both manifolds remain
available to events and queries. Other contacts use Rapier's ordinary solve.

### Dynamic contacts and joints

After backend sync, `doorways/dynamics.rs` compares the reach of dynamic
colliders on each side, including this tick's forward motion. A sweep along the
opening finds overlapping intervals. Parry builds each manifold in the first
room. The runtime reuses geometry when both shared shapes, relative pose and
prediction distance match. It checks filters, response, velocities and jambs
again every tick. Clipping the face to the jambs also handles wide boxes with
both contact points outside the opening.

Each contacting face holds one internal Rapier impulse joint for as long as the
pair touches. Losing the face, disabling a collider or changing a filter retires
the joint. The Rapier 2D patch in `patches/rapier2d` solves one or two unilateral
normal rows together with a shared friction limit. Impact travel and penetration
repair affect the biased pass. The unbiased pass uses the rebound speed.
Substep impulses add up to the load reported on the contact.

These rows participate in the same solver island as local contacts and authored
joints. For a mapped joint Rapier brings the second endpoint's pose, axis locks
and velocity into the first endpoint's frame for each solve, then rotates its
velocity back. Each room still integrates its own gravity. Anchors stay local
to their bodies. The mapping assumes the quarter turns of axis-aligned rooms.

`constraints::d2::map_joints` initializes a joint between linked rooms
and resolves automatic anchors in that shared frame. On crossing, each end
composes its turn into the joint's map. When the ends meet in one frame, the
ordinary solver path resumes. World anchors stay in the original frame.
Motor changes retain the map and reporters measure in the target frame.

The pair uses its real collider ids through the handover to ordinary Rapier
contacts. `ContactPayload.other_frame` carries the map when the sides differ.
`seen_by` and `grounded` use each actor's own points and directions. The shared
2D and 3D tracker streams active manifolds directly and emits stays in the
active map's pair order. Only ticks with transitions need sorting.

Linear prediction does not sweep rotating shapes. Triggers stay local. A joint
created across rooms takes the fewest links, breaking ties in room id order.
It keeps that route until one of its endpoints crosses an opening.

### Crossing and queries

After physics, a read-only pass finds crossings before fetching mutable poses
and velocities for those bodies. A dynamic or kinematic body whose centre
crosses inside the opening keeps its travel past the plane. The doorway maps
its pose and linear velocity. Angular speed and gravity scale stay unchanged.
The body falls along world gravity in its new room. Both pose samples and
Rapier's query bounds move immediately.
On a client following a server, `follow_crossings` also resets the previous
pose on a change of room, even if several server ticks arrived together.

Queries and controller sweeps ignore proxies. Rays continue through up to two openings, reporting the surface point and normal
in the hit room and distance and fraction along the whole ray. They also test
the part of a straddling body that protrudes into the ray's room.

Overlaps, shape casts and closest-point queries made on one side also test
protruding dynamic bodies. Rapier's filtered broad phase finds candidates
at the opposite lip. The narrow phase uses the original shape in the
asker's frame and accepts witnesses inside the opening. A cast or projection
competes with local hits by distance. The result keeps the source collider id.
The [Doorways template](2d.md) exercises both directions with two paddles.

`simulation::tests::doorways` exercises the headless player. The separate
`blockloom-physics-probes/tests/doorway.rs` comparison uses mapped gravity to hold
the turned run to a shared-frame control. The release test enforces the 1.15
ratio against both a single floor and the shared-frame straddle. It times raw
Rapier with the crate awake, excluding Bevy proxy sync and contact tracking.
In 2D, query shapes do not split across rooms and the camera shows both
tracks in their authored positions. See [3D room faces](#3d-room-faces)
for live views through openings.

The probe knows its fixed slabs at construction. It rejects fully hidden slabs
in the pair filter, clips moving and partial faces per point, and lets Rapier
recycle valid contacts within 0.001 unit. The same settings apply to all three
timed scenes. The probe rotates scenes every 60 ticks to limit clock drift,
keeping five seeds, 600 ticks per seed and five rounds. A separate run checks
ownership, poses and event ticks against the original per-point clip with
independent floor constraints. The runtime keeps per-point clipping for live
geometry and bounded openings.

Run the following probes separately with the same profile and machine. The sync
probe measures the doorway sync system with 0, 128 and 1024 distant tiles.
The backend probe compares an awake crate on a split floor in one room with
the same crate supported across a turned opening. It runs the 2D Rapier backend
sync, step and writeback with doorway systems, joint mapping and pose recording.
It excludes contact reporting, the VM and drawing. Both floors use 0.5 friction
to limit lateral drift. The pair probe holds 1, 32 and 128 pairs still and awake.
It includes doorway sync, contact preparation, the Rapier step and crossing
checks. It excludes the VM, the rest of Bevy's backend sync and presentation.

```sh
cargo test --release -p blockloom-physics-probes --test doorway -- --test-threads=1 --nocapture
cargo test --release -p blockloom-runtime --lib doorway_sync_cost -- --ignored --nocapture
cargo test --release -p blockloom-runtime --lib doorway_backend_cost -- --ignored --nocapture
cargo test --release -p blockloom-runtime --lib doorway_pair_cost -- --ignored --nocapture
cargo test --release -p blockloom-physics-probes --test contact_cost -- --ignored --nocapture
```

### 3D room faces

Choose 3D and the Doorways template to try a wall-to-floor crossing.
The shell equivalent is `create-project name=Relay mode=ThreeD sample=doorways`.
Press D to push the crate through the hall's right wall and up the shaft.
Press A to pull back the teal paddle. S sends the crate back through the
floor, then W retracts the violet paddle for another pass. Both tracks use
zero gravity. The two paddles use ordinary glide blocks and kinematic bodies.
Press 2 to look through the hall wall, 3 to look back through the shaft
floor and 1 to return to the overview. The Camera actor switches views with
ordinary position and rotation blocks. The crate keeps moving between views.

Set `room.doorway_3d.to` to another room's actor id. One link works both ways.
The default opening is 2 m wide and 3 m high. The offsets are in metres from
each face centre, along positive world axes. Right and Left use Z and Y,
Front (+Z) and Back (-Z) use X and Y, and Top and Bottom use X and Z.
Both openings shrink to fit the smaller available dimensions before their
centres slide inside the faces. Leave a physical gap in the authored wall.

`physics/doorway3.rs` maps the outward normal to the inward normal and keeps
the two up directions aligned. Up is +Y on vertical walls and -Z on the
floor and ceiling. The third axis follows from the other two to preserve
handedness. A body crossing inside that rectangle keeps its remaining
travel, rotates its pose, linear velocity and angular velocity, then
continues under world gravity. A body crosses at most once per tick.

`blockloom-runtime/src/doorways3.rs` copies nearby fixed and kinematic solids
into the other room. Copies of fixed scenery stay fixed. A moving platform
has a position-driven kinematic copy. A spanning dynamic body uses one
opening at a time.

Both the authority and followers check room bounds and doorway settings
each tick. They only resolve and sort the links again when the inputs change.
Sync skips unchanged scenery outside the copy and trigger regions. A
stationary shape with one copy can reuse its placement. The body type,
surface and collision groups still update each tick. Each cached row checks
the collider, its parent, shape, scale and both transforms. Editing a link,
adding the first sensor or removing the last one clears the cache.
The `doorway_3d_sync_cost` probe times sync with 0, 128 and 1,024 distant boxes
and separately with 1, 32 and 128 room links.

`Hooks3` clips at the scenery anchor within the rectangle and uses the
original collider's layers and surface. Contacts keep the source id through
handover and map points, normals and relative velocities for each listener.
Queries and controller sweeps exclude the copies. Rays and casts of balls,
boxes and capsules follow up to two links and stop at the next opening.
A cast rotates the shape with the path and reports the total distance
travelled by its centre. The hit point and normal use the room the centre
was in at impact. A leading edge can touch a support through the opening
before the centre crosses.

Point, overlap and nearest-point queries can also find a protruding dynamic
body in the caller's room. This includes triggers when the query allows them.
An overlap can reach through the opening. A cast with no travel is an
overlap. Queries use the original collider's id, layer, trigger and
exclusion rules. The [renderer](rendering.md#doorway-meshes) draws the
part of a moving primitive past the opening in the destination room.
A [perspective camera](rendering.md#doorway-views) inside either room can
look through the opening. A head offset or camera boom that passes through
the rectangle places the eye in the opposite room. On a room change the
player camera maps its smoothing history and look direction into the new
frame, keeping the rig's pitch limits. Room confinement eases the wall
margin inside the opening. The eye uses the exit room's bounds and skips
the normal camera blend across the gap.

Trigger pairs use the original colliders on both sides. The runtime tests
the current shapes in one frame and clips partial overlaps to the opening
using the same face polygons as solid contacts. A trigger respects collision
groups and layers, ignores solver groups and never creates a joint. Crossing
while inside a trigger keeps the same pair until separation. Trigger checks
are discrete, so a body can pass through a thin zone between ticks.

For two dynamic bodies, `doorways3/dynamics.rs` projects swept bounds into
the opening after Rapier attaches colliders and applies impulses. Each
child sweeps around the body's centre of mass. For a spinning pair the
runtime advances by the separation divided by an upper bound on the
closing speed. This catches a tip that passes through a target between
two clear poses. The sweep assumes constant velocity over the tick,
includes contact skins and respects Rapier's rotation limit. Ordinary
linear motion uses speculative contacts.

Parry builds manifolds in the first room. The runtime clips each face to
the four opening edges and keeps up to four points spread over the face.
A persistent Rapier joint per manifold solves normal impulses and two
friction directions with a shared friction limit at each point. A swept
contact waits until its impact substep and uses both lever arms at the
predicted hit. Local contacts and other joints participate in the same
solve, so a stack can transmit a load through several openings. Sleeping
bodies wake when a support goes away or an opening they span changes.
The runtime reports one contact per collider pair and preserves it when
both bodies end up in one room.

3D constraints use the same shortest route and endpoint crossing rules as
2D. Rapier maps the second body's pose, velocities, locked axes and inertia
into the first room, then returns the solved velocities to the owning room.
Automatic anchors, motors, limits and joint reporters use the mapped frames.
Once the map is identity, the ordinary joint solver takes over.

When two stationary rectangular supports meet along a full edge, the solver
can use their four outer corners in one constraint. It returns the loads to
the original pairs before reporting contacts. Gaps, different friction,
bounce, conveyors or moving supports keep separate constraints. The pair
filter checks the opening and the surface on each active step. A full
four-point face can reuse its anchors within 0.00001 world units of drift.
A changed link, material, skin or collision filter forces a fresh check.

The raw 3D probe checks load sharing, pushes in both directions and a wall
behind the opening. It times an awake cube at five positions on a single
floor, a shared split floor and a turned split floor with a stationary
kinematic copy. The release gate allows 1.15 times either reference's
median step cost. It measures Rapier alone, excluding Bevy synchronization.

The runtime probes time synchronization alone, then measure the physics
schedule from sync through contact delivery. The floor comparison runs
with 0 and 1,024 distant boxes. A separate scene keeps 1, 16 or 64 pairs
awake across the opening. Run the probes on one test thread and compare
the same build profile.

```sh
cargo test --release -p blockloom-physics-probes --test doorway_3d -- --test-threads=1 --nocapture
cargo test -p blockloom-runtime --lib doorways3
cargo test -p blockloom-runtime --lib doorways3::view -- --ignored --test-threads=1
cargo test --release -p blockloom-runtime --lib doorways3::cost:: -- --ignored --test-threads=1 --nocapture
```

### Continuous 3D portals (study 455)

See the [native checks](physics-validation.md) for the reference
scenes, controls, calibration data and release measurement procedure.

The native pilot admits a single two-way link in a 3D scene. It uses the
existing Room pair, with an optional versioned `continuous` record on the
source. The rotation triples turn the two face bases about their own fitted
centres in world XYZ degrees. They do not rotate either room's bounds.
A coincident mouth can still turn a body. Leave a gap and author the actual
jambs as solid colliders. A finite rim test can deny a handoff but cannot
supply an impulse.

In the GPUI editor, set `BLOCKLOOM_PORTAL_LAB=1` at launch. Open a local
copy of a single-player 3D project. Stop Play. Add two Rooms in one scene
and position them before creating the pair.

1. Select the source Room and choose **Draft a pair** under **Continuous
   portal**. For an existing doorway use **Preview conversion**.
2. Select **Room B**. Choose the face and offsets on each side and set
   the opening width and height in metres. Leave both offset fields at
   zero for a centred opening.
3. Start with **Right** and **Left** faces, **Turn A** set to zero and
   **Turn B** set to 37 on Y. Check both opening centres and normals.
4. To add motion, enable **Move openings**. Each mouth travels in world
   space along the velocity vector and turns around the angular velocity
   vector. The two openings share a period. At 0% and 50% they pass
   through the rest pose in opposite directions. At 25% and 75% they
   reverse. Multiply a rate by 3/16 of the period to obtain the furthest
   offset from rest. A rate of 1 m/s over an eight-second period travels
   1.5 m each way. Check the four preview times and the space between them.
5. Choose **Apply pair**. Undo restores the previous pair in one step.
   **Edit pair** and **Remove pair** operate on the source Room. Removing
   a pair clears the link and keeps the Rooms. A draft expires if the
   project changes while it is open.

The ordinary schedule still uses Rapier's StepSimulation once. The editor
keeps both Rapier contexts for live 2D and 3D scene switches. It skips
the other dimension only while its context is empty, after processing
removals. A new body or collider in either context wakes that pipeline.

For an active pair, `doorways3/timeline.rs` controls that same step
between a single backend sync and writeback. All bodies share the clock.
Each interval starts with
the live owner poses, joint graph and clipped contact manifolds. The driver
checks the candidate trajectories before and after Rapier solves. Earlier
impact or transfer bounds shorten the interval and discard tentative physics
and contact messages. A joint correcting a pose can move nearly the same
distance on the retry. When the same pair rejects the shorter interval
and its predicted travel falls by less than half the expected amount,
the next trial lasts at most half as long. A cast only cuts time.
A new mapped impulse requires a manifold at the accepted pose.
After a solve, the next interval projects all
candidates again, including previously stationary bodies.

The clock sweeps pairs of participating dynamic bodies both inside one
room and across the opening. A gap inside Rapier's prediction range
can still be clear at the start of a step. Both routes hold off the
row until the gap reaches 0.1 mm after contact offsets. Both the sweep
and the manifold subtract the sending lip before rotating a distant
point. The solver keeps the measured gap for the first impulse.

The broad phase bounds both the free trajectory and the candidate
result from Rapier. Each shape's extent includes its skin and its
distance from the body pivot. A rotating child can reach a neighbour
even if its centre stays clear at both ends. Across a moving opening,
the bound also includes the translation and rotation of that opening.

Gameplay gets each accepted interval's changes in time order on the
next tick. Within an interval, replacing a collider by its image can
cancel a simultaneous stop and start. A real separation followed by a
new impact on a later interval produces both events, even if the pair
is touching again by writeback. Each Enter keeps the hit point and
relative velocity from its own interval. The impulse field still
reports the solver's total for that pair over the tick. Multiple
reports for one pair in one tick share that total.

A body made entirely of sensors crosses on the same clock. Its enabled
sensors must fit the aperture. A sensor mounted on a solid follows its
owner and does not enlarge the solid. For a curtain, triggers see the
exposed triangles in the sensor's room. A sensor that reaches past a
jamb can still see a strip of fabric inside the opening. A sensor
entirely behind a lintel cannot see through the wall.

The 3D Rapier patch pulls the second linear and angular rows into its owner's
basis before applying inverse mass and inertia. A signed permutation keeps
the diagonal fast path. A rotated translation lock generally cannot use it.
The pilot uses inelastic contacts, including local rows on participating
bodies. A single common pose and 32 projected Gauss-Seidel iterations
precede motion. There is no post-integration relaxation pass on the new
pose. Local and mapped rows use the same stiff contact law (1 MHz) and
fresh witnesses on each segment. These settings are scoped to the pilot's
fixed step and restored before returning to Bevy. The solver suppresses a normal
with no effective mobility instead of amplifying roundoff. A full rotation
lock survives transfer. A partial world-axis lock blocks transfer because
the resulting tilted lock cannot be represented by Rapier's axis flags.

One actor has one Rapier body. The accepted event changes its pose, twist,
broad-phase placement and joint route, retaining entity and collider handles.
The remainder uses world gravity in the receiving room. The controller and
presentation read the same crossing receipt. The pilot permits one crossing
per body per fixed tick. Unsupported sweeps, a second transfer or exhausting
the event budget stop the context at its accepted prefix. In integrated Play the
same tick carries the reason to the Run log and pauses the client.
Restart after editing attachments. Dynamic mounts, self-images and
arbitrary topology are outside this contract.

For moving openings the two mouth poses and twists come from the same
bounded shuttle at absolute simulation time. The transfer rotates the
incoming COM velocity relative to the sending surface and adds the
receiving surface velocity at the mapped COM. It does the same for spin.
The camera and the capsule use the accepted pivot time. The rider samples
its support velocity at the foot, even when the deck crossed first.
Jumping releases the foot at the start of the tick. The rider gets
the initial point velocity, including the deck's spin, any belt speed
and the motion of the opening. The deck can finish its turn while the
rider is airborne. A step off an edge instead uses the last supported
velocity at the end of the carry.

The capsule can launch into a different gravity direction at a static
or moving opening. The controller splits the flight at the plane, maps the
instantaneous velocity and integrates the remainder under world gravity.
A deck that becomes a wall can release a rider after a support check at
the lip. The capsule retains its orientation through the turn. A high
launch can leave both room boxes. The trajectory still follows world
gravity through its apex and back into the receiving room. Landing
cancels the inward component of the total velocity relative to the deck.
Only the tangential part of a spent external push can survive into the
next jump. Grounding uses the new floor normal. A moving opening checks
the ballistic arc and the solver chords against the rim. Both rooms can
block a transfer. The motor stops an obstructed gravity turn before
changing rooms.

At a fixed opening or on a straight leg of a sliding pair, a translating
deck may become a walkable ramp.
The controller compares the transformed floor normal with world up
and applies the authored slope limit. Contact with the same plane
of a convex deck at both ends certifies the ride. Either end may
cross first. When the deck is in the other room its velocity includes
the difference between the two mouth velocities in the rider's frame.
Jump clear before the gravity turn if an opening is accelerating or
rotating, the deck is turning in place or the new slope exceeds the limit.

Kinematic bodies sample the pivot speed over each complete motion leg.
Rapier gets the COM velocity, spin and exact target pose together, even
when an event splits off only the last fraction of a microsecond.
The collision image starts at the last accepted pose, even when the
target is beyond a jamb. Offset colliders follow the pivot's arc.
A separated point on a driven collider or moving image waits for
the sweep. A predicted collision along the current tangent could
otherwise push a neighbour before the curved path reaches it.
At transfer the same image represents the trailing cap on the sending
side. Controllers can push the fabric. It cannot act as a walkable platform.

Local casts stay in the room containing the Rapier manifold. Cross-room
casts factor out the motion of each opening. A bound on the COM
chord and angular travel splits curved sweeps, and the original motions
refine the time of contact. A spinning body follows the same angular
arc about its COM in Parry's sweep and Rapier's position step.
For a rotating pair the cast adds both contact offsets to one sphere,
capsule or box. A new impulse still requires the original shapes' contact
manifold at that time. The first witness survives later unloaded
rows. Scenery images take the instantaneous mapped velocity at each
segment start. Only these massless images follow the map to the end of
the interval. Remote dynamic bodies receive their own impulses directly.

The drive can supply or absorb energy. Each crossing records the change
in kinetic energy in joules. Each accepted interval adds the drive work
at the actual contact points and the work of the mapped joint rows to
separate totals. A joint follows its original route until an endpoint
crosses. Its motor can also supply power independent of the portal.
The event clock keeps a motor driving against a stop awake. A powered
hinge has a single signed limit row. Inside its range the angle left
to each stop divided by the trial duration bounds the relative speed.
The row includes the mapped velocity and charges only the reaction
needed when one of those speeds would be exceeded. An inactive
stop or motor has zero load even when Rapier still holds its warm start
value. A powered plugin socket stays in its own room. Both
socket paths must remain inside the moving rectangle for the full step.

The native fixtures use metres, seconds and kilograms. The single-row
velocity budget is 0.0001 m/s, the coupled budget 0.01 m/s and the support
position budget 1 mm. The clock refines to 1 microsecond and 0.1 mm of
surface travel. Compare against a single unfolded scene, including a
separating far contact, a second impact acquired during the step, a locked
crate, an off-centre strike and a solid jamb.

```sh
cargo test --locked -p blockloom-physics-probes --test portal_rows
cargo test --locked -p blockloom-runtime --lib doorways3
just portal-lab /tmp/portal-lab
target/debug/blockloom-runtime --play /tmp/portal-lab/relay/game.pack
target/debug/blockloom-runtime --play /tmp/portal-lab/rider/game.pack
target/debug/blockloom-runtime --play /tmp/portal-lab/sweep/game.pack
target/debug/blockloom-runtime --play /tmp/portal-lab/banner/game.pack
```

Choose a fresh directory for the example. In the relay press D to push
the 2 kg crate against the 1 kg cargo through a 37 degree turn. A retracts
the paddle. S returns the crates and W retracts the second paddle. Allow
three seconds per move. Keys 1, 2 and 3 switch views. In the rider scene,
press E and leave the movement keys released for a timed deck launch.
Walk backwards with S until back on the deck and press Q to ride home.
Each pack has an editable project in the same directory.

In **Shuttle catch**, watch the teal gate sweep over a stationary 2 kg
orb. The orb emerges at the violet mouth at 2 m/s and hits the coral
catcher. H holds the next catch while the gate keeps moving. R enables
the next return pulse. Keys 1, 2 and 3 show the overview, gate and
catcher. The eight-second cycle repeats without input.

The orb's contact script arms a single return impulse.
On the reverse crossing the moving mouth cancels the orb's velocity.
The two transfers add and remove 4 J respectively. Only the decorative
frame follows a block animation. The room's prescribed motion drives
physics, and the native test compares the frame and lip every tick.

In **Banner run**, click the Game view to focus it. E sends the pennant through the opening on its rail.
A probe loads the cloth as the player jumps from the braking deck. Wait
for the landing. Hold S for about half a second to step back onto the deck.
Release S and press Q to ride home and retract the rail. To replay all
four packs with the native physics assertions, run

```sh
BLOCKLOOM_PORTAL_FIXTURES=/tmp/portal-lab cargo test --locked -p blockloom-runtime --lib portal_lab -- --ignored --test-threads=1
```

The banner tests include a full cycle under load. The hem swings out
while the opening slides back. A rail that clears the rim at launch
can still put the last triangle against the jamb. To check a round
trip starting on every tick of the eight-second shuttle, run

```sh
BLOCKLOOM_BANNER_PHASES=all BLOCKLOOM_PORTAL_FIXTURES=/tmp/portal-lab cargo test --locked --release -p blockloom-runtime --lib a_banner_launch -- --ignored --test-threads=1 --nocapture
```

### Authored fabric (studies 451 and 455)

For the native single-player pilot, run the matching GPUI editor with
`BLOCKLOOM_PORTAL_LAB=1`. Stop Play. Select an unparented 3D actor with
unit scale and no physics. Add **Curtain**. Its position marks the top
centre, local X runs across the sheet and negative local Y runs down it.
The curtain replaces the actor's Look during Play. Removing the curtain
restores that Look. A new sheet is 0.95 m square with ten rows and ten
columns, mass per area 0.35 kg/m² and a 5 mm collision margin.

Paint or erase pins by dragging across the lattice, or move the cursor
with the arrow keys and press Space. Choose World or an unscaled actor
in this scene. The pin group binds at rest in the chosen frame. Apply
saves the whole recipe as one undoable change. If the grid changes,
restore the old resolution to recover the brush selection or choose a
new pin layout. Make a project copy before using the pilot. A cloth
project needs physics schema 3 and at least game pack 8. Older players
reject it. Projects without these components keep their old formats.

The authored data is a rest grid, material parameters and particle IDs.
Index `column * rows + row` identifies a material point. Each instance
has one Rapier soft body with the same alternating triangle diagonals,
one set of structural, shear and bending springs and one cluster frame.
Pinned particles follow prescribed motion. Rapier gets each socket's
point velocity in material coordinates and its exact end position.
The previous accepted socket pose survives a script edit. An offset
pin follows the rotating arm, even when its chord misses a wall.
The maximum arc deviation also bounds its contribution to a face or
edge sweep against the rim or a second sheet.
Runtime sockets follow particle ID order. The saved recipe keeps the
creator's pin order. Pins on a dynamic actor use
Rapier's two-way attachment rows at the actor's local sockets. A stale
socket stops that binding, including its drawing on the local client.
Reset constructs fresh particles from the authored rest grid.

The scene can run at 30 through 120 Hz. Fabric uses the rigid event
clock with intervals of at most 1/120 s. The narrowest grid spacing
sets the spring frequency. With 32 solver iterations the canvas uses
at most 1.5 natural cycles per interval. A 14 by 14 sheet 9.1 cm wide
needs eleven intervals at 120 Hz and 44 at 30 Hz. The stiffest sheet
sets the limit for every participant, including moving sockets. The
editor and the player reject a grid that needs more than 48 intervals
before accounting for collisions. The editor repeats that check when
you change the fixed rate or remove Physics to restore the default rate.
A sweep or a retry can use up the remaining budget during Play.

Collision layers apply to the material. Rays, casts, overlaps and
closest-point queries use the refitted triangle meshes. Give each
query a start point in the room being probed. Hits on the two halves
report the same actor and collider ID. Each actor owns one grid and
one set of pin targets. Edit the pin layout with Play stopped.

Rapier multiplies the cached spring forces by the next interval length
and applies the impulses across the whole lattice before relaxing its
first row. A very short interval contributes less to the estimate of
the next load. At rest we check both the measured
pin impulse per second and the tension inferred from spring extension
against the weight of the unpinned particles.

The event clock owns subdivision.
Rapier's extra impact steps depend on particle speed in the storage
frame, which can change when a stationary sheet is seen through a moving
opening. The pilot disables those extra steps. The admission test checks
the swept material faces against spheres, boxes and capsules, including
strikes that miss every vertex. Only Rapier resolves contact. Start with
clearance. A pin forced through solid scenery cannot yield. Two pinned
vertices also constrain their shared edge. Three constrain the entire face.
A prescribed obstacle cannot cross any of these features, even if it
misses every vertex. The same check protects two prescribed hems. Separate
the paths or edit the collision layers. The pilot does not model self-contact,
cutting, tearing or player support. A folded sheet can pass through itself.

For a continuous doorway, the rest grid stays in its original room's
coordinates. Both contact meshes bind directly to those same particles.
The rigid owner selects the contact frame. Rapier evaluates the
barycentric point and its velocity there and rotates each impulse back
to the particles. A projected point behind the wall is eligible only
within the finite opening. The cut applies to the triangle witnesses and
to Rapier's additional predictive vertex contacts. The contact thickness
stays on the mesh. This keeps
the friction lever arm on the rigid surface even when a handoff reverses
the collider order. A second sheet can press on the first through a single
pair of collision meshes. Vertex-face and edge-edge rows act on the two
original lattices. When a dynamic pin owner crosses, the original anchor
and material index stay bound. A new frame for the attachment takes
effect on the next interval, including any remainder of this tick.

The clock checks the swept faces and thickness at the rim through the
end of each accepted interval. When the relative motion of the two
openings or the direction of the forces changes a particle's equations,
the clock splits at the particle crossing. Two openings can move together
without changing the map. A trial can move a spring enough to change
its own crossing time. For repeated estimates of the same particle
crossing or successive surface cuts, the driver compares the time
discarded on each trial. If the cut lies in the last quarter and the
discarded time has failed to halve, the driver bisects and checks again.
A crossing counts at the endpoint only within one microsecond and
0.25 micrometres of remaining travel. The full rim test still runs.
A running jump can drive several rows of cloth through an opening
in one tick. Each trial starts against a budget of 48 steps. After the
world advances, the clock groups the retries that located cloth contacts
and crossings with the interval they resolved. If any particle actually
changed rooms, that interval is counted separately. A stalled solve
gets no extra steps. The clock stops at 96 accepted intervals or 192
attempts in total. Camera history can hold every accepted pose.
In the far room, the sampled endpoint
maps give the inertial flight chord, including gravity, wind and damping.
Rapier solves the springs, contacts and sockets at one pose. Before the
mesh refit the clock maps the solved displacement into the end frame.
The velocity conversion includes the impulse and the exit frame velocity
at the solved endpoint. Once a free sheet has completely emerged, the
casts use the receiving room as their inertial frame.
Crossing energy, frame work, contact loads and socket loads are recorded
only for accepted intervals. Render cuts use the camera's sampled opening,
the material UVs and the same interpolated particle positions on each side.

```sh
just cloth-lab /tmp/canvas
target/debug/blockloom-runtime --play /tmp/canvas/game.pack
just ribbon-lab /tmp/ribbon
target/debug/blockloom-runtime --play /tmp/ribbon/game.pack
just ribbon-shuttle /tmp/shuttle
target/debug/blockloom-runtime --play /tmp/shuttle/game.pack
```

Each recipe creates a fresh directory with an editable project and its
pack. In **Canvas test**, P presses the orange ball into the left sheet,
W withdraws it, M moves the left rail and R restores the starting
positions. The second sheet is the control. Keys 1 through 4 change the
camera. N and D switch the lighting.

In **Ribbon test**, F feeds the curtain through a right-angle opening.
P presses from the far room. W withdraws the probe. B brings the sheet
back and R returns home. Use 1 for both rooms, 2 and 3 for the entry,
4 and 5 for the exit, and 6 to see the contact from the side.

**Ribbon shuttle** uses the same controls. The violet opening moves
sideways and turns about its vertical axis. Press F, wait for the feed
to finish, then press P. Leave the probe engaged for eight seconds to
see the tension change over a complete cycle. Press W and then B.
The overhead guide follows a block animation. The room owns the motion
used for contacts, transfers and rendering.

#### Native timing checks

Run each release probe on an idle machine. Choose new directories for
the player scenes and results. The headless probe measures 3D sync
through writeback, the entire tick and CPU mesh updates separately.
It counts rewritten attributes and samples process memory on Linux.
The windowed probe uses a live display and the native frame profiler.
Compare the moving rail alone, fixed panels, kinematic panels and 6, 10
and 14 particles per side. Each run uses 1, 10 and 50 instances.
The script sets `BLOCKLOOM_PROFILE_CLOTH=1`. The render schedule counts
the packed vertex and index data submitted for each changed cloth mesh,
including both sides of a split. Unchanged frames contribute zero bytes.
These counts exclude allocator padding, mesh metadata and GPU copies
from slab growth. Peak RSS covers the entire player process on Linux.

```sh
cargo test --locked --release -p blockloom-runtime --lib ordinary_curtain::cost -- --ignored --test-threads=1 --nocapture
cargo test --locked --release -p blockloom-runtime --lib doorways3::cost -- --ignored --test-threads=1 --nocapture
cargo run --locked -p blockloom-core --example cloth_lab -- /tmp/loads --loads
BLOCKLOOM_CLOTH_LOADS=/tmp/loads cargo test --locked --release -p blockloom-runtime --lib ordinary_curtain::loads -- --ignored --test-threads=1
cargo build --locked --release -p blockloom-runtime --bin blockloom-runtime
python3 scripts/cloth-perf.py /tmp/loads /tmp/results --player target/release/blockloom-runtime
```

Use `--direct` for local simulation in the render process. With an
integrated server the frame profiler samples the client. Use the
headless physics probe for the cost of the authoritative solve.
