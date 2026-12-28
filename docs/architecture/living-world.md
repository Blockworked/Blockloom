# Living world

A game can have a world that goes on when nobody is there: settlements that
grow and trade, named people who travel and remember, herds, weather, anything
that can be counted and named. It is off until the project turns it on, and it
knows nothing about any one kind of game. `blockloom-core/src/living/` holds
all of it that isn't on screen. It has no actors, cameras, frames or files in
it, so it runs the same in the player, a dedicated server and a test.

## What it is made of

- **Regions** hold whole numbers of **resources**, up to a limit if they have
  one, and **fields** (a number or words).
- **Entities** have a name, a home, a kind, their own stock, fields,
  relations and what they know. They are in one region, on the road, or gone.
- **Routes** join regions and take time. Nothing moves between regions
  without one. Goods on the road are held by the trip and by nothing else.
- **Rules** have a trigger (every so often, a signal, an arrival, a stock
  crossing a line, chance), an optional condition, and steps. All of a rule's
  steps happen or none do, and a rule that couldn't run says why.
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

## Rust rules

An engine plugin can add a `Provider` for what steps can't say. It declares
what it touches, runs in the same transaction, and is refused the moment it
reaches past that. Its version is part of the rules' digest.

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
harder. `cargo bench -p blockloom-core --bench living` measures it.
