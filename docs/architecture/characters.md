# Characters

Brains, approaches, jobs and narrow passages. The guide for people using them
is [characters.md](../characters.md). Rules that need no world are plain
types in `blockloom-core/src/ai/`, tested on their own; the systems that feed them
are in `blockloom-runtime/src/ai/`.

## Brains

`ai::BrainSpec` is the component and `BehaviorNode` its tree. `ai::tick`
(runtime, in the fixed step before the effects are read) evaluates each Brain
once and queues at most one `Effect::NavigateTo`. A failed branch's effects
are taken back.

- **Sight** (`Decision::sight`) is range, then field of view, then one ray
  that ignores triggers, at most once a tick. A query that fails, or a world
  whose physics hasn't stepped yet (`contact_ticks` 0), hides nobody but is
  never remembered.
- **Memory** (`ai/memory.rs`) is one `Sighting` per Brain, written only by a
  clear look. Its clock is the Brains' own tick count, so a pause
  doesn't age it. A mind starts over when the actor, the target or the pick
  changes, and on `WorldRebuilt`.
- **Picking** (`ai/pick.rs`): `TargetPick::Named` is the first match by id, as
  ever. `NearestVisible` sorts those in range and view by distance and id and
  looks until one is clear. Past `MAX_CANDIDATES` or `MAX_LOOKS`, or
  when a look fails, the answer is `Unsure` and it goes for nobody, rather
  than for one that may not be the nearest.

`sense::Sensors::npcs` (`ai::NpcSense`) is what blocks and scripts read. It
holds what the character knows, so a hidden target's place is not in it.

## Approaches

`runtime/src/ai/approach.rs` owns every walk started by the `approach` verb.
`drive` runs after the navmesh bake and before `SimStep::Common`: it takes the
verbs, picks a place to stand (`nav::stand_near`: on the baked floor, within
reach, reachable), and asks for one step a tick. It judges again when the
floor is rebaked or the target moves a quarter of the reach. `arrive` runs after
physics has written the poses, and is the only place a walk arrives: within reach in the
plane, vertical extents touching to 0.5 in 3D (`ai::approach::within`), and on
a step nothing else moved the actor on. A walker off the baked floor, or on
voxel ground, has no route to judge, so it walks at the target and only ends
by arriving or running out of time.

A Brain with a `BehaviorNode::Approach` step ranks the walk itself; without
one the approach takes the Brain's place while it lasts.

## Jobs

`ai/jobs.rs` holds the `Board`, the one writer of who has which `JobSpot`.
Orders of a tick settle together: what others called off, each worker's own
orders in turn, then free spots by priority, age and id, nearest spot first.
A claim is `spot#n`, with `n` never reused in a run. `runtime/src/ai/jobs.rs` feeds
it from the verbs and fires each accepted finish at the spot once as a message.

## Narrow passages

`ai/passage.rs` holds one `Gate` per `Passage` component. `runtime/src/ai/passage.rs`
runs last before `Common`, and rewrites the target of anyone whose route
goes through out of turn, so a Brain, an approach and `navigate to` queue
alike. A turn ends when its holder is out of the box and its route no longer
goes through. Nobody is let in while anyone else stands in the box.

It exists because of what `ai/tests/doorway.rs` measures: a pair head-on, and
four going the same way, never get through a 1.30 opening at 0.90 across, with
separation or without. With a passage, 20 crowds of eight all do in under ten
times what one takes alone.

## Walking

An actor with a Pathfinder is walked by [pathfinding.md](pathfinding.md). This is
for everyone else.

`world/effects.rs` turns `NavigateTo` into a step (`Walkers::step`: route, then
separation from the Brains nearby). `walk_controllers` does it for actors with
a CharacterController, before the motors: `motor::walk` puts the velocity in place
of the intent for one tick, and a controller without a motor gets a
`SimpleMove` (a plain move in a 2D world without gravity). `apply_common`
does it for the rest: a dynamic body through its velocity, anything else by
its transform. Links teleport in both.

`nav::build_mesh` bakes solid static looks; triggers block nobody. The floor
is described in the guide. `World.navigation.agent_radius` is how far
routes keep from walls.

## The editor

`runtime/src/ai/watch.rs` describes each character every 12 ticks as
`NpcStatus` rows (`Status::characters`), mirrored through `ServerTick` when
they change. LAN guests don't get them. The inspector's While playing card is
`sidebar/inspector/live.rs`.

Tests: `cargo test -p blockloom-core ai`, `cargo test -p blockloom-runtime ai::`.

## Optional Skill Lab

The native editor example in `blockloom-core/examples/skill_lab` generates
ordinary 2D workshop projects. Only the four mark and phase rows choose a
routine. The single helper strand is the only job requester, uses a nonempty
claim, waits on Approach and checks its captured ticket before release.
A separate station strand receives the board's directed finish message and
moves one parcel by changing its single global custody slot. This uses the
ordinary VM variable store, independent of living-world stock and fluid cells.
A fresh headless Play test observes both parties. It uses the diagnostic text
of the test verdict to return data. An error or missing trace invalidates the run.
