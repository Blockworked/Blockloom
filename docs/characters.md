# Characters that see, remember, work and queue

What a character knows and does without scripts of its own: a **Brain** for
senses and steering, **approach** blocks for getting somewhere and knowing it,
**Job spots** for sharing work, and **Narrow passages** for doorways.
[characters.md](architecture/characters.md) has how it works inside.

## A third-person adventure

Start from the **Third person** sample (3D only) or apply the **Third person
(3D)** player preset to an actor with `apply-player-preset actorId=Player
preset=third-person-3d` in the shell or MCP. A dynamic Rigidbody or a legacy
Body on that actor needs `convert=true`; without it the preset refuses rather
than replacing the other movement owner.

The preset gives a player everything it needs in one undoable step:

- A capsule visual, only when the actor has none; existing art stays.
- **CharacterController** with a 0.5 m radius, 2 m height, 45 degree slope
  limit, 0.3 m step offset and 0.08 m skin width.
- **CharacterMotor** with **Driven by** Player, **Move space** Camera, walk
  5 m/s, sprint 8 m/s, crouch 2.5 m/s, ground acceleration 50 metres per second
  squared, braking 60 metres per second squared, air acceleration 15, air
  control 1, jump height 1.2 m with one jump and jump cut 0.5, 720 degrees a
  second turn speed, 0.1 s coyote time and jump buffer, 0.3 m ground snap,
  1 m crouch height, terminal speed 50 m/s and knockback drag 20.
- **Camera** with view Third person, offset `[0, 0.6, 0]`, distance 5 m, pitch
  15 degrees and field of view 75 degrees.
- **PlayerCamera** with **Look input** on, sensitivity 0.12 degrees a mouse
  count, stick speed 180 degrees a second, pitch limits -80 to 80 degrees,
  **Invert Y** off, `turn_body` off, no smoothing, **Avoid walls** on with a
  0.25 m **Lens radius** and 0.6 m **Closest**, and **Scroll zoom** on from
  2 to 12 m at speed 1. **Eye follows crouch** is on for first person.
- The standard actions **Move**, **Look**, **Jump**, **Sprint**, **Crouch**
  and **Interact** wherever they are missing. Actions already present with
  those names keep their bindings.

`PlayerCamera` configures the actor's own `Camera` and never adds one. The
preset puts both on the player (replacing any already there) and removes
`Camera` from every other actor, because a scene has one world camera. In the
built-in **Third person** sample the same player uses
`assets/models/human.glb`, a Locomotion blend over the motor's walk and sprint
speeds, foot and head IK and a ragdoll. Its own blocks count the animation's
`step` markers, look at the boulder, and go limp for 2 seconds then get up on
contact with it; they do not drive walking.

### Movement

On the preset's default actions, Move uses WASD, the arrow keys, the D-pad or
the left stick; Jump uses Space or gamepad south; Sprint uses Shift or
left-stick click; Crouch uses Ctrl, C or gamepad east; and Interact uses E or
gamepad west. `PlayerCamera` reads mouse motion while the pointer is locked
and the right-stick axes (`rightstickx`, `rightsticky`) directly.

- Move is a Vector2 with a 0.15 dead zone and normalized output. With **Move
  space** Camera, its direction turns with the world camera's yaw, so up
  walks away from the camera.
- CharacterMotor accelerates toward the intent at 50 metres per second squared
  on the ground, brakes at 60 metres per second squared when nothing is asked,
  and caps speed at the current top speed: walk 5 m/s, sprint 8 m/s while
  Sprint is held, or crouch 2.5 m/s while crouched. In the air it steers at
  air acceleration times air control (15 metres per second squared with the
  preset) and does not brake. It turns the body toward horizontal travel at
  turn speed (720 degrees a second).
- Jump buffers for 0.1 s and is allowed for 0.1 s (coyote time) after leaving
  a floor. The preset gives one jump of 1.2 m; releasing Jump while rising
  scales the remaining upward speed by 0.5. CharacterController sweeps the
  capsule, slides along walls, and will not climb slopes past 45 degrees;
  closed solid doors block it, while triggers never do.

Interact is available for game logic; the preset does not use it itself.

For an actor moved by blocks or scripts instead of player input, set the
motor's **Driven by** to Script (or Ai for a Brain) and submit the intent
yourself. Player-owned motors are filled from actions every fixed tick, so a
script's steer on one is replaced. With **Move space** Camera, the vector is
still relative to camera yaw; World uses world axes and Actor turns with the
actor:

```
WHEN RUN
  forever
    motor steer x: 0 y: 0 z: -1
```

```rust
use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    me.motor_steer(0.0, 0.0, -1.0);
}

blockloom::export!(tick = tick);
```

Use `motor jump`, `motor let go of jump`, `motor start sprinting`, `motor stop
sprinting`, `motor start crouching`, `motor stop crouching`, `motor push` and
`motor stop` for the other actions. In Rust they are `me.motor_jump()`,
`me.motor_release_jump()`, `me.motor_sprint(on)`, `me.motor_crouch(on)`,
`me.motor_push(x, y, z)` and `me.motor_stop()`. `motor push` adds knockback
that fades by the motor's drag. `set motor` with the dropdown set to `walk
speed (m/s)` and value 5, or `me.set_motor("walk speed", 5.0)`, changes a
setting for the run. The script names (the dropdown labels add units) are
`enabled`, `walk speed`, `sprint speed`, `crouch speed`, `acceleration`,
`braking`, `air acceleration`, `air control`, `turn speed`, `gravity scale`,
`terminal speed`, `jump height`, `max jumps`, `coyote time`, `jump buffer` and
`slide on steep`. Motor reporters such as `motor speed`
(`me.motor_number("speed")`) and `motor state` (`me.motor_text("state")`) read
its current state. A Character motor is optional for navigation; an approach
or Brain without one drives the CharacterController directly.

### Camera

The third-person `Camera` component gives the boom its geometry: `offset` is
the point it looks at in the actor's frame, `distance` and `pitch` place the
boom behind and above that point, and `fov` is vertical field of view.
`PlayerCamera` adds the controls:

- **Look input** turns the view from mouse motion while the pointer is locked
  and from the right-stick axes past a 0.1 dead zone. Yaw orbits the boom
  independently of body facing. In third person the stored pitch is the
  camera's elevation above the actor: looking up lowers it and looking down
  raises it, clamped to `min_pitch` and `max_pitch` (-80 to 80 degrees with
  the preset). `turn_body` only applies to first person; the preset leaves it
  off, and the motor turns the body toward travel.
- **Avoid walls** sweeps a ball of `collision_radius` from the look point
  along the boom, ignores the player and triggers, and pulls the eye in to
  the first solid hit but no closer than `min_distance`. **Scroll zoom**
  changes the boom within `zoom_min` and `zoom_max`, starting from
  `Camera.distance`.
- **Smoothing** eases the eye position over the given seconds; the view
  direction stays exact, so movement relative to the camera does not lag
  behind the screen.
- When a run starts, an enabled `PlayerCamera` with **Look input** on asks
  for pointer lock once. The `lock mouse` / `unlock mouse` block
  (`me.set_mouse_locked`) frees it for a menu and takes it back; `mouse
  locked?` (`me.mouse_locked()`) reads it. Mouse look only works while
  locked; right-stick look still works without the lock.

The `set my camera to` block (`me.set_camera_view(CameraView::ThirdPerson)`),
`set my camera pitch to` (`me.set_camera_pitch(degrees)`) and `set camera
field of view to` (`me.set_camera_fov(degrees)`) act on the actor's camera, or
on the world camera when the actor has none. The pitch block writes the
stored pitch clamped to -89 to 89 degrees; look input shares that stored pitch
and keeps it within `PlayerCamera`'s limits. In third person positive pitch
raises the camera above the actor. The field of view block clamps to 30 to 110
degrees. `Camera.pitch` is the starting elevation. To keep a fixed framing,
turn **Look input** off on `PlayerCamera`; the camera then follows the actor's
own heading without orbiting.

For example, a script can set the lens and release the pointer for a dialogue
or menu while the player camera stays attached:

```rust
use blockloom::*;

fn start(me: &Actor) {
    // Camera and PlayerCamera are on this actor; pick the adventure framing.
    me.set_camera_view(CameraView::ThirdPerson);
    me.set_camera_pitch(20.0);
    me.set_camera_fov(75.0);
}

fn tick(me: &Actor, _dt: f32) {
    // Interact releases the pointer PlayerCamera took at start; pressing it
    // again takes the pointer back.
    if me.action_pressed("Interact") {
        me.set_mouse_locked(!me.mouse_locked());
    }
}

blockloom::export!(start = start, tick = tick);
```

## Search where you last saw them

A Brain looks only when its tree uses **Sees target** or **Go to last seen**,
or when its **Go for** is **Nearest one in sight**. It sees its target when
it is within **Sight**, inside **View angle** (a full field of view in
degrees; 360 sees every way), and nothing solid stands between; range and
angle are measured across the movement plane and the sight ray ignores
triggers. A clear look stores the target's position and time. The memory lasts
**Remember for** seconds (default 10; 0 forgets at once) and the clock is the
Brains' own fixed-step tick, so pausing does not age it. A new clear look
replaces the remembered place. A mind starts over when the Brain's actor,
target setting or pick changes, or when the world is rebuilt.

A guard that chases, then searches, then gives up:

```
Selector
  Sequence
    Sees target
    Navigate
  Go to last seen
  Idle
```

Go to last seen walks to the remembered place while the memory lasts and
fails when nothing is remembered. It never reads where the target went since.
With a named target, Navigate walks to wherever that actor is now, seen or
not, so keep it behind Sees target.

`who the Brain of ... is after` and `does the Brain of ... see its target?`
read the current target and sight; `<reading> of the last sighting by ...`
reads the memory and `make ... forget its last sighting` clears it. The
sighting readings are `x`, `y`, `z` and `seconds`; `seconds` is -1 with
nothing remembered and the coordinates are 0 then. For a named target, a
failed sight ray, or a world whose physics has not stepped yet, does not count
the target as hidden, but no sighting is remembered from it.

Under **Go for**, **Nearest one in sight** picks among everyone the target
name fits: actors of that name in any case, clones included, and actors
carrying a custom component of that name. The Brain never picks itself. Only
actors within Sight and inside View angle are candidates; they are ordered by
distance (ties by id) and sight lines are checked until one is clear, so the
answer is the nearest one proved clear. More than 256 candidates, 24 blocked
candidates nearer than the first clear one, or a failed sight query picks
nobody that tick. The Inspector then shows `Unsure` with the reason and the
fix (shorten the sight range, or wait for physics), and `who the Brain of ...
is after` is empty. Give each sheep a component called `Sheep` and a wolf's
target can be `Sheep`.

## Go somewhere and know you got there

```
WHEN RUN
  approach Loom at speed 4 until within 1, for up to 10 seconds
  if have I arrived at Loom? then
    ...
```

The block waits until the walk is over. `is my approach over?` is false while
it walks and true before the first approach and after any end. `how my
approach went` is one of:

- **walking**, before the walk ends.
- **arrived**: physics left the walker within reach across the movement plane
  and, in 3D, with their vertical extents no more than 0.5 m apart. The step
  must be one this approach asked for and no other move may have moved the
  actor on that tick; a glide or direct move does not count. A walker that
  started within reach still takes one step of its own. A Pathfinder must also
  be standing at its route goal.
- **no route**: nowhere that can be walked to on the baked floor is within
  reach. On the flat map it ends at once. With a Pathfinder it ends once
  every way out has been seen and none leads there.
- **timed out**: the seconds ran out. Time spent waiting at a Narrow passage,
  or while another Brain step ranks above Go on with approach, still counts.
- **target gone**: the target left the world, or was replaced, after the
  approach began.
- **stopped**: `stop my approach` called it off. A new approach replaces the
  old walk and starts over as walking.

Before the first approach `how my approach went` is empty. Starting an
approach to a name that does not exist is an error in the run log, not a
walk. `have I arrived at Loom?` is true only when the latest approach was to
that actor and ended arrived; its argument must resolve to an actor, so use
`how my approach went` when the target may be gone.

Routes know the baked flat floor and solid static obstacles, not moving
bodies. A static wall that seals off the target gives no route. A closed door
that is kinematic, or otherwise not in the bake, is not no route: the walker
keeps pushing at it and runs out of time. A Character controller still stops
the capsule at the door physically. A walker off the baked floor, or on voxel
ground without a Pathfinder, has no floor to judge and steps straight at its
target until it arrives, times out, loses its target or is stopped. Reach is
measured in a straight line across the movement plane, so keep it smaller
than a wall is thick where the far side would otherwise count too.

Without a Go on with approach step, an approach moves the actor in place of
its Brain while it walks and the Brain's tree is not evaluated then. To let
the Brain interrupt it, put a **Go on with approach** step in the tree where
the errand ranks, say below the chase:

```
Selector
  Sequence
    Sees target
    Navigate
  Go on with approach
  Idle
```

Then the tree chooses between chasing and continuing the approach. The walk
pauses while another step ranks above it, and its timeout keeps counting.

Arrival and refusal in blocks:

```
WHEN RUN
  approach Gate at speed 4 until within 1.2, for up to 10 seconds
  if how my approach went = "arrived" then
    say "At the gate."
  else
    if how my approach went = "no route" then say "No path reaches the gate."
    if how my approach went = "timed out" then say "The walk took too long."
    if how my approach went = "target gone" then say "The gate is gone."
    if how my approach went = "stopped" then say "I stopped on the way."
```

In a Rust script the verb call only queues the walk and returns. Call it once
per errand and poll the reporters on later ticks; calling it every tick
replaces the walk and resets its timer. A read in the same tick still sees the
previous snapshot, so wait for a non-empty, finished result:

```rust
use blockloom::*;

fn start(me: &Actor) {
    me.approach("Gate", 4.0, 1.2, 10.0);
}

fn tick(me: &Actor, _dt: f32) {
    if me.data("reported") > 0.5 || me.approach_over() != Some(true) {
        return;
    }
    let result = me.approach_result().unwrap_or_default();
    if result.is_empty() || result == "walking" {
        return;
    }
    me.set_data("reported", 1.0);
    match result.as_str() {
        "arrived" => me.say("At the gate."),
        "no route" => me.say("No path reaches the gate."),
        "timed out" => me.say("The walk took too long."),
        "target gone" => me.say("The gate is gone."),
        "stopped" => me.say("I stopped on the way."),
        _ => {}
    }
}

blockloom::export!(start = start, tick = tick);
```

`me.stop_approach()` calls off a walk; it ends as stopped and can no longer
arrive. `me.arrived_at("Gate")` answers whether the latest approach was to
that actor and arrived, or `None` when the actor cannot be resolved.

## One worker at a time

Put a **Job spot** on the loom, the seat or the guard post and name its job.
An empty job uses the spot actor's name; jobs match without case. Then each
worker runs:

```
WHEN RUN
  forever
    ask for a weaving job with priority 0, waiting up to 30 seconds
    if job spot of myself is not empty then
      set claim to my job claim
      approach (job spot of myself) at speed 4 until within 1, for up to 15 seconds
      if have I arrived at (job spot of myself)? then
        wait 3 seconds
        finish my job under claim (claim)
        if did my last finish count? then ... pay out ...
      else
        make myself let go of its job
```

Free spots of the job go to asking workers in this order: highest priority
first, then whoever asked first, then id. Each worker takes its nearest free
spot (ties by id). Nobody is pushed off a spot, one worker holds one job at a
time, and asking for a different job releases the old one. A closed spot takes
nobody new while its holder keeps it.

A claim is the spot id with a grant number (`spot#n`), never reused in a run,
and it is good for one turn. `finish my job under claim` counts only while
that claim is still the worker's; leave the claim empty to mean whatever
claim it holds now. A finished job frees the spot once and, when **Message
when finished** is set, sends it to the spot actor once, so a `WHEN I RECEIVE`
hat there can count it:

```
WHEN I RECEIVE job done
  change cloth by 1
```

`did my last finish count?` is true only for an accepted finish, so a late or
repeated finish pays nothing. A worker that leaves the world or is replaced
lets go; a spot that leaves the world or is replaced drops its holder, who can
no longer finish under the old claim.

In a script, `me.claim_job("weaving", 0.0, 30.0)` queues the request and
returns; poll `me.job_answered()` on later ticks, read `me.job_spot("myself")`
and `me.my_claim()`, and finish with `me.finish_job(claim)`.
`job_answered` is true before a request and once it is resolved, false while
waiting; read `job_spot` to see whether it was granted. Check
`me.job_finished()` on a tick after the finish; a read in the same tick still
sees the old value. `me.release_job("myself")` gives up the spot or queue
place. Call the request once per errand; repeating it each tick resets the
wait time.

## Doorways

A doorway one body wide can wedge for good when two characters meet in it or
several reach it at once. Put a **Narrow passage** on an actor in the middle
of the opening, turned so its X runs across it. **Opening width** is the gap
across; **Kept clear** is the full length of the box through the opening,
with room on both sides to walk out into. A 3D world starts it at 1.5 by 4
metres; a 2D world at 80 by 240 pixels. Keep the length long enough for the
walk out at both ends.

One character goes through at a time: whoever has been waiting longest, with
simultaneous arrivals going to whichever is nearer. The rest are sent to
stand beside the opening on their own side, spaced clear of each other and of
whoever is walking out. Nobody new is let in while anyone else stands inside
the box, and a turn ends once its holder is out of the box and its route no
longer crosses the opening. A queued character keeps its place while it still
wants through; leaving the world or no longer wanting through drops it from
the queue. A holder's turn ends when it is out of the box with no route still
crossing the opening, or when it is gone. Time spent waiting counts towards an
approach's seconds. Wide doors don't need one.

## Floors and walls

For stairs, storeys, lifts or ground that changes in 3D, add a Pathfinder:
[finding-a-way.md](finding-a-way.md). Everyone else walks the scene's flat
map as follows.

Routes run on one flat plane: XZ in 3D, XY in 2D. The walkable boundary in 3D
is the largest static Plane; other static solids with a visual footprint are
holes inflated by the walker radius, and static triggers are never holes. In
2D the floor is the largest static rectangle that at least half the other
solid footprints overlap by count; a trigger rectangle skips that test. With
no such ground, routes use a padded box containing every solid. Footprints
ignore height, so a solid at any height blocks the flat map. Routes keep the
scene's walker radius off walls and holes.

The editor has no field for the walker radius. Pass the whole `navigation`
object to `set-navigation` in the shell or MCP, for example
`set-navigation navigation={"agent_radius":0.4}`; include any `areas` and
`links` you already use because the command replaces the object. The default
is 0.4, in metres in 3D and pixels in 2D: set it to about half the width of
what walks.

An actor with a Character controller has its route steps sent through the
controller. With a Character motor, `motor::walk` replaces the motor's intent
for the tick at the requested velocity, so the motor accelerates and brakes at
its own rates and caps at its current top speed (walk, sprint or crouch).
Walls, slopes past the controller's limit and closed solid doors hold the
capsule back. Without a motor the controller gets a Simple Move (with
gravity), or a plain Move in zero-gravity flat 2D. Without a Character
controller, a dynamic body is moved through its velocity and anything else by
its transform; links teleport either way.

## Script names

Each block verb has one typed Rust method on `me`, and the motor, camera and
mouse blocks map to the direct methods below. Calls that change the world
queue an effect and return, and a read in the same tick still sees the previous
snapshot, so statements marked wait above must be polled with their reporter
on a later tick. Script methods that take an actor accept an id, a name, or
`myself` for the running actor. Declared verb reporters return `Option`; a
missing actor or component answers `None` and logs an error.

| Block | Script method |
| --- | --- |
| `who the Brain of {actor} is after` | `brain_target(actor)` |
| `does the Brain of {actor} see its target?` | `brain_sees(actor)` |
| `{reading} of the last sighting by {actor}` | `last_seen(reading, actor)` |
| `make {actor} forget its last sighting` | `forget_last_seen(actor)` |
| `approach {target} at speed {speed} until within {within}, for up to {seconds} seconds` | `approach(target, speed, within, seconds)` |
| `stop my approach` | `stop_approach()` |
| `have I arrived at {target}?` | `arrived_at(target)` |
| `how my approach went` | `approach_result()` |
| `is my approach over?` | `approach_over()` |
| `ask for a {job} job with priority {priority}, waiting up to {seconds} seconds` | `claim_job(job, priority, seconds)` |
| `make {actor} let go of its job` | `release_job(actor)` |
| `finish my job under claim {claim}` | `finish_job(claim)` |
| `did my last finish count?` | `job_finished()` |
| `is my job request answered?` | `job_answered()` |
| `job spot of {actor}` | `job_spot(actor)` |
| `my job claim` | `my_claim()` |
| `actor {role} at {spot}` | `job_worker(role, spot)` |
| `motor steer` | `motor_steer(x, y, z)` |
| `motor jump` / `motor let go of jump` / `motor push` / `motor stop` | `motor_jump()` / `motor_release_jump()` / `motor_push(x, y, z)` / `motor_stop()` |
| `motor start sprinting` / `motor stop sprinting` / `motor start crouching` / `motor stop crouching` | `motor_sprint(on)` / `motor_crouch(on)` |
| `set motor {property} to {value}` | `set_motor(property, value)` |
| `motor {field}` number / text | `motor_number(field)` / `motor_text(field)` |
| `set my camera to` | `set_camera_view(view)` |
| `set my camera pitch to` / `set camera field of view to` | `set_camera_pitch(degrees)` / `set_camera_fov(degrees)` |
| `lock mouse` / `unlock mouse` / `mouse locked?` | `set_mouse_locked(locked)` / `mouse_locked()` |

`job_worker` takes `working` or `who last finished` as its role.

## See what they are up to

While a game plays in the editor, the Inspector's **While playing** card
shows the selected actor's rows, refreshed every 12 fixed ticks. Actors with
a Brain, Job spot, Narrow passage, Pathfinder, Moving deck or Crossing report
there when they have something to show:

- For a Brain, **Target** (name with in sight or not in sight, `Unsure` with
  the reason, or `Nobody`) and **Last seen** (who, where, how long ago and
  seconds left before it is forgotten).
- For an approach, **Approach**: walking to, arrived at, no route, timed out,
  target gone or stopped.
- For a job worker, **Job**: `Has <spot>`, or the job waited for with each
  spot's holder, free state or closed state. For a Job spot, **Worker**: its
  holder or `Nobody`.
- For a Narrow passage, **Through** (whose turn, or `Nobody`) and **Waiting**
  (the queue, or `Nobody`). A waiter also has a **Waiting** row saying whose
  turn it is through the passage (`Its turn through <passage>`).
- For a Pathfinder, **Way**; for a moving deck, **Aboard** and **In line**;
  for a Crossing, **Crossing** naming who is on it.

The card is editor-only: a built game and LAN guests do not show it. Blocks
and scripts read run state through the reporters above.

## Verification status

Checked against the code in this tree: `blockloom-core/src/ai/` (approach,
jobs, memory, passage, pick), `blockloom-runtime/src/ai/` (Brain tick,
approach, jobs, passages, inspector watch), `blockloom-core/src/physics/`
(controller, motor, presets), `blockloom-runtime/src/` (motor, player camera,
input sensors), `blockloom-core/src/verbs.rs` and `script/` (generated script
methods and typed prelude), and the sample builders (`physics/sample.rs`,
`sample/ways.rs`, `physics/genres.rs`). The built-in **Third person** sample
exercises the movement and camera preset; **Lift tower**, **Shifting ground**
and **Ferry crossing** exercise Pathfinder approaches and arrival.

Focused core checks run while updating this guide all passed:
`cargo test --locked -p blockloom-core --lib ai::` (15 tests),
`player_camera::` (12), `physics::motor::` (41), `physics::presets::` (9) and
`nav::` (41). The Rust examples follow the generated signatures in
`script/verbs_gen.rs` and the methods in `script/prelude.rs`; they were not
compiled here. The runtime AI suite, including its approach, passage, job and
inspector tests, was inspected but not run in this update. Not verified here:
a live editor Play session for input feel or pointer-lock behavior. No
built-in sample uses Brain, Job spot or Narrow passage; those features are
covered by the runtime AI tests and component definitions, not by a shipped
sample.
