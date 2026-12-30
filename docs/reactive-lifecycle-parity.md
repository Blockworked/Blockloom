# Reactive lifecycle on fixed ticks

The codegen fixture builds one two-dimensional project in memory at the
`9bb017b` baseline and its existing Blockstitch pin `efc9544`. The same
block graph runs through the VM and through generated Rust compiled by the
existing codegen test harness. Both host adapters read the same fixed schedule
from a shared test simulation. The VM uses published `Sensors`, and the
generated program reads the same snapshots through `Host::sense`. The test
host applies the actual velocity and pause effects in order and integrates
position on each active world tick. Each tick is 125 ms of simulated time.

The [expected trace](../blockloom-core/tests/codegen/reactive_trace.txt) fixes
the order of effects and their presentation frame and world tick. The scene
also runs a watcher strand on a second actor, started by an actor-targeted
event, to check that world strands yield and freeze together.

| Case | Outcome in both engines |
| --- | --- |
| Fresh interruption and pause | On world tick 1, forward velocity goes to zero before the lateral response starts. The pause holds world tick 2 across presentation frames 2 through 4. The menu's two-frame wait advances on the wall clock and its timer reports 0.5 seconds. The response runs for two world steps and ends at world tick 3. The eligible sample on tick 4 lets forward movement resume. The actor reaches X = 4 and stops at world tick 7. |
| Late cue | A sample from tick 0 first becomes visible on tick 3, beyond the one-tick admission window. Forward velocity goes to zero and the run stops without a lateral response. |
| Cancellation | A UI click during the response explicitly issues zero velocity, then `Stop All` ends both live strands. The replay continues to frame 12 with no further effects. |
| Goal lost | The lateral response ends at world tick 3. The latest goal sample dates to tick 2, so forward motion remains stopped. The three-tick reacquisition window expires at tick 6 and ends the run. |

Ordinary world and UI wait/yield behavior matched, and the final positions
match independent expectations in the trace. The watcher uses an
actor-targeted event to make its scheduling explicit.

## Global event ordering

The [dispatch fixture](../blockloom-core/tests/codegen/reactive_dispatch.rs)
runs each case eight times from fresh VM and generated-native state, at a
125 ms fixed step. It compares the ordered Say effects, including their
actor and tick. Both actors listen for the same game-start event and the same
named message. The host fires each event in isolation.

| Input | Authored actor order | Default VM Say order | Generated-native Say order |
| --- | --- | --- | --- |
| Game start or one shared message | `a1, a2` | `a1, a2` on tick 0 | `a1, a2` on tick 0 |
| Game start or one shared message | `a2, a1` | `a1, a2` on tick 0 | `a2, a1` on tick 0 |
| Separate actor clicks | Either layout | Host event order on tick 0 | Host event order on tick 0 |
| One receiver per message, followed by an authored Broadcast | Either layout | `a2` on tick 0, `a1` on tick 1 | `a2` on tick 0, `a1` on tick 1 |

The VM walks its actor program hash map for global delivery. The observed
`a1, a2` order is specific to this fixture. Generated native walks an entry
table emitted in scene order. A host can use a targeted event such as an
actor click when the vocabulary supplies one. The normal Broadcast block
is global. Authors can give each ordered phase a unique message with one
active listener and have that listener broadcast the next phase's message.
That makes execution order explicit and introduces a fixed-tick boundary.

The dispatch fixture also runs the same cases with `Vm::load_authored`.
This host opt-in uses the generated-native order in the last column.
`Vm::load` keeps the original traversal because changing global delivery
can change a shared variable or the effects that get out before Stop All.

The copy fixture starts with `a2, a1`, clones both actors, clones the copy
of `a2` and deletes both of its predecessors. Two identical messages arrive
before tick 0. The surviving `~3` sets the counter to 1 and runs its second
listener before `a1` and `~1` increment it to 2 and 3. Those two then run
their second listener in the same order. Ticks 1 and 2 stay quiet. Another
fixture deletes an actor before its first action in the same tick. Only its
surviving copy answers. A separate VM case checks 128 clone creations and
deletions, duplicate names, pause, survivor order and Stop All.

## Runtime actor identity

The [headless runtime fixture](../blockloom-runtime/src/world/tests/actor_identity.rs)
loads a two-scene project twice, once with the VM and once with a generated
native library. Each scene-start strand creates a blank actor and a clone.
Landing creates `~1` and `~2`, Cave creates `~3` and `~4`, then Landing
creates `~5` and `~6`. A new Play starts a new sequence.

| Scene switch | Backend after the switch | Check |
| --- | --- | --- |
| No survivors | Same as at launch | Both old IDs expire. The actor named `~2` in Cave cannot take the old clone's place in an ID lookup. |
| Authority carries a created actor and marks a clone for persistence | VM | `~1` keeps charge 8 and X = 25. `~3` starts with charge 0 at X = 75. The clone expires. A native host creation with ID `~h1` retains its name at handoff. |
| Guest applies a remote switch with survivors | Same as at launch | Authority stays off and no scene-start event is queued. |

Run `cargo test -p blockloom-runtime --no-default-features --features dedicated --lib actor_identity`
with a local Rust toolchain. These tests exercise the host's library loader
and fixed-step world. They do not restore suspended native strands or verify
an installed export, a network session or a physics checkpoint.

## Dispatch budget and explicit waits

The same fixture runs compact, nonrecursive statement blocks. Each nested
invocation costs the caller's Call, the callee's body, and its End in the VM.
Three helper blocks give invocation costs of 10, 100 and 1,000 dispatches.
Nine invocations of each helper, small padding, and two Say blocks place
the trailing Say just below, at and just above the 10,000-dispatch limit.
The work counter increments once for each variable write, and the two Say
effects bracket the work.

| Trailing Say's VM dispatch, counted from 1 | VM effect ticks (before, after) | Native effect ticks (before, after) | Variable writes on ticks 0 / 1, VM | Variable writes on ticks 0 / 1, native |
| --- | --- | --- | --- | --- |
| 9,999 | 0, 0 | 0, 0 | 7,999 / 0 | 7,999 / 0 |
| 10,000 | 0, 0 | 0, 0 | 8,000 / 0 | 8,000 / 0 |
| 10,001 | 0, 1 | 0, 0 | 8,001 / 0 | 8,001 / 0 |
| Two 5,000-dispatch work batches separated by a 125 ms Wait | 0, 1 | 0, 1 | 4,000 / 4,000 | 4,000 / 4,000 |

The native arms fuse the writes and Say blocks into their surrounding arms
and have no slice counter in this fixture. Counting entries to the emitted
`actor_0` program-counter match confirmed 1,999 arm dispatches for each
unbatched case, all on tick 0. They expand to 999 call/return pairs.
The two batches use 1,001 native arm dispatches per tick, including the Wait
or the final End. The table below counts VM dispatches including the final
strand End, one dispatch after the trailing Say.

| Case | VM dispatches on ticks 0 / 1 | Native arm dispatches on ticks 0 / 1 |
| --- | --- | --- |
| Below | 10,000 / 0 | 1,999 / 0 |
| At | 10,000 / 1 | 1,999 / 0 |
| Above | 10,000 / 2 | 1,999 / 0 |
| Wait | 5,002 / 5,002 | 1,001 / 1,001 |

The two engines do the same number of variable writes and emit the same
effects in order. At 10,001 the VM delays the trailing effect by one 125 ms
tick. The larger existing probe delays it by two ticks. These are
deterministic operation counts. Elapsed CPU time is outside the measurement.

The positive Wait moves part of the write load and the trailing effect to
tick 1 in both engines. Use an authored yield to place a time-sensitive
effect after a work batch whose VM dispatch cost, including call and return
overhead, fits in one slice. A zero-duration Wait does not yield. A shared
budget for generated code would need an explicit timing and performance
decision. Counting native match arms would place the boundary differently
from counting VM steps. Any proposed rule should be evaluated with effect
ticks as well as representative runtime costs. Recursive statements and
reporters are outside these measurements.

## Shared contract candidates

Blockwork's timed-cue benchmark and the paired Blockloom traces support a
behavior contract for one active goal and one response. Qualify evidence before
authorizing a replacement. End the response within its budget. After terminal
cancellation, prevent further goal effects. Before resuming a live goal, require
evidence obtained after the host reports response cleanup. A missing eligible
sample leaves the goal neutral until the authored timeout. The test expresses
these as ordinary branches, waits and state updates. It does not require a new
Blockstitch runner or a dependency change.

Clock domains, observation production, effect application, pause and cleanup
belong to the host. The codegen fixture acknowledges cleanup when the simulation applies
zero velocity. Blockwork acknowledges it at the controller writer, and an
already authorized output write can still finish. The codegen fixture exercises
simulation-time expiry, a separate UI clock and cooperative cancellation at
tick boundaries. It does not test asynchronous in-flight output, input leases,
wall-time expiry during a world pause, the editor's Step command, Bevy
physics or the native library ABI. It qualifies a simulation adapter and
does not complete the roadmap's independent visual portability benchmark.

## Headless player and native library

The runtime fixture reuses the same authored project with a gravity-free
dynamic body and runs it through the production fixed schedule at 8 Hz. One
run uses the VM and one loads a library built by `codegen::compile_for`
through the player's `LoadedLogic` ABI. The test registers the production UI
effect sink in its usual fixed-schedule slots because plain headless playmode
tests omit it. It delivers UI events through `Engine::fire` and supplies cue
and goal timestamps by setting the Beacon actor's input pose. The runtime's
actor and clock reporters, effect dispatch, Rapier integration and settled
poses remain in the path. Both engines agree on effects, clocks, pause and
running state, position and linear velocity across all four scenarios. In a
headless built run, terminal scenarios also emit one successful `AppExit` on
the same tick as `Stopped`.

| Case | Verified at the runtime boundary |
| --- | --- |
| Fresh interruption and pause | The lateral response starts at world 0.250 s. The world clock stays at 0.375 s while the UI clock advances from 0.375 to 0.625 s. Physics takes its second lateral step in the tick that applies pause and holds the settled pose through resume. Neutral velocity reaches the body at world 0.500 s. The later sample resumes forward motion at 0.625 s and the actor settles at (4, 2) with zero velocity at 1.000 s. |
| Late cue | At world 0.500 s, the cue's sample is 0.375 s old. The actor stops at (3, 0) with zero velocity and emits no lateral response. |
| Cancellation | At world 0.375 s, both schedulers emit zero velocity and then `Stopped` in the same tick. The runtime commits the explicit velocity before closing the run. The physics step already enabled for that tick sees zero velocity, so the body stays at (1, 1). Every later sample keeps that settled pose and no strand resumes. |
| Goal lost | Both engines apply zero velocity at 0.500 s and stay at (1, 2) until the acquisition window expires at 0.875 s. The run ends without resuming forward motion. |

At baseline `702033e`, the stop closed the run before the velocity sink.
The already enabled step used the body's old lateral velocity (8), and
the body moved from (1, 1) to (1, 2) before simulation stopped. The regression
now checks the body and its settled pose, in addition to the emitted effects.
A separate 3D case checks that multiple explicit velocity writes before the
stop take effect in queue order, and a host producer's velocity write appended
after the stop is skipped. The qualification covers the headless runtime and
the native logic ABI on Linux. Window input, UI rendering, process shutdown
after receipt of `AppExit`, and an independent visual adapter are outside
this run.

## Reproduce

```sh
just prepare-patched-deps
cargo test --locked -p blockloom-core --test codegen reactive_ -- --nocapture
```

To run the headless player comparison:

```sh
CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 RUSTFLAGS="-C link-arg=-fuse-ld=lld" \
  cargo test --locked -p blockloom-runtime --lib --no-default-features \
  --config 'profile.dev.package."*".opt-level=0' reactive_lifecycle
```

The verified run disabled optional ray tracing, compressed textures, plugins,
multiplayer and component-model scripts. The build used the existing Cargo
target directory, no development debug information or dependency optimization,
and LLD. It took 1 min 51 s to build and 11.81 s to run the first four cases
while recompiling the library for each generated project. The retained test
reuses one authored project and one compiled library.

A working `rustc` is required for the paired comparison. Like the existing
codegen harness, the tests skip native checks if the toolchain is unavailable.
