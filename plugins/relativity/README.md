# Relativity

An optional plugin for a gallery where signals take time to arrive. Lamps
flash on a rail, observers carry clocks along it, and the player works out
which flash was sent first and which came first. Its units are made up: a
signal covers one tile a beat.

It implements study 528, fictional relativistic spacetime.

![From Bell, both lamps that came together have been traced back](pictures/observatory.png)

## Make and play the samples

```sh
just relativity-samples ~/Blockloom/projects
cargo run -p blockloom-runtime -- "$HOME/Blockloom/projects/Relativity observatory"
```

Or open the project in the editor and press **Play**. The plugin is copied
into the project, so the folder works on its own.

| Key | What it does |
| --- | --- |
| P | run and pause |
| X | go on to the next arrival |
| H | go on half a beat |
| Tab | look from the next observer |
| Q, E | the question before, the next one |
| 1 to 5 | answer |
| R | replay, and back to now |
| B | start again |
| K, L | save, open |
| N | another puzzle |

## What the picture means

The rail at the back is the hall. The floor in front of it is the past: each
line toward you is one beat later. A lamp lights when its signal **reaches
the one you look from**, not when it flashed. Under the fog is what hasn't
reached them yet. Bright rings are arrivals, and once a question is settled
the trail back to the lamp shows when its signal left. Dashed lines join what
counts as the same moment for whoever the question is about: straight across
for the hall, slanted for someone on the move. A clock marked OWN is read on
the spot. One marked SEEN is as old as its light.

## Four things it keeps apart

- **Event time**: when a flash happened, by the hall's clocks.
- **A carried clock**: what an observer's own clock has counted, which depends
  on the way it went.
- **Arrival**: when a signal came to one observer.
- **A record**: what an observer could write down by now. Answers are judged
  from this alone, so a question can still be open, or never be settled.

## Build your own

Select an actor, open **Plugins**, **Project data**, and create one of these
on it. Press Enter after typing a number, then **Save**.

- **Relativity exhibit**: once in a scene. How long it is, how big a tile is,
  how fast it runs, and whether it saves by itself.
- **Signal lamp**: a name, a color, a shape and when it flashes. Its place
  left or right of the exhibit is its place on the rail.
- **Observer**: a name, its legs (beats and tiles each), and where its record
  starts or how long it keeps things.
- **Signal question**: which came first, which was sent first (for the hall,
  or for an observer on one leg), or whose clock counted more.

The **Game** tab shows the whole plan as you edit. The **Clock gallery** panel
says what each question comes to, from which beat, and whether an easy
shortcut gives it away. A setup that can't work says what to fix.

Put a number in the panel's Puzzle box to see another set of flashes for the
same hall. Each one is checked to be solvable. Set the exhibit's **Puzzle**
field to start from it, or use `go to puzzle` in blocks.

## Blocks

Everything a player can do is a block under **Relativity**, and so is what
happened: when a lamp flashes, a signal reaches someone, two come together,
observers meet, an answer is given. `clock` reads a carried clock as the
creator, whoever looks. `clock seen` and `arrival` say only what has come.
`when a lamp flashes` is the creator's too: don't show it to a player who
should be waiting for the light.

## The plain version

`samples/authored` makes the same gallery from ordinary blocks with no
plugin. `samples/compare.py` makes the same edits to both and checks the
answers against its own arithmetic:

```sh
python3 plugins/relativity/samples/compare.py /tmp/compare
```

For one gallery with one traveler the plain version is as good: change a
flash, a place or a speed in one spot and its answers stay right. It stops
at a journey with a third leg, a second traveler or a fourth lamp, and it
doesn't check a setup, make puzzles, replay from a record or refuse a save
that doesn't add up.

## Limits

- One rail. No gravity, no colors shifted by speed, nothing that blocks a
  signal, and no shutter that turns a moving thing into a smear.
- 8 lamps with 8 flashes each, 6 observers with 8 legs, 8 questions and 200
  beats. Numbers are kept to hundredths, and worked out exactly.
- Writing in the hall has the letters A to Z, digits and some marks. Another
  letter shows as a box there and is fine on the screen.
- One player's exhibit. It isn't built or tested for LAN play.

## Tests

```sh
cargo test -p blockloom-relativity
blockloom-runtime --test "<the observatory project>"
```

`tests/controls.rs` works out the study's own control numbers.
`tests/play.rs` calls the ops the way a game does, and `tests/hosted.rs` runs
the sealed module's limits.
