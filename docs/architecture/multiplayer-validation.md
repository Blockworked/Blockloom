# Native multiplayer validation

Study 467, local run on December 30, 2026 UTC.
See the [arena rules and protocol](arena-protocol.md) and
[how to play](../multiplayer-arenas.md).

## What qualified

| Path | Decision |
| --- | --- |
| Existing projects | Keep the schema 13 server and its guest motors. No profile field is written by default. |
| Confirmed arena | Accept the two-seat public integer rules on the tested Linux x86-64 player. The host chooses each input slot. Both clients recompute each delivered tick. |
| Rollback arena | Use the same rules with at most 120 pending proposals per client. Only the local runner's position may be shown early. |
| Continuous portals, 2D or 3D rigid bodies, native logic, arbitrary blocks, plugins and private state | Excluded from both arenas. Keep the existing authority and export restrictions for each. |

This qualifies a small part of the first two implementation stages
after the stock controls. The cooperative relay and the race share
one rule implementation. They exercise different dependencies. A
cooperative runner can close the way under another runner's prediction.
The race tests contention for a pickup. Neither permits arbitrary
creator code inside the deterministic simulation.

The starting master was `789e72ac`. Merge `14f2d7c9` integrated the
continuous portal work through `43194dca`. Merge `3d79000f` added
master through `aea7543c`, including moving decks and navigation.
The machine ran Linux 7.4.0-3-cachyos on an Intel Core Ultra 9 275HX,
with rustc 1.100.0 (0ef1bc386) and the checked-in lockfile and patches.
Live player tests used the unoptimized dedicated feature set with
multiplayer and plugins. The rule and timing harness also ran optimized.
The host reads the actual executable digest at startup.

| Artifact at `f1195170` | SHA-256 |
| --- | --- |
| Debug player and arena host | `6bf6b3667eac41d2e8ea0a6d5ec54f782d6a1d4d92e8c73984468407c2d1469b` |
| Debug stock dedicated server | `2e31492ef4d7a88d9c307fcd918f7535f806945c8c0b0b5a43346709a07a810b` |
| Optimized trace executable | `948952535b2bd4ee1f778b44f5af6614ccb3d61c541831f9ccd0d253598823ff` |
| Debug trace executable | `8b4056d7bcdc2c905068e165645f941742eb6e23074b5e39f803029e7544d794` |

The resolved runtime features were `dedicated,multiplayer,plugins`.
The native graph included quiche 0.30.0, Bevy Rapier 0.37.0 and the
patched Rapier 0.36.1 crates. Both solvers used f32. Only the 2D
solver selected `block-solver`. Neither selected `enhanced-determinism`.
There is no requirement to reproduce these binary digests on a
different build. Each rebuild forms its own compatibility group.

Only this machine was exercised. No macOS, Windows, Arm, Android,
browser, hardware headset, physical network or installed distribution
qualification. X11 tests ran on private Xvfb displays with software
Vulkan (lavapipe). That covers window creation, rendering and synthetic
keyboard input. It gives no hardware input latency, GPU frame budget or
audio result. Runs shared the machine with other work.

## Focused native checks

These counts describe separate selections. A child process launched
inside a test counts toward its parent's result only. Some of the
opt-in runs below repeat a selection with additional cases enabled.

| Selection | Passed | Further checks |
| --- | ---: | --- |
| Core arena, golden projects and multiplayer | 11, 2 and 8 | The optimized arena run passed all 12 including timing. The golden writer stayed disabled. |
| Core packs and navigation | 18 and 41 | Includes admission and the merged deck changes. |
| Generated logic and VM | 95 and 93 | Includes native scene entry and survivor tests. |
| Network library, arenas, LAN, loopback and relay | 28, 4, 19, 9 and 3 | Ran both ignored transport measurements separately. |
| Editor library, desktop, project integration and Hub | 36, 458, 1 and 4 | Skipped local publishing, audio device and X11 grab tests. |
| App backend | 2 | Saved LAN and arena settings, invalid edits, undo and redo. |
| Runtime networking, identity and routes | 129 | Of 19 opt-in cases, separate runs passed two live arena tests, the portal rider, seven stock matrices and three input timing checks. |
| Continuous portal tests | 200 | Excludes cost probes. The 4:3 template render passed separately. |

The GPUI check opened a saved arena, applied the Confirmed race settings
and reopened the project. Play opened two 618 by 446 windows on a
1,280-pixel display. The editor preview recorded the two players'
dashes at ticks 700 and 705. Stop cleaned up the match. Terminating
the editor during another preview also removed both clients, the host
and its temporary session.

## Stock controls

An isolated loopback reproduction on `14f2d7c9` held Jump at input 1
through 127 empty steps. Sending released samples 122 through 136,
then a snapshot acknowledgement, left the seat stuck at 1. Its window
ended at 121. The repaired seat expires after 30 empty host steps,
requires release of recovered held controls and takes a fresh input
level even across the old window. The stream case reached 136 and
the datagram case reached 129. The ACK still names a consumed sample.
It cannot reconstruct the number or order of events in a server tick.

The regression tests cover two-sample press and release, cross-action
order, dropped history, rearming, synthetic grip release and seat
replacement. Four of 1,024 enumerated delivery masks lost a one-tick
tap when all eight copies were lost. Repetition has no delivery
guarantee. The stock 256 KiB transfer completed all nine combinations
of 0, 50 and 100 ms nominal RTT with 0, 1 and 5 percent loss. The
datagram counts ranged from 185 to 200 distinct packets out of 200.

All seven opt-in stock matrices passed. They exercised 2D and 3D guest
prediction, resets and jumping, moving platforms, changing supports,
collisions and remote motion. The network cases included 0, 50 and
100 ms nominal RTT with 0, 1 and 5 percent loss. The support test
varied the redraw rate between 30, 60 and 120 Hz.

The headless first-motion test applied 200 presses on each of six
routes. Direct, integrated solo and the three LAN guests had median
and p95 first transform change in one sampled frame. Direct rendering
at exactly zero interpolation overstep took two, as expected. Guest
timings in milliseconds illustrate why a local response is distinct
from an authoritative result.

| Nominal RTT | Measured median RTT | p95 local transform | p95 host pose | p95 snapshot ACK at guest |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 16.69 | 0.92 | 68.77 | 134.34 |
| 50 | 99.22 | 1.12 | 119.02 | 318.01 |
| 100 | 152.64 | 1.15 | 152.48 | 418.51 |

These are simulated input edges, CPU transforms and snapshot decodes
inside a single process. The measurement ends before display scanout.

The graphical shell smoke tests passed the stock LAN, dedicated
server and relay routes in 18, 19 and 19 seconds. All seven existing
sample exports passed the gameplay corpus at tick 240 without changing
the reference files. The largest position difference was 0.00783 in
the 2D playground. VR starter differed by 0.00138. The 3D playground,
platformer, top-down game, first-person game and UI puzzle printed
0.00000. The corpus compares actor membership, poses within 0.01
world units and 0.5 degrees, and globals. It does not check exact
physics histories.

The [actor identity controls](../reactive-lifecycle-parity.md#runtime-actor-identity)
check VM and generated native scene changes, clone retirement, surviving
variables and references, and actual VM fallback. The optional scene
entry point keeps the existing ABI. An authored-order VM fixture
matches the generated order for the tested broadcasts. Legacy global
dispatch still differed on reversed authorship. The VM and native
dispatch budgets can also put the 10,001st operation on different
ticks. No claim of interchangeable script traces follows from the
identity fixes.

## Canonical replay and correction

The independent comparison uses 20 new native processes for each
map and profile. Each executes 600 ticks with an authority and two
replicas, varies submission order and retransmission, omits every
37th and 53rd proposal respectively, delivers batches of four and ten,
and restores the authority before ticks 201 and 401. Alternate runs
repeat receipt delivery and perform extra checkpoint validation.
The comparator checks every accepted byte sequence, canonical state
body, ordered effect sequence, state hash and rolling prefix, then
the complete tape. It reports the first differing tick, field and byte.

A separate Python implementation derives the rules, draws, effects
and digest chain on the first tape in each group and on stopped
graphical matches. It treats the manifest as opaque. The native
player independently checks the project and executable. The offline
cases use fixed run and project identities. Real-time matches have
fresh run IDs, and their input timing varies. Compare each such
match with its own accepted history.

All 80 optimized processes and 80 debug processes passed. The two
builds also agreed on every input, state body and effect byte across
all four cases. Their manifest-dependent fields are compared only
within each build. The table gives digests of the optimized
length-prefixed canonical traces, including their build-bound hashes.

| Case | Runs | Effects per trace | SHA-256 |
| --- | ---: | --- | --- |
| Race, Confirmed | 20 | 3 crossings, 8 dashes, 1 pickup | `9c6ae33dbe9f4f7ddd39ff5377d671f5d11eac2608fbc3901e6a813e9d0349c2` |
| Race, Rollback | 20 | 3 crossings, 8 dashes, 1 pickup | `c898adeefcd102c75329670e7fd164f23c7889693fa14a6228a77ab5d907f8de` |
| Relay, Confirmed | 20 | 5 pickups, 1 win, 1 restart | `5687c93969f89441ed41675e8a23878b7b31d828172f6e3ed4e9f30859dcc94c` |
| Relay, Rollback | 20 | 5 pickups, 1 win, 1 restart | `7a55f0d4e2aed49637ee763144cf1065488a6c0791c595ef475f61968ff935df` |

For example, the Rollback relay inspector at accepted tick 169
reported two commands with sequence 169. Seat 0 had observed tick
168 and proposed idle. Seat 1 had observed tick 160 and proposed up.
The ordered effects were pickup 5 at (8, 2) and win 6. On separate
copies the checker stopped at the first changed checkpoint draw
(tick 0), state hash (152), reversed effects (169), prefix (338)
and discontinuous tick (485).

The tests restore all 121 cuts of a 120-tick tape and compare the
entire suffix at each cut. Different accepted histories can end at
the same state hash. Their prefixes must differ. Mutations of state,
ordered effects and prefix are rejected separately. A corrupt second
receipt releases no part of its batch. After a partner releases a pad,
a predicted dash from x = 12 to x = 9 rewinds to x = 12. Only the
later accepted dash emits a cue, once even on repeated delivery.

Recovery checks include competing writers, retained retries after
restart, stale writers, conflicts, expiry after compaction, truncation
by part or all of the last row and the final anchor. Two additional
negative tests first exposed acceptance of oversized JSON records
and of a later checkpoint that reused earlier identities. Recovery
now checks each 4,000-byte record limit. A live replica rejects a
newer tick that goes backwards in sealed writer, player counters or
event cursor, even when that checkpoint has its own valid digest.
Local files and the authority are trusted. There is no distributed
failover, external transaction or power-loss guarantee.

### Cost of receipt and replay

The optimized run timed receipt verification and rebuilding the
remaining guesses, 1,000 samples per depth. Times are in microseconds.

| Remaining depth | p50 | p95 | p99 |
| ---: | ---: | ---: | ---: |
| 0 | 0.732 | 0.752 | 0.812 |
| 1 | 1.000 | 1.024 | 1.050 |
| 6 | 2.177 | 2.540 | 2.665 |
| 12 | 3.579 | 3.928 | 4.185 |
| 30 | 7.775 | 8.473 | 9.166 |
| 60 | 14.718 | 15.492 | 16.147 |
| 120 | 28.681 | 29.882 | 30.771 |

Restoring the authority from 120 rows took 89.055, 91.372 and 112.868
microseconds at p50, p95 and p99 across 250 samples. A checkpoint was
192 bytes. This fixture's sealed rows and effect capacities used 29,784
bytes, and 120 guesses took 11,520 bytes. The checkpoint and suffix
serialized to 89,455 bytes of JSON. These are component sizes. They
exclude allocator overhead, temporary buffers, maps, transport and
the rest of the process.

The component times are below the proposed 4 ms allowance. They
cannot qualify a 12 ms combined foreground budget. Disk writes,
packet delays, presentation and the rest of the frame have separate
costs. No percentiles were summed to claim such a budget.

### Writes can delay a tick

Each trial timed 500 submissions and seals on the local Btrfs
filesystem, including sync and periodic compaction. The table reports
elapsed milliseconds from the optimized test. Rows from the last
two groups are separate runs in execution order. Other work on the
machine was uncontrolled.

| Conditions | p50 | p95 | p99 |
| --- | ---: | ---: | ---: |
| Concurrent build | 10.05 | 11.67 | 17.18 |
| Portal tests running, no compiler at start | 10.14 | 16.22 | 19.49 |
| Same | 9.87 | 12.76 | 15.92 |
| Same | 2.47 | 10.66 | 13.03 |
| Other validation jobs stopped | 1.75 | 2.37 | 3.05 |
| Same | 1.75 | 2.28 | 2.84 |
| Same | 1.73 | 2.12 | 2.34 |

The host publishes after persistence, even if it misses the 16.67 ms
deadline. These results do not establish sustained 60 Hz on arbitrary
storage. The gameplay matrix below used temporary memory-backed storage.

## Native transport

The link adds half the nominal RTT per direction and up to 20 ms of
jitter per direction for positive RTT. Each outgoing packet can be
dropped with the requested probability or duplicated with half that
probability. Jitter can reorder packets. QUIC presents ordered bytes.
Separate application tests omit command 1, send 3 twice before 2,
and require both players to observe 2 then 3 and one dash. Retrying
3 across a lease change returns the original receipt. Altering its
payload, retrying the skipped 1, writing with the old lease and
claiming the other seat produce distinct checked rejections.

Eight actual player launches against a waiting host changed one of
the profile, map, seed, project ID, scene ID, asset set, plugin lock
or executable. For the last case the previous player had digest
`3a0667e40df038d8d954e8412babbad193895f18b39b32be374c31a82241012b`.
All eight refused before play. The tape remained byte-identical at
tick zero. A second run used a stripped copy of the current player for
the executable mismatch. That run checked all eight cases both as
joining clients and as replacement hosts opening the stopped save.
Each refused for the expected reason. The tape, anchor and invites
stayed byte-identical. The original player still verified the session.
Separate endpoint tests check the private seat proof,
host pin, delayed hello, old writer, fragmentation, malformed frame
and pre-baseline data.

### Independent live matches

The host and two clients ran in three separate native test processes
using loopback QUIC, 50 ms nominal RTT and 2 percent loss. Each client
steered from the public state it had received. The parent independently
executed each accepted row, compared every reported checkpoint with
its own reconstruction and checked the ordered effects and the stopped
save. A checkpoint here is the end of a received batch. Batch sizes and
finish times vary.

| Profile | Host ticks | Player 1 checkpoints | Player 2 checkpoints | Effects each |
| --- | ---: | ---: | ---: | ---: |
| Confirmed | 418 | 382 | 354 | 6 |
| Rollback | 352 | 310 | 306 | 6 |

Both clients observed five pickups by players 2, 1, 2, 1, 2, then
one win. Only Rollback showed a local position ahead of the sealed
one. A separate two-client test at 50 ms and 5 percent loss replaced
one player, compared both clients against every reported host cut
and reopened the store. Each saw the pickup once.

### Graphical play, replacement and suspension

The X11 smoke script focused each of the two windows in turn and used
both sets of keyboard controls. One runner held an outside pad. The
other entered and held a pad inside to let the first one in. At three
stars the script pressed Escape, checked the save, relaunched the host
and both clients with the original project, and played to the team win.
The native verifier and Python checker agreed after each stop.

| Profile | Saved and resumed tick | Winning tick | Final tick | Score |
| --- | ---: | ---: | ---: | --- |
| Confirmed | 368 | 518 | 533 | 2 and 3 |
| Rollback | 368 | 517 | 531 | 2 and 3 |

In a separate graphical race, after both players dashed, the second
process was killed. A new client joined using its existing invite.
The generation advanced from 3 to 4 and the replacement moved right.
A first attempt to move down faced a wall at (10, 6). The host had
accepted the direction and kept the player at (10, 5).

Suspending player 1 for 75 host ticks and continuing it let the player
catch up in generation 4. Repeating the case with a 122-tick suspension
required a fresh baseline. By tick 378 both players were advancing in
generation 5. The automated repeat on each profile also kept generation
4 after 75 ticks and advanced to 5 after 122. Both repeats retained
exactly two dash events and verified the stopped history. A larger
stream backlog can disconnect a client.
Use the current private invite to rejoin.

### Compact game messages

All 32 pairs of loopback clients reached at least tick 120 within the
20-second limit per match. These were headless endpoints in one process,
with an independent player state per seat and the normal QUIC path.
Each client checked its received cut against the writing host and
observed one collection and one win. All 4,026 host ticks were sealed
across the 32 matches. Each stopped store verified. Client input stayed
inside the 120-command window.

For each nominal RTT and profile the table gives the largest individual
measurement across 0, 2, 5 and 10 percent loss. Each maximum can come
from a different case. Elapsed time includes joining. Lag is in ticks
behind the host. The queue column is the largest staged byte count
on one endpoint. The last two columns are the highest single-match
p99 poll times in microseconds, counting only polls that advanced a
tick or received a new cut.

| RTT in ms | Profile | Elapsed ms | Pending | Lag | Queue B | Host p99 | Client p99 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0 | Confirmed | 2049 | 6 | 3 | 0 | 456 | 219 |
| 0 | Rollback | 2047 | 7 | 4 | 0 | 319 | 199 |
| 50 | Confirmed | 4919 | 24 | 13 | 0 | 316 | 280 |
| 50 | Rollback | 4396 | 28 | 14 | 0 | 346 | 465 |
| 100 | Confirmed | 6377 | 36 | 22 | 0 | 357 | 332 |
| 100 | Rollback | 6212 | 36 | 23 | 0 | 466 | 803 |
| 200 | Confirmed | 6285 | 63 | 39 | 414 | 297 | 706 |
| 200 | Rollback | 6555 | 77 | 40 | 278 | 460 | 1046 |

The largest recorded sends per connection were 40,107 bytes from the
host and 25,561 bytes from one client for a whole match. This uses the
transport counters, with no estimate for additional participants.
At 200 ms and 10 percent loss the Rollback host reached 156 ticks
before both clients reached 120. A correct result can arrive late.

### Larger transport probe

The separate framing test sent 180 requests of 512 bytes per seat at
60 Hz with 2,048-byte replies. The nine-second deadline included the
handshake. This is deliberately heavier than the actual game. Only
13 of 16 conditions returned every echo in time.

| Nominal RTT | Loss | Echoes by deadline out of 360 |
| ---: | ---: | ---: |
| 100 ms | 10% | 320 |
| 200 ms | 5% | 233 |
| 200 ms | 10% | 164 |

All 5,760 requests arrived. Of 5,397 replies delivered by the deadline,
589 took over two seconds. The highest per-seat p99 among delivered
echoes was 5.529 s. The maximum combined staged stream queue per seat
was 252,727 bytes. The link counted 34,364 attempted packets, 1,369
drops and 705 duplicates. The test passes when the clean control works
and reports the impaired deadlines. It does not certify the larger
workload or a bandwidth limit.

## Reference frames

The [integrated server comparison](physics-validation.md#replay-two-crossings-on-the-integrated-server)
uses the real continuous portal implementation, separately from the
arena's integer ring crossings. Each of 20 processes ran the original
project, the reopened pack and the delayed-input variant. The moving
entrance swept a resting body at 103 ms. The other crossing moved
from 112 ms to about 128.667 ms. The test follows the moving and
rotating exit, spin, energy, camera and a late combined presentation.
An initial test reader expected full pose lists on every step. It
was corrected to accumulate the published changes and compare both
actors against their authority poses each tick.

This is a single-player integrated server and display. Portal network
export and admission to either arena are refused. Equality of observed
fields does not demonstrate restoration of Rapier contacts, warm starts,
CCD, sleeping, constraints, solver caches, plugins or a complete
reference-frame interaction. There is no rollback of that physics.

## Reproduction

Use the repository toolchain and native build prerequisites. These are
focused checks. The full workspace, all portal cost probes, installers
and release jobs were outside this run. The Study 467 dossier's offline
experiments were also rerun separately. Their models and timing reports
do not substitute for the native checks here.

```sh
just prepare-patched-deps
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
cargo build --locked -p blockloom-runtime --no-default-features --features dedicated --bin blockloom-runtime --bin blockloom-server
cargo build --locked -p blockloom-net --bins
cargo build --locked -p blockloom-app --bin blockloom-shell
cargo build --locked -p blockloom --bin blockloom
cargo tree --locked -p blockloom-runtime --no-default-features --features dedicated -e normal --prefix none -f '{p} {f}'
cargo test --locked -p blockloom -p blockloom-hub -- --test-threads=1
cargo test --locked -p blockloom-app --test multiplayer --test arena -- --test-threads=1
cargo test --locked -p blockloom-core --test cohort --test golden --test multiplayer
cargo test --locked -p blockloom-core --lib pack::
cargo test --locked -p blockloom-core --lib nav::
cargo test --locked -p blockloom-core --test codegen --test vm -- --test-threads=1
cargo test --locked -p blockloom-net --lib --test cohort --test lan --test loopback --test relay -- --test-threads=1
cargo test --locked -p blockloom-net --test loopback -- --ignored --nocapture --test-threads=1
cargo test --locked -p blockloom-net --test cohort cohort_matrix -- --ignored --nocapture --test-threads=1
```

The trace comparison needs Python 3.10 or newer. Choose a new output
path to retain the traces. For the storage measurements set `TMPDIR` to
a directory on the device being measured. The optimized build here used
a separate Cargo target directory.

```sh
cargo build --locked -p blockloom-core --example cohort_trace
cargo build --locked --release -p blockloom-core --example cohort_trace
mkdir -p target/cohort-qa
TMPDIR="$PWD/target/cohort-qa" cargo test --locked --release -p blockloom-core --test cohort -- --include-ignored --nocapture --test-threads=1
python3 scripts/compare-cohorts.py target/release/examples/cohort_trace --also target/debug/examples/cohort_trace --output target/cohort-qa/traces
trace=target/cohort-qa/traces/relay-rollback-0
python3 scripts/check-cohort-trace.py "$trace/arena.json" "$trace" --tick 169
```

The individual commands below select the native server controls,
separate player processes, impaired matches and portal checks.
Use a new fixture folder. The 3D template test requires a display.

```sh
runtime_test() {
  cargo test --locked -p blockloom-runtime --no-default-features --features dedicated --lib "$@"
}
runtime_test -- --test-threads=1 cohort:: lan:: predict:: server:: actor_identity a_clone_runs_its_own_strand_under_its_own_id_through_the_boundary routes:: navigation::
runtime_test -- --ignored --nocapture --test-threads=1 guest_prediction_oracle_matrix prediction_reset_oracle_matrix moving_platform_oracle_matrix remote_motion_oracle_matrix support_stress_matrix collision_stress_matrix
runtime_test -- --ignored --nocapture --test-threads=1 first_motion_phases integrated_solo_latency key_to_motion
runtime_test cohort::tests::processes::independent_players -- --ignored --nocapture --test-threads=1
runtime_test cohort::tests::gameplay_matrix -- --ignored --nocapture --test-threads=1
export BLOCKLOOM_PORTAL_FIXTURES="$(mktemp -d)/portal"
cargo run --locked -p blockloom-core --example portal_lab
runtime_test doorways3:: -- --include-ignored --test-threads=1 --skip doorways3::cost --skip the_3d_template_keeps
runtime_test -- --ignored --test-threads=1 portal_lab_rider_keeps
runtime_test doorways3::view::the_3d_template_keeps -- --ignored --test-threads=1
```

The admission script needs no display. Supply a different player with
the same CLI for the eighth case. The following creates a separate
stripped executable while leaving the normal debug player untouched.

```sh
other=$(mktemp -d)/player
strip --strip-all -o "$other" target/debug/blockloom-runtime
python3 scripts/check-arena-admission.py --other-runtime "$other"
```

For the stock graphical tests use a disposable display and empty
Blockloom data directory. The ferry script starts its own Xvfb and
needs xdotool. Its optional `--screenshots NEW_DIRECTORY` flag also
needs ImageMagick. The reconnect check terminates only the test's own
second client and briefly suspends the first.

```sh
python3 scripts/smoke.py --shell "$PWD/target/debug/blockloom-shell" lan server relay
python3 scripts/corpus.py --shell "$PWD/target/debug/blockloom-shell"
python3 scripts/smoke-star-ferry.py --reconnect
python3 scripts/smoke-star-ferry.py --confirmed --reconnect
just prune-target
```
