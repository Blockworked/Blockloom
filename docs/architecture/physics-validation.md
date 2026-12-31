# Continuous portal and cloth checks

These checks cover the native single-player pilot. Use the
[physics guide](physics.md#continuous-3d-portals-study-455) to try it.
Run from the repository root with the pinned toolchain. Use private copies
of projects for editor and player tests. Each generator creates a new directory.

## What the comparisons measure

| Fixture | Control | What must agree |
| --- | --- | --- |
| Two crates in separate rooms | The same bodies and colliders in one Rapier world, with both poses and twists rotated into it | Velocity, spin, kinetic energy, linear and angular momentum, active contacts |
| Finite mouth, moving arm and jamb | First roots from the analytic paths, including a child collider turning about its parent | First surface contact, admissible side, elapsed interval, post-impact displacement |
| Deck launch and landing | Displacement of the foot on the deck, the instantaneous surface velocity at takeoff and two ballistic legs | Landing position, velocity, support identity, one takeoff and one landing |
| Powered lift | Ordinary hinge, driven stop and reversal with the same mass and sockets | Anchor error, angle, speed, load and reaction at both stops |
| Hanging curtain | Weight of the mobile particles below the pins | Support impulse per second and tension derived from spring extension |
| Straddling ribbon | An independently simulated unsplit sheet with the same vertex and face order | Every particle, pin, load, strain, penetration and contact phase |
| Rendered seam | Unsplit mesh at the same presentation time | Boundary, winding, silhouette and material coordinates |

For fixed links, unfold positions with the inverse isometry. Rotate velocity
and spin back before comparing them. For moving links also subtract the
surface velocity at the actual contact or the centre of mass as appropriate.
The drive can do real work. Its contribution is accounted for separately
from gravity, dissipation, motor work and the energy of a crossing.

Each negative case checks the resulting state. For example, a moving plate
too wide for the opening must stop at the rim before it can load the fabric.
On a fixed plate spanning the same rim, the visible part can support fabric
and hidden contacts must carry zero impulse. Removing the manifold points
alone leaves predictive contacts at individual material vertices.

## Reproduce the native checks

```sh
just prepare-patched-deps
cargo test --locked --release -p blockloom-physics-probes \
  --test doorway_3d --test portal_rows --test cloth --test cloth_calibration \
  -- --include-ignored --test-threads=1 --nocapture
cargo test --locked --release -p blockloom-core --lib -- \
  physics::controller physics::motor physics::doorway3 physics::cloth
cargo test --locked --release -p blockloom-runtime --lib -- \
  doorways3 ordinary_curtain cloth:: plugin_joints:: --test-threads=1
```

The numerical experiments include schedules outside the shipped range.
For example, a 17 by 17 calibration sheet at 30 Hz with one solver step
reached 16.6% strain. Four steps reduced that to 2.38%. That sheet uses
area weights and a prescribed tensile stiffness. The authored recipe
uses a 6 to 14 point grid on each axis, uniform particle masses and a
pitch-dependent frequency. The runtime caps each accepted interval at
1/120 s or a shorter time dictated by the narrowest grid spacing.
The hanging-weight check measures the actual recipe in Play.

Use a native GPU with a working display for the following group. The tests
read the example packs and check the split meshes as well as
the simulation. Choose an empty working directory for the generated files.

```sh
lab=$(mktemp -d)
export BLOCKLOOM_PORTAL_FIXTURES="$lab/doors"
export BLOCKLOOM_CLOTH_FIXTURES="$lab/canvas"
export BLOCKLOOM_RIBBON_FIXTURES="$lab/ribbon"
export BLOCKLOOM_SHUTTLE_FIXTURES="$lab/shuttle"
export BLOCKLOOM_CLOTH_LOADS="$lab/loads"
export BLOCKLOOM_CLOTH_VIEWS="$lab/cloth-views"
export BLOCKLOOM_DOORWAY_VIEWS="$lab/door-views"
mkdir "$BLOCKLOOM_CLOTH_VIEWS" "$BLOCKLOOM_DOORWAY_VIEWS"
cargo run --locked --release -p blockloom-core --example portal_lab
cargo run --locked --release -p blockloom-core --example cloth_lab
cargo run --locked --release -p blockloom-core --example ribbon_lab
cargo run --locked --release -p blockloom-core --example ribbon_lab -- "$BLOCKLOOM_SHUTTLE_FIXTURES" --moving
cargo run --locked --release -p blockloom-core --example cloth_lab -- "$BLOCKLOOM_CLOTH_LOADS" --loads
cargo test --locked --release -p blockloom-runtime --lib -- \
  doorways3 ordinary_curtain cloth:: plugin_joints::voxel_integration_tests::portal \
  --include-ignored --skip doorways3::cost --skip ordinary_curtain::cost \
  --test-threads=1 --nocapture
```

## Compare rigid bodies before moving the opening

A 1 kg sphere hits the 1 by 0.8 by 0.6 m box at 2 m/s.
The box weighs 3 kg. Its axes turn 13 degrees independently of either
mouth. The strike is 0.20 m and 0.13 m from the face centre in local Y
and Z. Its principal moments about those axes are 0.34 and 0.41 kg m².
Calculate the normal impulse before running either scene.

```text
J = 2 / (1 + 1/3 + 0.13²/0.34 + 0.20²/0.41) = 1.350804 N s
box normal speed = J / 3 = 0.450268 m/s
box spin in its own axes = (0, 0.516484, -0.658929) rad/s
```

The `off_centre_impact` test checks those values, the reported contact
and the work on each body. It repeats the ordinary strike through three
openings with XYZ angles (17, 37, -11), (-23, 1, 45) and (0, -37, 0)
in degrees. Keep the single-contact differences below 0.0001 m/s and
0.0001 rad/s. The three-body test changes one mass to 64 kg. A contact
initially separating in one room can become loaded as a result of an
impulse in the other. Both rows must see the updated velocity.

A useful check for early impulses starts two crates 5 mm apart. Leave
them at rest for a tick. There must be no contact. Launch the 1 kg
crate at 1.25 m/s against the stationary 4 kg crate. Both must travel
at 0.25 m/s after a 1 N s impulse at 4 ms. In the native runs the
two first intervals lasted 4.000107 ms in one room and 3.999995 ms
across the opening. No actor changed rooms.

### Replay two crossings on the integrated server

Run the Study 467 boundary check on a native desktop build.

```sh
cargo test --locked -p blockloom-runtime --no-default-features --features dedicated --lib doorways3::multiplayer -- --test-threads=1 --include-ignored --nocapture
```

Each run builds a fresh VM and Rapier world. One starts from the authored
scene, one from the project saved, reopened and packed, and a third moves
the key press from tick 4 to tick 6. At 60 Hz the entrance sweeps over
the resting sphere at 103 ms. The key launches the second sphere at 1 m/s.
Solving for the intersection with the entrance at `x = -t` gives 112 ms
for the first two runs and 128.667 ms for the delayed launch. That moves
only the second crossing from tick 7 to tick 8. Host ticks start at 1,
while crossing receipts count completed steps starting at 0.

The exit rises at 0.2 m/s and turns at 20 degrees/s. The test checks
the velocity of the exit at the crossing point, the transformed spin,
the work added to both spheres and each accepted step's total duration.
It compares the two actors' pose updates, portal intervals and ordered
crossing anchors across the first two runs. One display samples between
the crossings. Another waits and consumes ticks 7 and 8 together. Both
must turn once per actor, keep physics on the authority and suppress
local motor preview while the link moves.

With the ignored comparison included, the harness launches 20 fresh
processes. Each records 12 steps for each of the three authorities.
All 720 records matched their respective controls on Linux x86-64.
The comparison reconstructs published poses across partial updates
and checks them against the current authority pose every step.
See [the native validation record](multiplayer-validation.md) for
the build and scope of this run.

This exercises a single-player integrated link. Multiplayer packaging
and both opt-in arena profiles must refuse this scene. Equality of the
observed fields on one machine does not qualify Rapier state for rollback
or cross-platform replay.

### Load the same VOXEL bearing in both rooms

The stock lift compares angle, speed, seating and motor load as the deck
strikes an obstacle, resumes after removal and drives into its stops.
The moving version adds a common slide and rolls one end at up to three
degrees per second. A separate accounting sums the drive torque impulse
times the angular velocity of the outlet. The result must agree with the work
reported by the clock. Both tests reject a stale socket and an attempt
to remove the voxel carrying the loaded bearing.

| Mount | Layout | Largest seat error (mm) | Mean torque at the obstacle (N m) |
| --- | --- | ---: | ---: |
| Fixed | Ordinary | 0.129 | 628317 |
| Fixed | Through the turn | 0.134 | 628318 |
| Moving | Ordinary | 0.152 | 575956 |
| Moving | Through the turn | 0.023 | 575953 |

During ticks 40 through 59 the moving link took 10052.29 J out of the system. The independent
prediction was 10052.28 J.

## What changed under load

A constant pin force alone can miss a spring error. With the first
solver sweep applying and relaxing each color in turn, the fine 14 by 14
grid supported the right weight but its extension implied nearly twice
that force. A loaded row had been relaxed before its neighbours supplied
their balancing impulses. The native clock now asks Rapier to apply the
cached distance impulses for the entire grid before relaxation.

For the default 0.95 m square, 0.35 kg/m² and gravity of 9.81 m/s², the
weight excludes the prescribed top row. A cut just below the pins sums the
vertical component of the structural, diagonal and bending spring forces
incident on that row. For an edge with one fixed endpoint the predicted
force is its free endpoint's mass times the squared angular frequency
times the extension. The test also accumulates the reaction impulses
directly from the solver over one second after settling for two seconds.

| Grid | Weight (N) | Reaction (N) | Extension estimate (N) | Peak absolute strain |
| --- | ---: | ---: | ---: | ---: |
| 6 by 6 | 2.58228 | 2.58228 | 2.58237 | 0.1370% |
| 10 by 10 | 2.78886 | 2.78886 | 2.78890 | 0.1574% |
| 14 by 14 | 2.87740 | 2.87740 | 2.87737 | 0.2294% |
| 6 by 14 | 2.87740 | 2.87740 | 2.87750 | 0.3021% |
| 14 by 6 | 2.58228 | 2.58228 | 2.58230 | 0.0278% |

The table uses 30 Hz. The same test covers 60 and 120 Hz. A separate
14-node chain with the first or last particle fixed has an analytical
extension of 1.398 mm. At equilibrium the test splits each subsequent
tick in two and checks both intervals. The shortest interval is 0.01%
of a tick. A second check drives an unrelated arm through several
direction changes in one tick while a hanging sheet is at rest.

Using the previous impulse directly gives a short interval too much
load. Extrapolating a brief damping spike over a whole interval can
also pump energy into a sheet. Each edge now keeps a force estimate
for the next warm start. For a substep of length h and angular frequency
w, the new force sample has weight `min(1, h * w)`. Rapier multiplies
that estimate by the next duration to obtain a starting impulse. The
reported reaction is the actual solved impulse. Rejected trials discard
both values.

The extended release check tests five square and rectangular grids at
spans of 0.41, 0.775, 0.95 and 1.1 m. After two seconds of settling,
the next two seconds include single, repeated and uneven cuts.
Seven fixed ratios and a reproducible sequence of varying ratios make
160 loading histories. Across those runs the peaks were 0.000061 mm of
drift, 0.000022 m/s of speed and 0.000024% relative error in the support
force averaged over the last second. These are resting sheets. They do
not measure dynamic contact stability.

### A sheet changing inertial frames

The tilted exit fixture releases a free 10 by 10 sheet at 0.2 s. The
inlet moves in three axes and rotates about its normal. The exit slides
and turns about a second axis. The test starts a second sheet in the
receiving room at the predicted event pose and velocity. At 30, 60 and
120 Hz every material point crossed once. The largest measured position
difference was 0.00221 mm. Momentum differed by at most 0.00000022 N s.
The 0.235616 J gain in kinetic energy matched the work of the prescribed
motion within 0.000001 J.

### Leaving a turning deck

Check the tangent at the foot when the motor accepts a jump. The
angle between that tangent and the chord over a tick matters even for
a slow deck. At 30, 60 and 120 Hz, with both signs of spin and fixed
or moving openings, the 12 launches stayed within 0.057 mm in position
and 0.00028 m/s in velocity. Eighteen rides onto two slopes tested
deck first, rider first and simultaneous transfers at each rate. The
largest error was 0.0042 mm. The same 18 rides with the openings sliding
at different speeds stayed within 0.0096 mm. A slope beyond the motor's
limit or a reversal during a supported turn must stop the transfer.


### One trigger or one material contact

Give the sensor a Stay listener. The runtime omits these messages if
the project has no matching script. Check both event phases and the
active pair every tick. A detector can touch a hanging sheet through an
opening. Move it above the lintel and only the uncut mesh overlaps.
The detector must remain silent. A second test moves a sensor through
the opening along the plane of the sheet. Its body transfers once and
the sheet's collider ID stays the same.

To examine the ordering of several inputs in one fixed tick, use the
`recontact` tests. They compare an oblique collision with an ordinary
one and retract a trigger before a second intersection. Between those
events there must be an actual accepted interval of separation. The
callbacks for a collider handoff at one instant cancel each other.


### A socket spinning with the outlet

A 0.42 kg sphere carries one pin of a free 100-particle sheet. Two moving
mouths sweep through the sphere centre and all the particles at 0.2 s.
The release uses the angular velocity of each mouth and their linear
velocities at the material points. Start an ordinary scene with this
analytic state. Follow the sphere and every vertex for one third of a
second. The tests measure the attachment error, strain, work, linear
momentum and angular momentum about the outlet centre at release.

There are two different load checks. With the faster spin the attachment
carries about 0.05173 N s. The sum of the impulse magnitudes over ticks
must match to 2%. With a slow spin the impulse almost vanishes. Summing
magnitudes counts the solver's small corrections in both directions.
At 120 Hz moving the ordinary scene five metres changed this sum by
18.3 micro-N s. Use a 20 micro-N s absolute limit for this case.
Independently compare the running vector integral on the sphere against
the ordinary scene to 10 micro-N s in both tests. This is the change in
the sphere's momentum. The pin is its only load.

| Slow spin | Linked | Ordinary | Ordinary 5 m left | Ordinary 5 m right |
| --- | ---: | ---: | ---: | ---: |
| 30 Hz | 47.16 | 46.54 | 46.94 | 47.37 |
| 60 Hz | 49.17 | 47.85 | 46.82 | 49.43 |
| 120 Hz | 64.07 | 50.84 | 47.30 | 69.13 |

The table gives the sum of tick magnitudes in micro-N s. Across both
spins and all three rates the largest linked error in the running vector
integral was 3.15 micro-N s. Angular momentum differed from its ordinary
counterpart by less than 0.4 micro-N m s. The largest pin error was
0.062 mm. The sphere, soft body, anchor and particle index each retained
their identities.

### A contact under a moving cut

A probe presses the fabric, holds it and withdraws. Both mouths move
with the same twist after unfolding. The material frame is stationary
and the probe changes rooms twice. Two one-room controls replay the
same path. One runs its own clock. The other adds a bend at each
accepted boundary in the linked world, with no change to the probe's
velocity. Each scene keeps the same Rapier sheet handle, mesh indices
and attachment indices throughout the run.

| Fixed rate | Independent drift (mm) | Matched drift (mm) | Independent impulse (N s) | Linked impulse (N s) | Matched impulse (N s) |
| --- | ---: | ---: | ---: | ---: | ---: |
| 30 Hz | 0.6765 | 0.0078 | 0.625446 | 0.624970 | 0.624971 |
| 60 Hz | 0.7806 | 0.0122 | 0.625276 | 0.625582 | 0.625579 |
| 120 Hz | 0.7560 | 0.0679 | 0.625290 | 0.625607 | 0.625406 |

Drift is the largest particle displacement relative to the indicated
control during the three seconds. All runs had zero measured penetration
of the sphere into the material triangles. The independent scene took
361 intervals. The linked scene needed two additional intervals, one
for each transfer. Peak strain differed by less than 0.015 percentage
points. Absolute work due to frame motion and transfer was below
0.000000002 J.

A real separation during withdrawal leads to a second brief contact.
At 30 Hz, the separation and the new impact occur in one tick. At the
two higher rates they fall on different ticks. Every transition,
including every Stay, must agree across all three scenes. During the
hold there is one touching pair across both changes of room.

## Measure cost

Use an idle machine on a fixed power profile. Keep the compiler,
processor affinity, display, warmup and features the same across
builds. The release comparisons use a single native test thread.
Rerun the samples on each reference system. A developer build runs
extra checks and has different timings.

```sh
cargo test --locked --release -p blockloom-runtime --lib -- \
  compare_ordinary_and_legacy_contact_latency \
  repeated_transfers_keep_the_owner_and_report_tail_latency \
  loaded_pairs_match_the_unfolded_impulse_at_scale ordinary_curtain::cost \
  --ignored --nocapture --test-threads=1
cargo build --locked --release -p blockloom-runtime --bin blockloom-runtime
player=target/release/blockloom-runtime
python3 scripts/cloth-perf.py "$BLOCKLOOM_CLOTH_LOADS" "$lab/integrated" --player "$player"
python3 scripts/cloth-perf.py "$BLOCKLOOM_CLOTH_LOADS" "$lab/direct" --player "$player" --direct
```

For the master comparison, add the final section of
`blockloom-runtime/src/simulation/tests/doorways3/cost.rs` starting
at the `Interval` resource to a clean copy of the control revision.
Only the timing test changes. Run the first filter alone on both builds,
alternating which comes first. The starting scene has one awake cube on
a floor, with either zero or 1,024 distant boxes. The legacy variant
splits the floor at a signed-axis doorway. Both variants check the actor
contacts after the last sample. Set `BLOCKLOOM_PHASE_COST=1` on
both builds for a separate comparison with markers before and after
sync, contact preparation, stepping and writeback. These markers change
the schedule slightly. Do not mix their totals with the unmarked runs.

The loaded-pair probe drives a light sphere and a box with 64 times its
mass towards each other. At each tick the incoming momenta are equal
and opposite in one frame. The bodies should come to rest after a
0.25 N s impulse. Every pair must stay awake with one active contact.
Sensor-only overlaps and sleeping piles would measure different work.
The crossing probe reverses an actor's velocity after every handoff.

The cloth probe moves the top row at 60 Hz. It measures the whole fixed
tick and the interval from simulation sync through writeback. The draw
time is the CPU work to prepare the mesh. In the separate windowed run,
`BLOCKLOOM_PROFILE_CLOTH` counts changed packed vertex and index buffers
in Bevy's render world. This is the submitted payload. Actual device
traffic also depends on the driver. A zero median can occur if more
than half the frames repeat a simulation pose. Compare the tails, total
bytes, changed meshes and missing buffers in the JSON.
The integrated player runs physics on its host. Its client fixed-time
counter omits that cost. Use the direct run for an in-process comparison.

### Earlier release measurements

On the Core Ultra 9 275HX, each build ran the ordinary and legacy
controls seven times on CPU 7 under the powersave governor. For each
scene the table gives the median of the seven p95 measurements from
1,024 ticks per run, in microseconds. This comparison used master
`6e3b5828` and the physics branch before the change to skip an empty
background context and bound pairs before casting.

| Scene | Distant boxes | Master | Physics branch |
| --- | ---: | ---: | ---: |
| Ordinary | 0 | 21.08 | 24.34 |
| Ordinary | 1024 | 87.82 | 91.55 |
| Legacy doorway | 0 | 24.03 | 27.36 |
| Legacy doorway | 1024 | 96.28 | 98.63 |

The small ordinary scene missed the proposed 5% budget. Its difference
was 3.26 microseconds (15.5%). Remeasure both builds together before
drawing conclusions about the cost of the scheduling change.

With repeated transfers through a rotating opening, p95 physics time
increased by 0.039, 0.140 and 1.507 ms over the corresponding ordinary
scenes with 0, 128 and 1,024 distant boxes. One 10 by 10 curtain added
0.234 ms over the empty scene. Ten added 1.998 ms. One of the three
runs exceeded the suggested 2 ms budget. The results depend
on scene, hardware and load.

## Detect a change in an existing project

Run `python3 scripts/corpus.py --shell /path/to/blockloom-shell` with
a matching native player. This exports seven sample projects and
compares actor transforms and globals after 240 fixed ticks against the
stored snapshots. Leave the snapshots in place. On a regression, check
actors that share a collision tick. A change in Bevy's archetype order
can change the order in which the scripts run.

For an interactive check, open the sample project with the matching GPUI
editor. Use the integrated player first, then set
`BLOCKLOOM_SERVER=direct` for an in-process run. In Banner run, wait a
few seconds before each launch. Press E, wait for the landing, hold S
for about half a second and press Q to return. Check the deck and its
shadow on both legs, the pennant under the probe, and the state after
pause, resume and a second Play. Stop, close and compare the project
files. Run the same sequence with the exported native binary.

Also try a manual jump from a fresh start. Hold Shift, W and D together
for about a quarter second. Release D, keep sprinting and press Space
after another third of a second. Aim at the middle of the orange cloth.
Check that it folds around the player, the rider lands in the next room
and S still moves the rider back. The native
`running_jump_into_the_pennant` test drives the same movement actions
and checks the cloth load, frame continuity and elapsed time.

A launch near the end of a shuttle stroke can put the trailing edge into
the jamb well after the player has landed. Sweep every launch tick with
the `BLOCKLOOM_BANNER_PHASES=all` command in the
[physics guide](physics.md#continuous-3d-portals-study-455).

The pilot requires a matching native editor, player and pack. A legacy
signed-axis room pair keeps its original encoding. A continuous pair
uses pack 7 and cloth uses pack 8. A project that also contains a
visual simulation graph uses pack 10. Opening a project in an
editor and obtaining an executable are separate from checking that the
shipped player runs the scene. Browser, mobile, XR, network play, multiple
connected openings, and a free recoiling portal mount are outside these
checks.
