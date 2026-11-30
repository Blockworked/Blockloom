# Reactive lifecycle on fixed ticks

The Blockloom fixture builds one two-dimensional project in memory at the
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
belong to the host. This test acknowledges cleanup when the simulation applies
zero velocity. Blockwork acknowledges it at the controller writer, and an
already authorized output write can still finish. The Blockloom test exercises
simulation-time expiry, a separate UI clock and cooperative cancellation at
tick boundaries. It does not test asynchronous in-flight output, input leases,
wall-time expiry during a world pause, the editor's Step command, Bevy
physics or the native library ABI. It qualifies a simulation adapter and
does not complete the roadmap's independent visual portability benchmark.

## Reproduce

```sh
just prepare-patched-deps
cargo test --locked -p blockloom-core --test codegen reactive_
```

A working `rustc` is required for the paired comparison. Like the existing
codegen harness, the tests skip native checks if the toolchain is unavailable.
