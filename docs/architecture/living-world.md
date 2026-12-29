# Living world

A game can have a world that goes on when nobody is there: settlements that
grow and trade, named people who travel and remember, herds, weather, anything
that can be counted and named. It is off until the project turns it on, and it
knows nothing about any one kind of game. `blockloom-core/src/living/` holds
all of it that isn't on screen. It has no actors, cameras, frames or files in
it, so it runs the same in the player, a dedicated server and a test.
`blockloom-runtime/src/living.rs` runs it in a game, and `blockloom-gpui/src/living.rs`
is the panel it is made and looked into with. The samples `two-villages` and
`wild-meadows` (`blockloom-core/src/physics/sample/living.rs`) are the two to
start from.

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

When the world is behind its clock a command waits at the time on the clock.
It is never put in the past.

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

- Half a line at the end never counts. A bad line in the middle, a missing
  file or a copy that comes out differently is reported, and the files are
  left as they are. A new world is never made in place of a broken one: that
  takes `set_aside`, which keeps everything.
- The copy before the newest stays with its journal, so a bad newest copy is
  worked out again and checked against its digest.
- A disk that says no is reported and tried again with the next write.
- One game at a time holds the folder.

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
goes on while the game is paused, and with `away` it catches up on the time
the game was closed, up to a limit, a bit each step. What is left to do is
the debt the panel shows.

**Near and far** (`living/near.rs`) are one world. When a player is within a
region's radius its people get actors: clones of their kind's actor, placed
around the center or along the road they are on, up to `limits.near`. An actor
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
world copied every two minutes. With `asked` it is only written when the game
saves, so loading goes back. Every save slot has a world of its own. In a
browser the whole copy goes into `localStorage` instead (`living/kept.rs`).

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
replayed from their journals. Other tests cut a write short at each byte,
damage each file, and kill the writing process. `LIVING_WORLDS=5000` looks
harder, and `LIVING_WORLDS=5000..10000` shares that out. `cargo bench -p blockloom-core --bench living` measures it.

## What it costs

On a 4-core 2.8 GHz cloud Xeon, December 2026. One tick on one thread:

| World | Due each tick | p50 | p95 |
| --- | --- | --- | --- |
| 256 regions, 2,000 people | 1% | 0.04 ms | 0.07 ms |
| | 10% | 0.5 ms | 0.6 ms |
| | all | 4 ms | 5 ms |
| 1,024 regions, 20,000 people | 1% | 0.8 ms | 1.1 ms |
| | 10% | 7 ms | 11 ms |
| | all | 47 ms | 52 ms |

A frame spends `step_micros` at most, 1.5 ms unless a project says otherwise,
and overshoots by one event. What doesn't fit is worked off in the frames
after, and the world is behind until then. A command waits its turn, so it is
late as well. At 20 ticks a second that begins around 40,000
events a second here. `what_a_frame_costs` in
`blockloom-runtime/src/living/tests.rs` measures whole frames.

A whole copy of the world is taken on the main thread, then packed and
written off it. That is 1 ms for 2,000 people and 5 to 12 ms for 20,000, every
two minutes or 4,000 journal lines.
