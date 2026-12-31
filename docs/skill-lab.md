# Skill Lab

## In Studio

Open a local project as its sole editor, stop Play and save your changes.
Select an NPC in Actors and choose **Tools > Skill Lab**. The command palette
also opens Skill Lab. Studio needs its matching native player beside it.

For a worker with existing code, see [Binding routines](skill-routines.md).
For a worker with an empty canvas use the station workflow below.

1. Bind Station A and B to two different markers. Each button cycles through
   actors. Choose an axis, the effect on the receiving station, a tick budget
   and the speed of each approach. The input is the worker's own coordinate
   at Start. Set the negative and positive rows to A, B or Wait. Set a
   fallback for zero or tied practice results. **Save draft** keeps these
   choices locally against this saved project version.
2. Use layouts you own. Give matching actors unique, identical names across
   scenes. The open scene is always a check. Cycle other scenes through
   Skip, Practice and Check. Keep all derivatives of the same scene together.
   With no Practice layouts this is manual authoring. With Practice layouts
   the editor also fits a two-row table from actual outcomes.
3. **Run comparison** plays private copies. **Pause on claim** stops the
   first attempt at a real job grant. Continue resumes the same test.
   Cancel stops and reaps the child and retires the private folder.
4. Compare the two fixed choices, Side, Manual and any Fit on each check.
   A completion needs an arrival, a matching grant, an accepted finish
   and exactly the chosen station moving by one metre in 3D or 60 pixels in
   2D within the budget. The test clock includes observation after service.
   A failed route must leave the stations alone and release the worker.
   **Replay pairs** repeats the split from scratch and compares every check
   trace. **Save results** writes a separate local JSON review.
5. **Edit** invalidates the comparison. **Reject** drops the proposal.
   **Apply manual** explicitly installs the authored rows. **Accept fit**
   appears only after strict gains over every control with no individual
   loss. Both paths require completion on the current layout. Application
   adds a Start strand and ordinary test to the worker, and a job and
   receiver to each station. Existing jobs retain their keys, availability
   and completion messages. Empty messages are filled in. Check the
   generated blocks in Code. Edit > Undo reverses this single edit.
6. Reopen the same actor on the same machine for **Roll back** or
   **Export scene pack**. Rollback restores the three prior actors as a
   new edit only against the matching saved files. The local receipt is
   outside the project. Export writes the current scene alone to a fresh
   folder under the app's skill-exports directory and displays its path.
   The standard game pack contains ordinary blocks and the service test.
   No fitter, review, practice variants or editor process is needed to play it.

### Supported scope

This adapter creates one two-routine comparison in a stock 60 Hz layout
with up to 256 actors and 16 selected scenes. It deliberately rejects
competing strands, extra jobs, systems, plugins, shared sessions, living
simulations and multiplayer. For 3D use an AI motor with a colliding
controller, a pathfinder, primitive actors and optionally flat native
Terrain at up to 257 samples. Stations must be nonphysical markers.
External height grids, holes, painted data and foliage need a separate
asset projection. The native test pack has no project plugin host.
A VOXEL viewer cannot supply its collision or navigation through this
adapter. The test `refuse_voxel_viewer_before_starting_a_player` reproduces
that refusal. This says nothing about VOXEL gameplay in the ordinary player.

The split is fixed before fitting. Studio rejects shared actor or scene IDs,
matching obstacle shapes, matching body dimensions or matching distances
between stations across Practice and Check. These conservative checks can
reject unrelated layouts. Studio has no general ancestry database for scenes
reconstructed with new IDs. Do not use related layouts across splits.
Changing the draft or a saved source requires fresh review. An edited
accepted graph is ordinary project content and invalidates the local
rollback receipt. Keep project history for longer term recovery.

### Mountain signal

Open a copy of [signal](../tests/skills/signal). The two 3D layouts have
no strands. Both use native Terrain, solid barriers, a stock worker and
two existing jobs. Select Scout. Use North post as A, South post as B.
Observe Z, lower the receiving post, choose 240 ticks, assign negative B
and positive A and leave zero at Wait. Set Pass to Check. Use Pause on
claim to interrupt, then turn it off, run again, replay and inspect the
other route in each layout. No training is required. Apply manual or reject.

### Controlled admission fixture

Open a separate copy of [control](../tests/skills/control). Select Mira.
Use the default X, raise, 180 ticks and A/B rows. Check Ridge alongside
Quarry. Practise on Garden and Depot. The nearer station is deliberately
blocked. Fit should propose B/A. Either constant completes one check, Side
and the supplied manual rows complete neither, and B/A completes both.
This exercises the positive admission path only. A creator can write the
same inverse rule directly. It is not evidence of a learning benefit.

## Terminal workshops

Use this optional local terminal editor to make a single-helper 2D workshop.
It produces an editable Blockloom project and an ordinary native game pack.
The editor and its practice data stay outside the game. Normal Play still
uses blocks. No network, account, traces or installed models are needed.

### Start

From a prepared checkout with a trusted native Blockloom player, run

```sh
just prepare-patched-deps
cargo build --locked -p blockloom-runtime --bin blockloom-runtime
cargo build --locked -p blockloom-core --example skill_lab
lab=target/debug/examples/skill_lab
player=target/debug/blockloom-runtime
"$lab" "$PWD/my-workshop" "$player"
```

With a current player you can also use `just skill-lab my-workshop target/debug/blockloom-runtime`.
Use a fresh folder **outside** any project, asset tree or save directory.
Choose `orchard` or `gatehouse`. The Lab copies that template to
`workshop.json`. Use only fictional data you own. Only the generated actors
and fixed block vocabulary can enter a practice run. No existing gameplay
project, script, plugin, recording or save file is a practice source.

## Author a choice

Choose `edit` and type a field name and its JSON value, for example
`budget 130`. For related changes, edit the JSON file together before
opening the Lab. The two routines are keyed by Left and Right regardless
of declaration order. Each has a station, unique job, speed in pixels per
second and optional switch opening tick. With a switch, the worker must
reach the route's button and press it during the 45-tick window before
walking to its lock. Set `switch_at` to null for a direct route.

The Skill Choice reads two public bits at start. Signal 0 through 3 gives
low/low, low/high, high/low or high/high (mark then phase). Signal 4
means unknown. Use `observe_mark` and `observe_phase` to mask inputs to low.
Unknown or unsupported readings always wait. The four `manual` entries
are Left, Right or Wait. For example, try
`manual ["Right","Right","Left","Wait"]`. The two `permitted` flags
remove routines. Choose a permitted fallback for missing rule inputs,
unresolved fits or an unavailable rule choice. A masked observation can
represent incompatible jobs. Leave fallback at Wait when in doubt.

Choose the named `parcel`, recipient convention and deadline. Matching
bits require the left station unless `reverse_recipe` is true. The right
station takes the other orders. The informed rule applies this recipe to
observed bits. One delivery means that the correct station received the
parcel before both the workshop budget and family window elapsed at 60 Hz.
A refusal, late arrival or timeout scores zero. A missing test verdict
invalidates review. The lab supports a level top-down navigation floor,
one worker, static stations and endpoint service only.

Choose `author`, then `preview` and `accept manual` or `accept rule`
to skip fitting. Open the printed project in Blockloom and press Play.
The light disk is the helper, orange disks are switches and the green
station is the recipient. The helper reports its outcome. The project
contains editable blocks, including the Skill Choice v1 variable and
conditional rows. Copy the project outside the immutable revision before
editing in Studio. Such edits have no Lab qualification.

## Compare and decide

Choose `practice`. The editor tries each permitted routine on all four
signals for each practice family, fitting a four-row table by accepted
deliveries. A tie uses fallback. The held-out plan is fixed before fitting.
Keep all descendants under their original family. Supply independent
lineages, obstacle layouts, body radii, goal positions and deadlines.
The validator checks declared lineage and rejects shared dimensions or
identical and reflected wall sets. It cannot establish ancestry from
dishonest metadata. Repeated inspection or tuning against a family
makes it development data. Use fresh families for further claims.

Each evaluation family has four clear cases and eight challenges. They
cover a blocked floor, closed spot, replaced claim, interrupted transfer,
wrong parcel, fresh retry, and two unknown inputs with opposite recipients.
Every column starts each row in a new native headless process. The panel
lists deliveries, decisions and elapsed ticks including failures. Use
`replay 6` to rerun all arms on the stale claim and inspect the tickets,
arrival, switch, custody and terminal evidence. A fixed tick is a game
cost, not a CPU benchmark.

`reject` drops the review. `edit` discards it and changes the draft.
`accept fit` requires a strict gain over every control with no lost
control success and a matching rerun. Expect the informed rule to tie
on the supplied tasks. Use `accept rule` to keep it. No review
automatically edits the active project.

Each acceptance adds a generation and updates `active.json` after checking
the draft, prior generation and playback parity. Use `rollback 1` to
reactivate receipt 1 while preserving both versions. Keep review and
parity evidence private. Only distribute the approved `game.pack` with
a compatible player. This workflow does not qualify packaged installers,
web, Android, multiplayer, continuous path constraints or concurrent workers.

## Reproduce

```sh
python3 blockloom-core/examples/skill_lab/workflow.py "$lab" "$player"
"$player" --test my-workshop/v1/project --name "Check service"
"$player" --test my-workshop/v1/game.pack --name "Check service"
```

## Native headless reference run

These are constructed single-worker cases. Every family contains four
clear orders and eight challenges. The four clear orders and retry are
deliverable. The seven other challenges stay in the denominator. The
authored defaults and the fit made identical choices on all paired cases.

| Workshop | Practice families | Evaluation families | Play | Stock | Rule | Manual | Fit |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Orchard | nursery, hedge | terrace, store | barn | 6/24 | 10/24 | 10/24 | 10/24 |
| Gatehouse | postern, bailey | keep, drawbridge | arch | 4/24 | 10/24 | 10/24 | 10/24 |

Each practice split tried both routines on the four known signals in
each of two families, with eight deliveries in 16 attempts. Each evaluation
split ran four policies on 24 matched cases, or 96 fresh episodes.
The exact walls, radius, distance and goal windows are in
[orchard.json](../blockloom-core/examples/skill_lab/orchard.json) and
[gatehouse.json](../blockloom-core/examples/skill_lab/gatehouse.json).

Each held-out family had five deliveries for Rule, Manual and Fit.
Stock made three per orchard family and two per gatehouse family.
Total elapsed ticks were 1004 for stock and 1096 for each other orchard
arm, then 1640 and 1776 respectively at the gatehouse.

The accepted rule reached the press at tick 61 and the press took
the spindle at tick 62. The keeper pressed the east switch at tick 55,
arrived at tick 91 and transferred the key at tick 92. Cold project and
pack tests finished at ticks 66 and 96 respectively. Acceptance checked
all four known inputs plus unknown with temporary diagnostic copies of
both artifacts. The exported pack contains the ordinary service test,
without diagnostic strands, practice worlds or review records.

The original test player was a local Linux debug build from the optical finish
worktree with the same AI, jobs and Approach sources as base 9717fa24.
Its SHA-256 was
`54f0a274af09fca5d609313de39df7e4a8310a98c94f51ef6f9e008f9719be36`.
Older players without JobSpot fail to load these projects. The checks
cover regular 2D and 3D headless smoke runs and persistence of an
unresolved VOXEL viewer record. No VOXEL adapter or network session
was launched.

## Studio verification

The original five commits through `3aebbaaa` above `9717fa24` supplied the
CLI, finite workshop templates, comparisons and versioned project writer.
The earlier templates have their own observation and service contract.
Studio does not interpret the templates. The shared editor module owns
typed choice, fitting and loss / tie veto. The GPUI adapter uses actual
project actors, stock JobSpot and Approach, and a directed movement effect.
It cannot train an arbitrary existing script or authorize a plugin.
The only player change is an opt-in headless test pause at a Board grant.

The Linux native rerun at source revision `dbe26a16` used the local player
built from this branch (player sources unchanged since `ad837c68`).
The player SHA-256 was
`0beeea4d0ca6444e7ebbc47e153398040f963a8b8643472f58ee08a72fa2dce7`.
The Studio SHA-256 was
`a3ce48f06a5e80d6732f0264ab57dff1e38e8d2a0a522f8a382fdbebe917b76d`.
The CLI rerun used this same player. Both original practice panels and all
four candidates' traces on each of the 48 checks matched the first run.
Only the player fingerprint changed. See [the complete case tables](skill-cases.md).
Both attempts to accept Fit were refused. Explicitly choosing Rule produced
packs passing the service checks at 66 and 96 ticks outside the checkout.

The Studio check results below give the station and elapsed test ticks.
Parentheses indicate no route, no acceptance and no movement of the post.

| Fixture | Check | Always A | Always B | Side | Manual | Fit |
| --- | --- | --- | --- | --- | --- | --- |
| Signal | Basin | (A 16) | B 76 | (A 16) | B 76 | none |
| Signal | Pass | A 95 | (B 15) | (B 15) | A 95 | none |
| Admission | Quarry | (A 14) | B 79 | (A 14) | (A 14) | B 79 |
| Admission | Ridge | A 93 | (B 14) | (B 14) | (B 14) | A 93 |

Signal was authored with no practice examples. Scout saw Z of -1 or 1.5.
The selected post went from Y 1.5 to 0.5. The other stayed at 1.5.
A live grant was interrupted at tick 2. Project and scene digests matched
before and after cancellation and replay. The exported Basin scene also
played with rendering on a private X server with software Vulkan. Removing
Terrain collision from a copy made the real service test fail at tick 248.

For the controlled fixture Garden returned (A 14), B 68 and Depot returned
A 74, (B 14). Each successful beacon went from Y 0.75 to 1.75. The saved
project and exported Quarry both completed at 79. Another run with Mira
at X -1.2 instead of -1 completed both at 81. Rolling that saved version
back restored the project and scene files byte for byte. First save of
the compact fixture expands defaults, so rollback on that copy restored
the authored actor data with different formatting. After a review, editing
Quarry's radius on disk from 0.36 to 0.37 prevented acceptance. Reopening
the panel without reopening the changed project also refused the mismatch.

Use copies of the fixtures and the Studio steps above. To audit each run,
save results in the panel, apply the intended rows, reopen Studio and
export the active scene. Supply the resulting files to the optional check.

```sh
python3 tests/skills/verify.py "$player" "$review" "$project" "$pack"
cargo test --locked --profile dev -p blockloom -p blockloom-runtime -p blockloom-hub --bin blockloom --bin blockloom-hub
```

The two desktop binary test targets passed 481 and 4 tests respectively.
The private pointer grab and audio output tests were ignored by default.
There is no live VOXEL, network, mobile, web or performance qualification.
