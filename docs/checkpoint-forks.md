# Offline checkpoint forks

Use a regular save slot for declared values or a stopped Workbench variation
for an independent playthrough. A Living Fresh restart begins a new world.
A carried actor can retain local state between scenes. Those choices still
work. None records which accepted event a player inspected or which present
learned from it.

A checkpoint room preserves that link. For example, a courier can hold a
recording of an intact bridge while standing beside the broken one. This
profile is for a single player on a local desktop. Every command starts and
ends with the room stopped.

## Where the behavior lives

| Step | Implementation | What to check |
| --- | --- | --- |
| A | [Ordinary saves](../blockloom-core/src/save.rs) and [native baselines](../blockloom-runtime/src/checkpoint_baseline.rs) | Switch values, restart Living or carry one actor without recording history. |
| B | [Stopped room](../blockloom-runtime/src/checkpoint_bridge.rs), [family](../blockloom-core/src/checkpoint.rs) and [disk writer](../blockloom-core/src/checkpoint/disk.rs) | Compare parent and sibling states, including payouts, before and after a fork or crash. |
| C | [Checked controls](../blockloom-core/src/checkpoint_room/rules.rs), [archive](../blockloom-core/src/checkpoint/archive.rs), [preview](../blockloom-runtime/src/checkpoint_bridge/launch.rs) and [build](../blockloom-core/src/build/checkpoint.rs) | View one recording and bring its observation into another branch. Revoke permission while viewing. |
| D | [Supply calendar](../blockloom-core/src/checkpoint/living.rs) | Fork with shipments pending. Advance only the child and check the parent after reopening. |
| E | [Travel](../blockloom-core/src/checkpoint/custody.rs) and [native installation checks](../blockloom-runtime/src/checkpoint_bridge/tests.rs) | Verify the single courier and the ticket after interrupted arrival, cancel or retry. |
| F | [Copy measurements](../blockloom-runtime/src/checkpoint_bridge/tests.rs) and [retention and recovery tests](../blockloom-core/src/checkpoint/tests.rs) | Compare full copies with ordinary saves and calendar reconstruction. Retire only unneeded state. |

## Try it in a new project

Build the local editor, shell and runtime from the same checkout. To keep
testing separate, choose an empty profile even if Blockloom is installed.

```sh
just prepare-patched-deps
cargo build --locked -p blockloom-runtime --no-default-features --features plugins,workbench --bin blockloom-runtime
cargo build --locked -p blockloom --bin blockloom -p blockloom-app --bin blockloom-shell
profile=$(mktemp -d)
unset BLOCKLOOM_RUNTIME BLOCKLOOM_PLAYERS BLOCKLOOM_STAGED_SHELL_SOURCE
export BLOCKLOOM_DATA_DIR="$profile/data" BLOCKLOOM_HUB_DIR="$profile/hub"
HOME="$profile" target/debug/blockloom --new-project
```

1. In **New project**, choose **2D** and **Checkpoint bridge**. In **Checkpoints**,
   keep archive viewing and observation import enabled. Open **Code** to see the
   Controls actor's key handlers. **Play** opens the room in another window.
2. Press **S** at the intact bridge. Press **F**, then **Enter** for A.
   Press **X** to cut the ropes. The cart goes west and you receive one coin.
3. **Tab** returns to Crossing. Press **F**, **Enter** for B, then **Right**
   four times. The cart goes east and you receive three coins. Press **S**
   to record the delivery too. Quit with **Esc**.
4. Press **Play** again. Use **Tab** to visit Crossing, A and B. The title
   gives the active name and number. The line below identifies the parent
   and its saved turn. Repeat after quitting again.
5. In A, press **H** to view the original event. The recording shows the
   intact bridge and the waiting cart. **H** cycles available recordings.
   Press **I** on the original to import its observation. A still has a
   broken bridge and one coin. Press **I** in live play to inspect that
   exact source again. **Esc** closes the archive.

Each move commits the current head. **S** keeps an immutable fork point.
Use **[** and **]** to choose a saved turn on the current branch, including
an earlier turn after the parent has moved on. **F**
can name a new branch or accept a suggestion. Names can repeat. **D** cycles
inactive branches for retirement, **Enter** confirms and **Esc** cancels.
A retired parent can no longer play. Children keep their own heads and
the family retains referenced evidence. Both the recording and the
current project must permit the operation. Enabling access later does
not unlock an older private recording.

### Try a supply route

Create **Checkpoint supply**. The two initial shipments use the existing
Living provider. Press **N** twice, save with **S**, then fork with **F** and
**Enter**. One more **N** delivers two crates to the west depot in the child.
Switch to the parent. Its depot is still empty at tick 2. Return to the
child, press **N** three more times and cross the bridge. The depot should
hold five crates and the cart should be at the east lodge.

Every branch keeps its calendar frozen between explicit ticks. Neither a
process restart nor a visit to the archive earns time. The room refuses
retirement with outstanding cargo and stops accepting ticks at 6.
At most two calendar polls run per tick, including stale or empty polls.
The provider has two command receipts, four pending slots, one tick of
backlog and a 16 KiB saved-value ceiling. Opening a cut checks the complete
saved representation against the bounded recipe.

### Make a decision using evidence

Start a new **Checkpoint supply** project. Press **N N S F Enter X S**.
The child records a broken bridge at tick 2. Try **V** without a note.
The clock and player stay put. Now press **H I** to import the parent's
intact recording. Press **V**. The child receives the two crates at
tick 3, with the bridge still broken and the salvage coin still paid.

Press **Tab H H I** to import the child's recording into the parent.
This time **V** walks one step left. The parent keeps its intact bridge
at tick 2. Both actions use the same editable rule on Controls in **Code**.
Change its three choices to test another fact or choose different actions.

### Write a different rule in the editor

1. Create **Checkpoint bridge**. Drag **when R pressed** from **Events** to
   a free part of the canvas. Snap **if the note shows** below it. Choose
   **cart delivered**, then **cut**, else **left**.
2. Play. Press **S F Enter**, cross with four **Right** presses, then
   **S**. This saves A's delivery and its three-coin payout.
3. Press **Tab F Enter** to fork B from Crossing. **R** should refuse to
   act without an observation.
4. Press **H H** to see A's delivery, then **I** to bring back the
   observation. B's cart is still waiting. Press **R** to cut the ropes.
5. **Tab** returns to the intact Crossing. Press **Tab** again to see A's
   delivered cart. Only B earned the salvage coin.

### Take the courier to another branch

Finish making branches first. Put the courier on a free bank in each
destination. A position on the span or on the cart cannot receive a courier.
Binding checks every live landing. If a branch is blocked, use **Tab**
to reach its number, move onto a free bank, then try binding again.

1. **T** asks about binding. The prompt explains that binding permanently
   disables forks, free switching and deletion. **Esc** declines without
   a write. **Enter** binds this family to one courier and one ticket.
   Pressing **F** after binding explains the restriction even on a head
   with no bookmark.
2. **T** selects a destination. Cycle with **T**, then press **Enter** to
   depart. The accepted departure puts the courier in durable transit.
   No branch has controls or a spendable ticket in transit.
3. **T** checks the landing and prepares its hidden actors. **T** again
   verifies the installed positions and activates the destination.
   **T** acknowledges the new installation and enables input.
4. **C** cancels before activation. **T** acknowledges the return to the
   source. A restart discards readiness and control grants. Follow the
   prompt to check the landing or acknowledge the current installation.
5. **P** spends the ticket once. Travel back and check the receipt.
   The two rooms' coins, carts, local positions and clocks stay local.

Travel must be enabled to operate a bound family. Restoring that permission
allows a suspended journey to continue. Revocation never releases the ticket,
grants a second courier or completes the trip.

## Build a lighthouse from Empty 2D

1. Open **Studio > New**, name the project Lighthouse, choose **2D** and
   **Empty**, then **Create**. In Actors, delete Player and Ground using
   each actor's menu. Confirm both deletions and save.
2. Choose **Project > Project settings > Checkpoints**. Turn on **Enable
   offline checkpoint forks** and **Apply**. Do this only on a project you
   want to convert. It clears editor undo. The scene file stays intact.
3. Choose **Add actor > Square** or **Ball**. Use the Inspector pencil to
   rename the actor, enter X and Y under Transform, then set Color and the
   dimensions under Appearance. The stage runs from X -520 to 520 and
   Y -195 to 205. Create the background first. For a short version, use
   the following shapes in order. The [window test](../scripts/test-checkpoint-scene.py)
   gives every Inspector input for the full 59-shape version, including
   the boat, shore, moon and railing.

| Actor | Shape | X | Y | Width by height or radius | Color | Visible |
| --- | --- | ---: | ---: | --- | --- | --- |
| Sky | Square | 0 | 5 | 1040 by 400 | `#15233C` | Yes |
| Water | Square | 0 | -138 | 1040 by 114 | `#113352` | Yes |
| Tower | Square | -144 | 0 | 93 by 184 | `#F6E5CC` | Yes |
| Band | Square | -144 | 12 | 93 by 38 | `#D75F48` | Yes |
| Dome | Ball | -144 | 138 | 34 | `#DB694B` | Yes |
| Lantern room | Square | -144 | 117 | 69 by 51 | `#091E33` | Yes |
| Glass | Square | -144 | 117 | 54 by 39 | `#28445A` | Yes |
| Lamp | Ball | -144 | 117 | 16 | `#14253B` | Yes |
| Beam | Square | 201 | 117 | 636 by 35 | `#FFE1843D` | No |
| Halo | Ball | -144 | 117 | 33 | `#FFE18459` | No |
| Signal | Ball | -144 | 117 | 17 | `#FFDD73` | No |

4. In **Code > Events**, select Beam. Drag **WHEN R PRESSED** onto the
   canvas. Open the key dropdown, choose **Record a key**, press **L** and
   snap **show myself** underneath. Repeat on Halo and Signal. One press
   changes the three actors together.
5. On Signal, add a separate **WHEN Q PRESSED** with **say** and enter
   “Keeper: Did you see a light?” Add **WHEN R PRESSED**, snap **if recorded
   visible** below it, and type “I saw the signal” in **offer** and
   “Keeper: Send the pilot boat.” in **reply**. Save. Only the recorded
   visibility of Signal can unlock this choice.
6. **Play**. Press **S F Enter L S**. A lights the lamp and saves turn 1.
   **R** still refuses because A has no observation. Press **Tab F Enter Q**
   for the keeper's question in dark B. **R** still refuses there.
7. **H H** shows the lit recording on A. **L**, **Q**, **R** and **S**
   cannot run here. Press **I**. B stays dark and offers the new answer.
   Press **R** for the keeper's response. The note identifies branch 2,
   turn 1 and recording 4. **Esc** quits. Close Studio and reopen this
   project twice. Each time, **Play** and press **Tab** three times to
   check Start, A and B.
8. In **Checkpoints**, allow **Archive in builds**. **Build** for the local
   desktop, extract the ZIP, and launch Lighthouse. Repeat steps 6 and 7
   in its separate player family. Quit, then disable **View the archive**
   in Studio and apply. Build again and run the new ZIP in the same
   disposable profile. The choice, response and note disappear. **H**,
   **I** and **R** cannot recover them. The earlier authorized build keeps
   its own permissions.

## Author a control and build

In a bridge or supply project, open **Code > Events** on the Controls actor.
Follow a single lowercase letter key press with
**checkpoint room** and a literal command. The starters bind Q to save,
W to fork and E to switch. Supply also has a V key with **if the note shows**
and two actions. That block uses the imported evidence in live play.
In **Checkpoints**, choose **Input script** to
create or attach `assets/scripts/controls.rs`. The example binds J to save
when J is free. Change the key on an existing block to free its original
letter for a script. See [the supported Rust form](architecture/blocks-and-scripts.md#checkpoint-commands).
Both routes use the same permission, phase, receipt and disk checks.

| Purpose | Commands |
| --- | --- |
| Play | `left`, `right`, `cut`, `advance` in Supply |
| History | `save`, `previous_point`, `next_point`, `fork`, `switch`, `delete` |
| Evidence | `archive`, `import`, `evidence`, `close` |
| Courier | `bind`, `depart`, `ready`, `activate`, `acknowledge`, `cancel`, `spend` |

The bound fork command chooses a numbered name. Switch and depart choose
the next live branch. The window requires confirmation for binding and
deletion. Use the built-in keys for the named fork and destination pickers.

Choose **Build** and the local desktop. Archive access in builds starts off.
Enable **Archive in builds** explicitly to grant it. The builder publishes
a new generation with its player folder and ZIP after the staged player
accepts the exact pack. A queued build checks the same editor session,
project revision and input table again before publication. Each exported
project has its own player family,
separate from the editor preview. A rebuild of the same project can reopen
that player family. No history is shipped. Each offline build uses its
own pack. Changing a project cannot revoke copies already distributed. See [offline packaging](architecture/shipping.md#offline-checkpoint-builds).

To share editable controls, use **Export this project** with a ZIP, then
**Import a game** in a disposable profile. Import assigns a new project
ID and revision. To reopen a working folder directly, keep its matching
`.blockloom/revision.json`. A missing or unreadable revision blocks Save,
Play and Build. Restore it from the same backup or import the verified
source as a new project. Import never attaches the old history.

The shell uses the same editor commands. This creates an isolated Supply
project with the input example and builds it with archive access. Find
the executable and ZIP in the final JSON result under `binary` and
`archive`. Launch the executable with the same temporary profile to play.

```sh
profile=$(mktemp -d)
unset BLOCKLOOM_RUNTIME BLOCKLOOM_PLAYERS BLOCKLOOM_STAGED_SHELL_SOURCE
export BLOCKLOOM_DATA_DIR="$profile" BLOCKLOOM_HUB_DIR="$profile/hub"
HOME="$profile" target/debug/blockloom-shell --no-state <<EOF
create-checkpoint-project {"name":"Mill run","spec":{"scenario":"Supply","archive":true,"import":true,"travel":true,"export_archive":true}}
create-system id=controls
build-game {"path":"$profile/builds"}
EOF
```

## Run the native checks

The sample flags require an absolute `BLOCKLOOM_DATA_DIR`. Use `--new`
only on the first launch for each sample. Omit `--batch` to open a window.
Run the following checks in a fresh terminal from the checkout.

```sh
export BLOCKLOOM_DATA_DIR="$(mktemp -d)"
export BLOCKLOOM_HUB_DIR="$BLOCKLOOM_DATA_DIR/hub"
unset BLOCKLOOM_RUNTIME BLOCKLOOM_PLAYERS BLOCKLOOM_STAGED_SHELL_SOURCE
player="$PWD/target/debug/blockloom-runtime"
"$player" --checkpoint-bridge --new --batch save fork=A break switch=1 fork=B right right right right
"$player" --checkpoint-bridge --batch switch=2 archive import
"$player" --checkpoint-bridge --batch switch=3 switch=2 evidence close
"$player" --checkpoint-supply --new --batch advance advance save fork=Depot advance
python3 scripts/test-checkpoint-bridge.py "$player" --interleavings
python3 scripts/test-checkpoint-authoring.py target/debug/blockloom-shell
```

Each batch writes one JSON row on open and after every accepted step.
`key=j` invokes a bound key. `point=0` selects a mark. `switch=2`, `delete=2`
and `depart=2` use branch numbers. A refused action exits unsuccessfully.
The bridge test also uses real file and directory permission failures on
Linux when run without root privileges. The optional `--interleavings`
check tries every placement of one import among a cut and two ticks
(12 orders) or four crossing steps and one tick (30 orders). Each of
the 42 cases forks a descendant, visits all three live heads with one
courier and checks that the ticket cannot be spent twice after a restart.

The authoring smoke test needs Linux, Xvfb, xauth, xvfb-run, xdotool
and a working Vulkan driver. It creates its own display and profile, runs an
authored Supply project, changes the fork block from W to B and uses W,
J and K for script-driven ticks and saves. Both a block and a Rust decision read
an imported note. It exercises Stop and reopens, builds with and without
archive access, launches an extracted ZIP, checks revocation during
viewing and kills its own exported window during transit. Finally it
imports an editable source ZIP, runs the edited controls on a new
family and compares the original preview and player files byte for byte.

To check the binding prompt and the lighthouse through actual windows,
install ImageMagick, Tesseract with English data, Python Pillow and Xlib,
and dbus-run-session. Use the native binaries built above. Both scripts
start private displays. The lighthouse test only operates Studio through
the mouse, keyboard and normal window close events. It reads project
and save files to check the result. Remove `--keep` to discard its
temporary directory, including the screenshots and two export generations.

```sh
python3 scripts/test-checkpoint-authoring.py target/debug/blockloom-shell --verify-hud
python3 scripts/test-checkpoint-scene.py target/debug/blockloom --keep
```

For the Rust checks on Linux x86-64, give each test binary an empty home.
This leaves the build tools on the normal Cargo configuration. The real
export test also needs the local player built above.

```sh
scratch=$(mktemp -d)
export TMPDIR="$scratch"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="$scratch/run-isolated"
cat >"$scratch/run-isolated" <<'SH'
#!/bin/sh
set -eu
HOME=$(mktemp -d)
export HOME BLOCKLOOM_DATA_DIR="$HOME/data" BLOCKLOOM_HUB_DIR="$HOME/hub"
export XDG_DATA_HOME="$HOME/data" XDG_CACHE_HOME="$HOME/cache"
export XDG_CONFIG_HOME="$HOME/config" XDG_STATE_HOME="$HOME/state" XDG_RUNTIME_DIR="$HOME"
unset WAYLAND_SOCKET WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
unset BLOCKLOOM_RUNTIME BLOCKLOOM_PLAYERS BLOCKLOOM_STAGED_SHELL_SOURCE
exec "$@"
SH
chmod 700 "$scratch/run-isolated"
export BLOCKLOOM_TEST_PLAYER="$PWD/target/debug/blockloom-runtime"
cargo test --locked -p blockloom-core --lib -- checkpoint save::tests project::tests:: pack::tests:: change::tests:: --include-ignored --test-threads=1 --nocapture
cargo test --locked -p blockloom-core --test verbs --test simulation --test golden
cargo test --locked -p blockloom-core --test vm --test codegen -- save scene key_press
cargo test --locked -p blockloom-runtime --no-default-features --features plugins,workbench --lib -- checkpoint_baseline checkpoint_bridge ordinary_save_guard --include-ignored --nocapture
cargo test --locked -p blockloom-runtime --no-default-features --features plugins,workbench --lib -- living::tests:: once_per_saved_world_door a_saved_machine_goes_on --skip what_a_frame_costs
cargo test --locked -p blockloom-app --lib -- commands::checkpoint shell::tests::
cargo test --locked -p blockloom-app --test idle_save --test layout --test stream
cargo test --locked -p blockloom -p blockloom-hub
```

## What the native checks measure

The ordinary slot test starts from literal unbranched JSON files. It loads
8 units from the default slot and 12 from Night, updates Night to 13, and
starts two more processes. The default file must stay byte-identical,
the older actor data and credits must survive, and no checkpoint family
may appear.

The baseline uses Workbench to switch between the ordinary and winter
save branches. Each starts at zero and ends with its own stock, 4 and 10.
Fresh restarts Living at tick 0 with seven units. The earlier world remains
available until a replacement save, then survives in the retained copy.
The scene test visits both scenes again in 2D and 3D, comparing raw actor
count, transform and the carried variable. Use these features when the
player only needs independent progress, a fresh start or continuity of
one object between scenes.

The checkpoint tests separately check a parent before and after both
forks, the exact dispatch event, the stored calendar, actor identities,
the current holder, control and the spend receipt. A writer subprocess
exits without unwinding during a partial write, after file sync, after
publication and after directory sync. Each of the four boundaries runs for
first creation, play, saving a mark, importing an observation, fork,
retirement, binding, departure, readiness, activation, cancellation,
acknowledgement and spending. The 13 operations give 52 interrupted writes.
Two reopens and a retry distinguish the
old state from the committed state. Damaged inputs include valid checksums
over invalid ancestry and retained evidence. The tests keep unrelated
files and never promote abandoned writes. The ordinary save test also puts
a readable file back after a failed read. Queued writes stay blocked until
a successful reload of that slot.

### Full families and recovery

Run the real-size cases alone with the same isolated runner and
`BLOCKLOOM_TEST_PLAYER` setting. These are opt-in because they write
and verify complete 8 MiB documents many times.

```sh
cargo test --locked -p blockloom-core --lib -- checkpoint::tests::capacity:: checkpoint::custody::tests:: --include-ignored --nocapture --test-threads=1
```

The writer counts the 32-byte checksum and all serialized history,
including inactive cuts, observations and trip receipts. With two live
depots at tick 2, each owes four steps. Each reserves 512 bytes for a
visit plus 128 per step, a combined 2,048 bytes. Ordinary growth must
leave another 1,024 bytes. An accepted departure normally leaves another
512 bytes. A settled source can use a pending destination's own visit.
Every departure leaves at least 512 bytes. The widest encoded change
after departure, including refreshed readiness, landing, acknowledgement,
reopening and spending, fits in 315 bytes. The size test includes 20-digit
fields and growth of the request hash. A fresh cancellation remains
recorded. Repeated new journeys can exhaust the family. A refused
departure leaves control at the source.

| Case | Boundary in bytes | Expected result |
| --- | ---: | --- |
| Cold read | 8,388,608 | One below and exactly at open twice. One above refuses twice. No replacement. |
| New mark with two tick-2 heads | 8,385,536 | One below and exactly at commit. One above preserves the old file. |
| New transit between those heads | 8,386,048 | One below and exactly at can finish, return and settle. One above preserves the holder. |
| New transit after both heads settle | 8,388,096 | Cancel one byte below. Activate exactly at the bound. One above preserves the holder. |

The fixture builds its prefix with the room reducer and calibrates using
legal recording grants and names. The final operations go through the
real file writer. The cold read cases also use valid, checksummed V1
documents whose sizes reach the outer limit. A reader can open a full
document even if the writer would refuse to add more history to it.
A separate test gives a full family to the native
Supply player. The crash matrix interrupts 14 writes at four boundaries
each. It covers cancellation in transit and after readiness, retry,
activation, refreshed grants and the single spend. Linux also imposes
a file-size limit on one disposable child during readiness. That write
returns `EFBIG` independently of the logical family cap.

### Full copy cost

One Linux x86-64 run on a shared Core Ultra 9 275HX, Btrfs under
`/var/tmp`, Rust 1.100, unoptimized test build, debug information off.
The table uses 31 fresh families per room. Times in milliseconds include
the synchronous file operations. Bytes are maxima for file contents,
including the family marker. Peak counts the old and staged documents
together. It excludes allocator overhead, directory entries, filesystem
metadata and unrelated artifacts.

| Operation | Median ms | p95 ms | Bytes kept | Peak bytes |
| --- | ---: | ---: | ---: | ---: |
| Bridge ordinary save | 1.420 | 3.142 | 280 | 280 |
| Bridge saved root | 1.821 | 3.851 | 950 | 1,455 |
| Bridge fork A | 1.750 | 4.244 | 1,211 | 2,118 |
| Bridge fork B | 2.015 | 3.423 | 1,471 | 2,643 |
| Bridge reopen | 0.192 | 0.267 | 1,471 | 1,471 |
| Supply ordinary save | 1.396 | 2.823 | 3,702 | 3,702 |
| Supply saved root | 4.829 | 6.178 | 7,680 | 11,667 |
| Supply fork A | 6.480 | 6.973 | 11,310 | 18,954 |
| Supply fork B | 8.278 | 9.111 | 14,942 | 26,211 |
| Supply reopen | 2.301 | 2.484 | 14,942 | 14,942 |

The ordinary write stores the same room value in one declared global,
without provenance or family guarantees. Supply starts the timed portion
at tick 2 with both shipments pending. Reopen here times lock, read,
decode and validation after dropping the session in the same process.
The separate process tests check cold recovery. Filesystem cache state
was uncontrolled.

Three earlier development runs of the same workload were slower. Across
all four runs the two fork medians ranged from 1.750 to 12.573 ms on Bridge
and 6.480 to 18.941 ms on Supply. The slowest fork p95 was 79.827 ms.
The table shows the last run. JSON encodes the request hash as integers,
so different family IDs can change the byte count slightly.

Serializing and decoding all seven Living cuts (23,414 bytes) took
0.765 ms median, 0.854 ms p95. Reconstructing and validating all seven
calendars from their fixed recipe took 2.431 ms median, 2.577 ms p95.
Replay remains an integrity check for this provider. Each retained cut
adds a full value and every write checks the family. These small-room
measurements establish neither large-world scaling nor a release budget.

## Ownership and limits

The storage root is `blockloom/checkpoints` below the chosen data directory.
Samples use `bridge` and `supply`. Authored rooms use `PROJECT_ID/preview`
and `PROJECT_ID/player`. Shape scenes append the version of their ordered
actors, components and key actions. Renaming an actor, moving a strand or
changing archive permissions keeps the version. Rule or geometry edits
leave the earlier family in its own directory.
Each family has a UUID marker held under a native
exclusive file lock and one checksummed `heads` document.

| Identity | Meaning inside the family |
| --- | --- |
| Branch number | Allocated once. Names can repeat, including after retirement. |
| Point | Branch number and local turn. A fork records its parent's exact saved point and starts its own turn 0. |
| Accepted event | Family UUID and sequence in the writer's order. A cart payout keeps the event and the point where it happened, even in descendants. |
| Recording | The event that sealed a point, with the read and import permission at that moment. A recording can witness a much earlier cart payout. |
| Observation | A separate import event, the recipient point and the precise source recording. Decisions look up that recording again. |
| Courier and ticket | Family roles issued at binding. Travel and spending are recorded outside all the room copies. |

For example, cutting the ropes in A can produce the third accepted event
at A's turn 1. Saving it is a fourth event at the same turn. If another
branch records an identical cut, its payout and recording still have
different identities. The Living clock advances only with a tick action.

Each head and saved turn owns a complete independent value. In a fixed
room it contains
the project identity, courier position or landing anchor, bridge, cart,
dispatch outcome and accepted payout, coin count, optional full Living
calendar and named state, plus any imported observation. The sealed mark
also records its read and import grants. The family owns non-reused branch
numbers and birth order, immutable origins, selection, the last exact
request receipt, and courier and ticket custody including all trip phases.
A ticket for a write contains the family and expected revision. A repeated
last request returns the previous decision only with permission. Older or
changed requests must refresh. Reopening never grants controls through a
historical acknowledgement.

An authored shape head contains each actor's visible flag and color, the
version of its fixed scene and key program, a dialogue key and any note.
The player rechecks access and the source fact before offering, selecting
or displaying a protected line. A denied export replaces both texts and
the condition with a fingerprint. Archive playback suppresses dialogue.
These scenes have no courier, scripts, bodies or running clocks.

The actor roots are projections of the stopped values. The room checks all
raw actor identities, the one control marker, transforms, visibility
and the empty effects queue before admitting a turn. Historical sprites
have no actor IDs, input, audio or gameplay logic. No solver, arbitrary VM, guest, plugin, external effect,
live device or network authority runs inside a cut. Authored controls are
checked input mappings. Unsupported handlers and providers refuse Play
and Build.

Every commit checks the entire family, including pinned marks of retired
parents. It stages a full candidate on the same filesystem, flushes it,
checks the predecessor again, replaces the document and syncs its directory
on Unix. The document is limited to 8 MiB, with admission checks for
[recovery and pending deliveries](#full-families-and-recovery).
The old and staged documents together use at most
16 MiB plus the marker. Unrelated files and abandoned staging files remain
untouched and may use additional space. Restore a verified copy into a
separate profile if a family is unreadable. Even an interrupted first save
can leave a directory without a committed head. That directory is refused
on both open and creation. No partial write is guessed to be current.

Retirement removes the inactive head and its unreferenced checkpoints in
one write. A retired parent retains its branch number, name and every
checkpoint needed by descendants or evidence. A missing required record,
invalid reference or cycle rejects the family. Revoking read access never
removes a retained source. No automatic repair or migration runs.

This lane does not capture physics, VOXEL, arbitrary Living recipes, wall
time, queued external actions or a running world. It does not merge or
reverse history. No multiplayer, web, mobile, VR, cross-device authority
or cross-platform durability claim is made. The file checks detect damage
and stale writers under the local single-writer contract. They do not
protect against a hostile local user rewriting both files or rolling back
an entire profile.
