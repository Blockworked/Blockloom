# Relativity

An optional plugin with two parts, each of which works alone.

- **Space and clocks**: fly a ship freely through flat space or round a black
  hole. Every clock counts by the way it went, every look is as old as its
  light, and gardens, routines, batteries and machines live by the clock of
  the place they stand at.
- **The clock gallery**: lamps, clocks and observers on a rail, and puzzles
  about what was sent first and what came first. It implements study 528,
  fictional relativistic spacetime, in that study's made-up units.

A project that uses neither is left as it is.

![Falling past the ledge in The long drop](pictures/long-drop.png)

## Make and play the samples

```sh
just relativity-samples ~/Blockloom/projects
cargo run --release -p blockloom-runtime -- "$HOME/Blockloom/projects/There and back"
cargo run --release -p blockloom-runtime -- "$HOME/Blockloom/projects/The long drop"
cargo run --release -p blockloom-runtime -- "$HOME/Blockloom/projects/Relativity observatory"
```

Or open a project in the editor and press **Play**. The plugin is copied into
the project. On another computer, press **Sync packages** once, under
**Plugins**, **Installed**.

**There and back**: leave Mara and a clock that agrees with yours at a
station, go down to the hole, stay as long as you like, and come back. The
garden, the mill, the lamp's battery and Mara's day went by the station's
clock, and the panel says how much of the gap came from depth and how much
from speed. **The long drop**: watch a lantern fall from a ledge and fade,
then let go and fall after it. By your own clock nothing slows down.

| Key | What it does |
| --- | --- |
| W A S D, Space, Shift | burn along the ship's axes |
| arrows, or hold Q and move the mouse | look |
| 1 to 4 | throttle: 2, 10, 50, 100% |
| H, F | hold still, let go |
| Z, X | look closer, look wide |
| J, U | fly me down, fly me home (There and back) |
| M, G, C, V | hail Mara, garden, mill, lamp (There and back) |
| K, L, R, B | save, open, replay, start again |

## Space and clocks

### What it keeps apart

- **When a thing happens**: on its own clock, in order, whoever looks.
- **When someone sees it**: once its light has come. Blocks that end in "in
  its light" read only that, and say "no record" for what came before a place
  was known. `clock of` is the creator's: it reads a clock as it stands, so
  don't show a far one to a player who should be waiting for its light.
- **When you can act on it**: only while the ship is there, which means near
  and slow. Seeing a ripe garden doesn't let you pick it.

Coming back settles each local process once. The stage hats say what is so
now, not every stage that went by.

### Build your own

Select an actor, open **Plugins**, **Project data**, and create one of these
on it. Press Enter after typing a number, then **Save**.

- **Space with signals**: once in a scene, where the hole is. The signal
  speed, flat or with a hole, the hole's size, how near counts as being there,
  how the picture is drawn, and saving.
- **Flown ship**: once. Its name, the most thrust, where it faces, and how
  fast it starts.
- **Place with a clock**: stays, circles the middle or falls. It can pulse
  on its own clock.
- **Seen from afar**: what an actor at a place looks like from afar: a ball, a box or a
  ring, with a color, stripes, a blink, or stages from a process.
- **Runs on local time**: grows, repeats, drains or makes, on a place's or the
  ship's clock.

An actor the trip moves may not be moved by anything else, so gravity counts
once: a ship or a falling place with a body that physics moves, a character
controller or a parent is refused, and the message says what to take off.

The **Space and clocks** panel, at the bottom of the editor, draws the setup
from above and says what it comes to before you play: how low the ship can
hold still, how each clock runs, how long light takes from each place, and
how long each process lasts. The blocks are under **Space and clocks**.
`samples/flight.py` and the two `setup.py` beside it build both scenes from
nothing but components and blocks.

### For other systems

`body sample of` gives where a body is as JSON. The fields it shares with the
boundary planets have to whatever moves them (contract 1, on the planetary
worlds branch) have the same names, units and meaning, and a current sample
reads as one of its `Sample`s. This plugin doesn't need that code.

| Here | For planets |
| --- | --- |
| `body` | The same field, but `com.blockworked.relativity/` and the actor's ID, as nothing here has a planet's body ID. It stays when the actor is renamed. `actor` is the plain ID |
| `epoch`, `generation` | The same. Steps of the game, and a number that goes up when the trip starts over, a save opens or a replay starts or ends |
| `at` | The same: sectors of 1024 and the rest, from the hole's middle. `frame.origin` is that middle in the scene |
| `velocity` | The same: units for each second of `epoch`. Divide it by `map.pace` for units for each second of the map's time, which is the one that stays under what light does |
| `turn`, `spin` | The same, and always unturned: motion turns nothing here. Which way the ship looks is `yaw of the ship` |
| `trouble` | What `Sky::trouble` says: empty while the sample is current, and otherwise why it isn't. Something past the horizon has no `at` or `velocity`, like `Unknown`. After the trip ends they are the last ones |
| `map`, `own_time`, `frame.slices` | Nothing like it. A planet's seconds are everyone's. `map.time` is the time the trip is worked out in, and `own_time` is the body's own clock |
| `gravity_owner` | `Planets::fall` pulls on walkers and bodies in the scene. It never does on what this plugin moves, which may have no body that physics moves |

Two things stay apart. A planet's sky is one moment for everyone, while here
each place is seen as it was when its light left, so what the ship sees comes
from `in its light` and not from a sample. And a trip doesn't ask a planet
where it is yet: a place that goes by another system's samples isn't built.

### The model

- Flat space is special relativity. Burns are felt thrust, so speed nears the
  signal speed and never reaches it.
- The hole is one fixed, nonrotating Schwarzschild hole, in the flowing form
  of [Hamilton and Lisle](https://arxiv.org/abs/gr-qc/0411060). `map time` is
  what clocks falling in from rest far away count, and it runs at the pace of
  a still clock far off. Nothing breaks at the horizon in this form, so
  a falling ship's clock runs on to it. Play ends there, as this model covers
  the outside only.
- Hold still asks for thrust that grows without end toward the horizon. An
  engine too weak for it falls, and a hat says so.
- Light goes by the exact null paths. A kernel traces one ray a pixel back
  from the camera, with the ship's motion and depth in its color, as in
  [James and others](https://arxiv.org/abs/1502.03808), and finds each thing as
  it was when the light left. The shadow is checked against the formula in
  [Perlick and Tsupko](https://arxiv.org/abs/2105.07101).
- The units are the scene's: lengths in scene units, seconds, and the signal
  speed you set. A hole's size is its radius. With a signal speed of 25 and a
  size of 12 nothing here is a real place.

### Limits

- One hole that never moves, spins, grows or is pulled on. No orbiting
  bodies that pull on each other, no gravity from ships or stations. It is a
  given spacetime, not a solver, and nothing inside the horizon.
- One ship, flown by one player. A LAN guest doesn't see or fly it. In VR the
  sky shows from one eye for both.
- From afar things are balls, boxes and rings with three colors, not their
  models. Shifted color takes each of the three as part of a glow, since three
  numbers don't say what the rest of a spectrum was.
- Light from a thing within reach of the ship is taken as just now, so
  models near by are drawn as they are, and not squashed by speed.
- **Even brightness** is on by default: bluer light keeps its color but not
  its full extra brightness, which would be blinding near the hole.
- A message goes the shortest way and nothing stops it.
- Hold steers anew up to 20 times a second or each step of the game, so where
  it ends up is off by a little that halves with the step. Flight without it
  doesn't depend on the step.
- 8 places, 24 sights, 16 processes with 8 stages, a track of 120 s for a
  falling place unless you change it, and a replay of up to 20,000 acts.
- Web play needs WebGPU for the sky. It hasn't been tried there.

## The clock gallery

![From Bell, both lamps that came together have been traced back](pictures/observatory.png)

Its units are made up: a signal covers one tile a beat.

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

### What the picture means

The rail at the back is the hall. The floor in front of it is the past: each
line toward you is one beat later. A lamp lights when its signal **reaches
the one you look from**, not when it flashed. Under the fog is what hasn't
reached them yet. Bright rings are arrivals, and once a question is settled
the trail back to the lamp shows when its signal left. Dashed lines join what
counts as the same moment for whoever the question is about: straight across
for the hall, slanted for someone on the move. A clock marked OWN is read on
the spot. One marked SEEN is as old as its light.

### Four things it keeps apart

- **Event time**: when a flash happened, by the hall's clocks.
- **A carried clock**: what an observer's own clock has counted, which depends
  on the way it went.
- **Arrival**: when a signal came to one observer.
- **A record**: what an observer could write down by now. Answers are judged
  from this alone, so a question can still be open, or never be settled.

### Build your own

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

### Blocks

Everything a player can do is a block under **Relativity**, and so is what
happened: when a lamp flashes, a signal reaches someone, two come together,
observers meet, an answer is given. `clock` reads a carried clock as the
creator, whoever looks. `clock seen` and `arrival` say only what has come.
`when a lamp flashes` is the creator's too: don't show it to a player who
should be waiting for the light.

### The plain version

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

### Limits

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
cargo test -p blockloom-relativity --test picture -- --ignored --nocapture
blockloom-runtime --test "<a sample project>" --ticks 6000
```

The second line needs a GPU. It compares whole pictures with a solution
worked out another way, and prints how long a picture takes.

`tests/controls.rs` works out the study's own control numbers.
`tests/play.rs` calls the ops the way a game does, and `tests/hosted.rs` runs
the sealed module's limits. `tests/travel.rs` checks clocks and
light against textbook answers and a second solver, and `tests/voyage.rs`
flies whole trips, saves, replays and refusals.
