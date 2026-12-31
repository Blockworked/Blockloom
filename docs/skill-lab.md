# Skill Lab

Use this optional local terminal editor to make a single-helper 2D workshop.
It produces an editable Blockloom project and an ordinary native game pack.
The editor and its practice data stay outside the game. Normal Play still
uses blocks. No network, account, traces or installed models are needed.

## Start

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

The test player was a local Linux debug build from the optical finish
worktree with the same AI, jobs and Approach sources as base 9717fa24.
Its SHA-256 was
`54f0a274af09fca5d609313de39df7e4a8310a98c94f51ef6f9e008f9719be36`.
Older players without JobSpot fail to load these projects. The checks
cover regular 2D and 3D headless smoke runs and persistence of an
unresolved VOXEL viewer record. No VOXEL adapter or network session
was launched.
