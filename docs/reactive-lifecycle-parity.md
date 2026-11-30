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
match independent expectations in the trace. The nonrecursive budget probe
uses eight levels of bounded statement calls without waits. Both engines
produce the same two effects in the same order. The trailing effect is on
VM tick 2 and generated-native tick 0. The VM budgets each slice at 10,000
steps. Nonrecursive generated statements use fused arms without that dispatch
budget, so matching effect order alone cannot establish timing parity.
Reporter and recursive statement budget behavior is outside this probe.

A separate local check gave actors `a1` and `a2` the same global start
hat, each emitting one effect. With the actors authored as `a2, a1`, the
VM emitted `a1, a2` and generated native emitted `a2, a1`. This agrees
with VM program-map iteration and native scene entry order. The fixture
schedules its watcher with a targeted event so that its order is explicit.
Choosing a common order for one event reaching multiple actors would change
existing engine behavior and needs a separate compatibility decision.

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
cargo test --locked -p blockloom-core --test codegen reactive_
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
