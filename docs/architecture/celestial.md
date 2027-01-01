# Star systems that move by themselves

Planets go round as their author wrote unless a project turns on a star
system. Then `blockloom-celestial` decides where bodies are, behind the same
boundary ([Where bodies are](planet-bodies.md)). It has no Bevy and no I/O, and
gives the same bits in a debug build, a release build and on wasm32.

Made up worlds only. Gravity is Newton's between points, stars age as their
author wrote, a collision is bookkeeping and not a model of rock, and a
climate is a handful of numbers.

## The clock

`time.rs` counts 1200 whole steps a second, and the solver ends its own steps
on a grid 1024 times finer. A tick of play asks for `speed` seconds of the
system: more steps, never longer ones, with the rest carried over. What a tick
may cost is counted in pairs of bodies looked at, not in milliseconds, so
every computer does the same work. A system that costs more goes slower than
it was asked to, and says both numbers. It never leaves a stretch out.

One `Run` owns the clock. The solver works ahead of it in steps that depend on
nothing but the step before, so frames, speed, pauses and looks change no
number. `Run::sample` answers for the last two seconds and never moves
anything.

## The solvers

| | Careful (default) | Even |
| --- | --- | --- |
| Method | Implicit, order 15, on Gauss and Radau's nodes, step length from how fast forces change | Kick, drift, kick of one length |
| Good for | Everything | Cheap round orbits with nothing passing close by |
| Wrong by, 100 rounds, stretch 0.3 | 2.5e-12 of its size | 0.49 at 256 steps a round |

Nothing is softened. Two bodies too close for a step that can be counted stop
the system, with their names. `cargo run --release -p blockloom-celestial
--example measure` prints how wrong both get, what they keep and what they
cost. `tests/reference.py` works three bodies out again with forty digits.

## When bodies meet

`meet.rs` looks for the first touch in each step with bounds that can't be
passed over: a stretch is only left out when the gap can't close in it. Two
that pass too close to tell apart count as unsure and stop the system.

- **Hold** (default) stands still at the touch and names both.
- **Merge** puts the smaller into the larger. Mass, push and turning stay the
  same, and the event says how much energy went into heat and what was the
  height of one in the other. It is refused when they would turn with more
  energy than they have, or too fast to hold together, and for two bodies
  that both have ground to stand on.

`Run::health` measures energy, push and turning against the books: what it
began with, what changes put in and what merging moved.

## Light, stars and climate

`light.rs` works out the share of a star a place sees past everything before
it, as one shape, so two moons never count twice. Light over a stretch of time
is split where an edge meets an edge and where a star changes its course.

Posts, climates and the living world settle one *beat* at a time, on a grid of
the clock that has nothing to do with ticks or speed. A change is made at the
moment the clock shows: light up to then is settled as things were, and what
the solver had worked out past it is thrown away and done again.

A climate is a few bands of one area each. It is solved exactly for light that
changes as a curve, and split where ice comes or goes. Each band keeps its own
books: what came, what it sent back and out, what its neighbours passed on and
what the tide inside gave it.

## Changes and saves

`Run::command` takes who asks, a number that goes up, the generation it was
worked out from and the change. The same number again gets the same answer and
does nothing twice. A change worked out from an older generation is refused.

`save.rs` keeps the start of the step that light is settled in, and not what
is shown. Going on from it gives the same bits as never having stopped.
`Unfit::Another` says the author changed the system since.

`forecast.rs` runs a copy ahead for orbit lines and the next eclipse. What it
says holds for one generation.
