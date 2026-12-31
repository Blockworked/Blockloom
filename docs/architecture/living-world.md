# Living world

A game can have a world that goes on when nobody is there: settlements that
grow and trade, named people who travel and remember, herds, weather, anything
that can be counted and named. It is off until the project turns it on, and it
knows nothing about any one kind of game. `blockloom-core/src/living/` holds
all of it that isn't on screen. It has no actors, cameras, frames or files in
it, so it runs the same in the player, a dedicated server and a test.
`blockloom-runtime/src/living.rs` runs it in a game, and `blockloom-gpui/src/living.rs`
is the panel it is made and looked into with. The samples `two-villages`,
`wild-meadows` and `thaw-valley` (`blockloom-core/src/physics/sample/living.rs`)
are the ones to start from.

## What it is made of

- **Regions** hold whole numbers of **resources**, up to a limit if they have
  one, and **fields** (a number or words).
- **Entities** have a name, a home, a kind, their own stock, fields,
  relations and what they know. They are in one region, on the road, or gone.
- **Routes** join regions and take time. Nothing moves between regions
  without one. Goods on the road are held by the trip and by nothing else.
- **Rules** have a trigger (every so often, a signal, an arrival, a stock
  crossing a line, chance), an optional condition, and steps. All of a rule's
  steps happen or none do, and a rule that couldn't run says why. One that
  was set off once can try again (`retry`) until it gives up, which is noted.
- **Commands** are the same steps, asked for from outside.

`spec.rs` is the document a creator writes. `rules.rs` checks it, with a fix
in every message, and compiles names to indices. `expr.rs` is the formulas:
integers only, no floats, and no way to read a frame or a clock.

## One order

`world.rs` is the one authority. Everything that happens has a `Key`: tick,
round, phase, region, class, maker, number. The whole world runs in that order
and no other, one transaction at a time. What an event sets off in the same
tick comes a round later, so nothing happens before its cause. An `EventId` is
the region that made it and that region's own count, so ids don't depend on
what else is going on.

`World::run` hands events out until the world reaches its clock or its caller
says stop. It asks between events and never inside one. Stopping changes when
things are worked out and nothing else. `calendar.rs` keeps what is due three
ways (a wheel, a heap, a plain list) which hand out the same order; the wheel
is used because it measured fastest, see `benches/living.rs`.

Dice are keyed (`rng.rs`): a draw depends on the world's seed, the event, and
which draw it is, never on how many others were made. A random rule waits a
drawn amount of risk and uses it up at its current rate, so a rate that
changes halfway keeps the odds of the time already waited.

A steady rule marked quiet ("5 grain every 6 ticks") is a law: it is worked
out in one go when somebody looks. `rules.rs` decides which rules can be, and
keeps the reason when one can't. Everything else runs event by event. There is
no approximate mode.

## Being asked twice, late or in between

A command has a sender and that sender's number. A repeat gets the first
answer. The same number for something else is turned down, and one older than
the receipts kept is turned down too, never run again. `once` does a thing
once in the world's life. A command can carry the region revision or the
owner number it was worked out from (`seen_region`, `seen_owner`) and is
turned down when the world moved on. The owner number goes up on every move,
also back to where somebody was.

A command happens where the world has got to, not where its clock is, because
that is what whoever asks can see. So it doesn't wait for a world that is
behind: what is due before it in the same moment is worked out on the spot, up
to 256 events, and only a moment more crowded than that makes it wait.

## Finite materials

An optional `LivingSpec.materials` names a region and a finite field. With
the living world off the recipe stays in the project. With no recipe, ordinary
worlds keep their existing file format and can still jump between sparse
events. See `blockloom-core/src/living/materials.rs` for the connection to
`crate::matter`.

Each valve and heater reads an ordinary whole-number field on that region.
Give each one a starting number. Positive opens or heats, zero closes or
cools. Use the usual **set field** block or a rule. A text assignment to a
control refuses its whole transaction. A control written at tick N first
affects the interval ending at N + 1. All rounds at N run first, followed
by the material step and then the Weather phase at N + 1. A failed step
leaves the inventory, clock frontier and pending interval in place. The
inspector shows the reason and the controls can still be changed.

Read **water of @right** with the Living world field reporter. The `@`
selects a store by its exact cell ID. Read `capacity`, `heat`, `wet`, `hot`,
`stress`, `failed`, `open`, `changed`, `topology` and `tick` the same way.
`moved` reports the last installed position observed for a [terrain
site](materials.md#terrain-sites). It gives 1 for the second position.
`supported` counts just the load from other cells. `first_wet` gives the first
wet tick, zero for an initially wet cell and -1 until first wetting.
`temperature` plus stored `latent` gives `heat`. The field totals `supplied`
and `removed` count external heating and cooling across all cells.
Flags are 0 or 1. Amounts are integer gameplay tokens. The reporter returns
text above the exact integer range of a block number. Store targets are
read-only. The region's stock, actor Moisture and VOXEL levels are separate.

This field always keeps every cell. There is no camera test or coarse
update. One whole interval counts as one event against the existing work
budget. A world coming back after time away admits only the room left
under `away_limit`, including previously pending ticks. The inspector shows
the debt and how many ticks did not count. A bound on work between events
does not bound the cost of one large field.

With actor drives, the runtime's `run_fixed_step` accepts at most one
material interval before the next physics step. Pausing or rebuilding
holds the next interval. Same-tick work can still settle. Remaining
intervals stay owed through save and reopen.

Field-only saves use format 2. The field, its accounts, the region controls,
the clock debt and the event cursor share one checkpoint. The digest
also covers the name tables and limits on commands and events. The journal
records the cursor before each command, even between two events on the
same tick. Reloading resumes from that accepted cut. A reused command ID
or `once` name with a changed payload is refused. The recipe and clock
are pinned, including when the world keeps its old rules. Restore the
matching project or start a new world to change them.

Format 3 is reserved for [shared saves](materials.md#shared-saves).
These are independent explicit copies with one linked provider. A partial
copy cannot run, append events or replace a settled world.

Run `cargo test --locked -p blockloom-core --test living_materials` to
exercise the calendar, block reports, controller failures, interrupted
ticks, save repair and legacy format.

## On the road

A trip counts the ticks it still has to go. `hold` stops it where it is, until
a tick or until `release`, and it goes on with what it had left. A shut route
stops nobody halfway: who comes to the end of it waits there. Somebody on the
road can be sent back, and their old arrival is gone with the trip that made
it.

## Rules that change

A save holds the exact rules it has been running. When the project's rules are
different, the world takes them up from the end of the current tick and keeps
a note, or goes on with its own (`changes`). Nothing that happened is worked
out again under new rules.

## On disk

`store.rs`. One folder per save, beside the save file: a whole copy, and a
journal of what was accepted since, one checked line each. Writing happens on
its own thread (`Keeper`). The game thread only copies what changed since the
last time, because entities and history are shared until they do.

- Half a line at the end never counts and is cut off before the next one is
  written. A bad line in the middle, a missing file or a copy that comes out
  differently is reported, and the files are left as they are.
- The copy before the newest stays with its journal. A bad newest copy is
  worked out again from it, checked against its digest and written anew, so
  the older one is still good for the next time.
- A disk that says no is reported and tried again. The lines wait in the
  store, which knows which of them were written, so none is written twice.
- One game at a time has the world. The lock is a file beside the folder and
  not in it, so it holds while the folder itself is moved.
- A new world never takes the place of an old one by itself. **Starting over**
  (`Store::start_over`) puts the old folder aside only once the new world is
  kept, and until then a crash comes back to the old one. The last three put
  aside that way stay, numbered upwards. One that couldn't be read is put
  aside as damaged and never cleared away.

A browser has no folders, so `shelf.rs` keeps the same copy and journal as text
under names. The journal says which copy it follows. Each tab signs what it
writes, and one whose world was taken over by another tab stops writing and
says so.

`World::digest` names everything rules can see and everything still to come.
Two worlds with one digest go on the same.

## In a game

The world belongs to whoever has authority: the game itself, its integrated
server or a dedicated one. A LAN guest runs none and is sent none, only the
actors that stand in for it, like any others.

Two systems run it each fixed step. `ready` has the save's world open before
the first block reads it. `step` hands over what blocks asked, moves the
clock, and works for at most `step_micros`. Time is counted in whole fixed
steps, so frame rate and camera never come into it. With `policy: host` it
goes on while the game is paused, by the machine's own clock. With `away` it
catches up on the time the game was closed, up to a limit, a bit each step. A
computer that slept for more than 30 seconds with the game open counts as
closed. A clock set back counts as no time at all.

What is left to do is the debt the panel shows. A world that can't keep up is
never more than `limits.behind` ticks late: its clock waits, and the panel says
for how long. Time away has its own limit and isn't held to this one.

**Near and far** (`living/near.rs`) are one world. When a player is within a
region's radius its people get actors: clones of their kind's actor, placed
around the center or along the road they are on, up to `limits.near`, the
nearest first. At most eight appear in one look, ten looks a second, so
walking into a town is no hitch. After time away nobody appears until the
world knows where they are now. An actor
is lent to a person and owns nothing. It can fall over, be deleted or be left
behind with its scene, and the person goes on. `forget` and `leave` give the
actors back. Crowds are the same for a count: twelve deer on screen for
`stock.deer`, with no names. Whether an actor is loaded, drawn or simulated is
up to streaming, visibility and physics as for any actor. None of them is
asked whether the region goes on.

**Blocks and scripts** use the verbs in the Living world section of
`verbs.rs`. Reporters read the world as it is. Statements are commands from
the actor that runs them, answered by the next step in `living answer`.
A rule's `tell` step is a broadcast.

**Saving**: with `saves: always` the journal is marked every 5 seconds and the
world copied every two minutes, or sooner once the journal is long. Those are
seconds of real time, measured once a frame however many fixed steps it had.
Nothing new is asked of the disk while it is still busy with the last. With
`asked` it is only written when the game saves, so loading goes back. Every
save slot has a world of its own, and deleting the slot deletes it. In a
browser it goes into `localStorage` (`living/kept.rs`), 500 journal lines at
most before a new copy. A web build plays in a worker, and the page answers
whether each write was really kept. A browser puts its storage on disk in its own
time, so one that is killed comes back to an older moment, never to a broken
one. Closing the page loses nothing.

**The editor** hears about it only while the panel is open: `WatchLiving` says
which region or person to put up close, and `Status.living` is a
`view::Report`. The panel's fields are a table (`blockloom-gpui/src/living/form.rs`),
so a new part of the document needs one line there. A change that would stop
the world from running stays in the panel until it is put right.

## Rust rules

An engine plugin can add a `Provider` for what steps can't say. It declares
what it touches, runs in the same transaction, and is refused the moment it
reaches past that. Its version is part of the rules' digest. Register it with
`app.add_living_rule(..)` (`blockloom_runtime::api`).

## Looking

`view.rs` puts the world into words for the inspector: what is due, what is
blocked and why, where somebody is and what happened to them. Looking changes
nothing. Every resource is also counted against a ledger of what came in and
what was used (`World::audit`).

## Checking it

`tests/living.rs` runs random worlds against `tests/living/reference.rs`, a
separate, slow world that walks every tick and shares nothing but the dice.
The same worlds are stopped, saved and reopened between any two events, and
replayed from their journals. `tests/living/hour.rs` is the hour study 466
measures by, two settlements with 128 people and 128 shipments, lived tick by
tick, in one-minute goes with reloads, and by the slow world, to the same end.
Other tests cut a write short at each byte,
damage each file, and kill the writing process. `LIVING_WORLDS=5000` looks
harder, and `LIVING_WORLDS=5000..10000` shares that out. `cargo bench -p blockloom-core --bench living` measures it.

## What it costs

On a 4-core 2.8 GHz cloud Xeon, December 2026. One tick on one thread:

| World | Due each tick | p50 | p95 | In memory |
| --- | --- | --- | --- | --- |
| 256 regions, 2,000 people | 1% | 0.02 ms | 0.03 ms | 9 MB |
| | 10% | 0.12 ms | 0.17 ms | 14 MB |
| | all | 1.1 ms | 1.2 ms | 14 MB |
| 1,024 regions, 20,000 people | 1% | 0.4 ms | 0.5 ms | 90 MB |
| | 10% | 3.1 to 3.4 ms | 3.4 to 4.5 ms | 144 MB |
| | all | 33 ms | 37 ms | 145 MB |

The same machine took up to three times as long on a busier day, so leave
room. The study's hour, with 111,000 events, takes 0.02 ms a tick (p95) and
1.4 MB. Most of a big world is `limits.life`, the history kept per person.

A frame spends `step_micros` at most, 1.5 ms unless a project says otherwise,
and overshoots by one event. What doesn't fit is worked off in the frames
after, and the world is behind until then. At 20 ticks a second that begins
somewhere past 50,000 events a second here. A command is still answered in
about 5 frames, 13 at worst, because it is done where the world has got to.
`what_a_frame_costs` in `blockloom-runtime/src/living/tests.rs` measures whole
frames, and `blockloom-core/benches/living.rs` the world alone.

A whole copy of the world is taken on the main thread, then packed and
written off it. That is under 1 ms for 2,000 people and 4 to 10 ms for 20,000,
every two minutes or 4,000 journal lines.

## Frozen supply room

The native checkpoint player admits one bounded Living recipe. The mill
sends two crates and the farm three at tick 0. Each copy owns the complete
Living save, including both journeys, their receipts, the ledger, rules,
event keys and clock. Opening compares the entire state to a replay of at
most six ticks. There is no elapsed time credit. An explicit advance runs
one tick with a two-poll budget. The depot receives its crates at ticks 3
and 6. Retirement refuses an outstanding delivery.

Only this recipe qualifies. Each Living payload is limited to 16 KiB.
Its stock is local to the branch. No plugins or paired fields participate.
