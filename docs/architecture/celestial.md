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
A star that took something in is as many times the size its life says as it
got larger then, for light, touching and drawing alike.

Posts, climates and the living world settle one *beat* at a time, on a grid of
the clock that has nothing to do with ticks or speed. A change is made at the
moment the clock shows: light up to then is settled as things were, and what
the solver had worked out past it is thrown away and done again. A long beat
is settled in parts of 10 seconds or 64 parts, and a tick that runs out of work
stops between two posts or climates: the clock waits until the rest is there.

The shadow on a climate is looked at across whatever is smaller, the shadow or
the body, so a small moon behind a large planet goes dark all over. A climate
is a few bands of one area each. It is solved exactly for light that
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

`forecast.rs` runs a copy ahead for orbit lines and the next eclipses, without
those that take less than a thousandth of the light. What it says holds for
one generation.

## In the document

`Project::celestial` is optional. In the file it stands in the `systems`
object beside the scripts, where every older reader refuses a name it doesn't
know. The project asks for physics schema 5 as well, and a game built from it
is pack 15. One that is off stays in the file and not in a built game.

A body with ground has its planet's id and takes its radius from the planet
(`celestial::resolved`). `celestial::check` says what keeps a project from
being played: a planet in a scene that the system doesn't have, two grounds in
one scene, checkpoint rooms, regions that aren't there, a beat that is no
whole number of the living world's ticks.

`kernel/edit.rs` has every change an editor makes. Each gives a new system or
a reason and leaves the old one alone, so a change is one undo step.

## In a game

`blockloom-runtime/src/planet/system.rs` owns the run. `Stars` is in the world
with the authority, or in the editor's scene view while nothing plays.

- Each fixed step: `ready` has the right run open, `obey` does what blocks and
  the panel asked, `step` lets one tick go by, and only then `Planets::turn`
  takes the sky. Everything after that reads `Planets::system`, a `Now`:
  samples and what there is to know of each body, of one generation.
- `Planets` gets the run as a `Mover`. Who asks it never moves it.
- The pull at a place is `GM / r²` of the scene's own planet, through the same
  `Planets::fall` and `weight.rs` as ever. Loose bodies also get `adrift`:
  the other bodies, less what they do to the ground itself, and the turning
  of the ground. Only at 1 times, since a game's own bodies can't go faster.
- It waits while the game is paused, rebuilt or between two scenes.
- It is saved with the run every two seconds and when it closes. The author's
  changes start it over and keep the old one in the save. One this build can't
  read holds the sky at Unknown until somebody asks to start over.

Followers and guests get `Heard` beside the samples in `Told`, and put both
together only when they are of one generation. They draw what was there last
when they aren't, and nothing pulls by it.

## Light in the picture

`planet/starlight.rs` turns `Now` into what the shaders read: for each planet
the way to the star, its distance and size, its light against the scene's own
sun, and up to three bodies that may stand before it. `planet.wesl` works the
share of the star out at every place of the ground, the sea, the clouds and
the air (`lit_share`), so a shadow has the edge it should have there. The air
pass draws bodies without ground as balls, up to 32, each with the others'
shadows on it. The scene's other light gets the same share, worked out by the
kernel at the camera.

The brightest star lights the picture. Posts, climates and `system_light`
count them all. Light from one planet onto another is left out, and the sky in
a shadow is as dark as the light at each place of it, without what scatters in
from the lit air around.

## From one ground to the other

`planet/cross.rs`. `system_cross` switches the scene like any other switch,
and until it happens keeps the place, turn and speed that whoever has Persist
would have on the other ground (`sense::Crossing`, from the samples of that
step). They are put there when the new scene is built, before its first step,
and the system has stood still meanwhile. It is refused when the system goes
at another pace than the game, is held, or isn't known. Nothing of it knows of
a ship: the sample's pod is blocks.

## The living world

With regions, a system's beats go to the living world (`living.rs`, `feed`): a
command for each region with the light, warmth and shade of that beat, under
a sender of this run and the beat's number. The living world keeps what it
answered, so a beat that is sent again after a crash counts once. Its clock
goes on by a beat's length for each new one, in place of play time. When more
than 128 wait, the system waits for the living world.

## The panel

`blockloom-gpui/src/systems.rs`. Its numbers come from three places and say
which: the document, `preview_star_system` (a forecast, thrown away when the
document changed while it was worked out), and `view::Report` in the status of
a running world. Changes to a running world carry the generation they were
made from.

## The sample

`physics/sample/star_system.rs`: the planet and moon of Round worlds with a
star and a small body to watch from. `blockloom-runtime --try-planet
sample:star-system scripts/star-trip.json DIR` films it without a window, and
`scripts/star-flight.json` flies the pod to the moon and back by its keys.

## Not here yet

- Relativity (study 528) and a light that takes time. `Planets::system` has
  velocities and one epoch, which is what it needs from here.
- Light from impacts (study 543). Merges come out as events with their energy.
- Exports to the web and Android refuse nothing and were not played.
- Steps of a walker on a moving ground at other speeds than 1: the ground
  stands still for them, and the sky goes by.
