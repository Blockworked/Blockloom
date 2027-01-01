# Where bodies are: the boundary for a celestial simulation

What decides where planets are is not part of how they are drawn, stood on or
dug. Between the two is one small contract. The engine brings a mover of its
own that turns and circles bodies as their author wrote, and a solver
(study 489) is another mover. Nothing else has to change for it.

The types are in `blockloom-planet/src/motion.rs`, `place.rs` and
`gravity.rs`, which have no Bevy and no I/O. `motion::CONTRACT` is `1`, and is
raised when a field changes what it means.

## What a mover answers

```rust
pub trait Mover {
    fn generation(&self) -> u64;
    fn bodies(&self) -> Vec<String>;
    fn sample(&self, body: &str, epoch: Epoch) -> Answer;
}

pub enum Answer {
    Known(Box<Sample>),
    OutOfRange { from: Epoch, to: Epoch },
    Unknown(String),
}
```

| Field of `Sample` | Unit and meaning |
| --- | --- |
| `body` | The body id, `Planet.body`. It stays when a planet is renamed, and a copy gets another. Never an actor id. |
| `epoch` | `step` whole steps of a clock with `rate` steps a second, from the start of the run. It is never seconds as a float. |
| `generation` | Goes up when the mover starts over or its own recipe is edited. Samples of two generations never go together. |
| `at` | The body's middle in the system's axes: whole sectors of 1024 m as `i64`, and the rest in metres as `f64`, `0 <= rest < 1024`. In JSON the sectors are text, so no reader rounds them. |
| `turn` | Unit quaternion, double precision, from the body's axes to the system's. |
| `velocity` | Of the middle, metres a second, in the system's axes. |
| `spin` | Angular velocity, radians a second, about the system's axes. |

Axes are right-handed. A body's own axes have north at +Y and longitude 0 at
+Z. The star is at the system's origin, which is only used for where light
comes from.

`velocity_of(local)` is the velocity of a spot on the body,
`velocity + spin x (turn * local)`. Acceleration isn't sampled: a walker on
the ground is at rest in the frame of the ground, see below.

The same question always gets the same answer within a generation. A mover
may be asked for a body at any time, in any order.

## What the world accepts

`Sky::accept(mover, epoch)` asks for every body at one time and takes all of
them or none. `Sky::receive(samples)` takes what came over a wire by the same
rules. Refused, with the reason:

- **Stale**: older than what was taken, or the same time again with other
  values. The same again is fine.
- **Mixed**: a sample from another time than the rest.
- **Generation**: from before the mover started over.
- **Missing**: out of range or unknown, with the mover's reason.
- **Broken**: a speed that is no number, a turn that is no rotation, a clock
  with no rate.

After a refused `accept` nothing of the old sky is changed, and
`Sky::trouble()` says why it isn't current. `Sky::body` then answers `None`,
and only `Sky::last` still has the old one, to go on drawing it where it was.
Unknown is never a body at the origin, at rest or without a pull.

## One sky for everyone

`blockloom-runtime/src/planet/mod.rs`:

- `Planets::guided_by(Some(mover))` puts a mover in place of the authors'
  motion, and `guided_by(None)` takes it away. Only the world with the
  authority asks a mover.
- One sky is taken in each fixed step, before anything in that step reads it.
  The picture, the blocks and the pull read `Planets::sky`, never the mover.
- Each server tick carries `Told { epoch, sky, news }`. `sky` is left out
  while bodies go as written, since every world works the same numbers out
  from the same epoch. With a guide it is the samples themselves, or the
  reason why nobody knows. A world that follows never asks a mover or its own
  clock again.

Two observers of a run therefore draw the same `Frame` for a body, bit for
bit. `two_observers_have_the_one_sky_that_was_accepted` and
`a_sky_nobody_knows_holds_everyone_and_never_throws_them` in
`blockloom-runtime/src/simulation/tests/planets.rs` hold this to a prescribed
mover that swings and turns a made up body.

## Frames

The scene stands still on its first planet with `Stands::Here`. That planet's
turning and travelling moves the sky and not the ground, and its walkers feel
neither. A body with `Stands::Sky` is shown where
`Sky::seen_from(ground, body, reach)` has it:

```
at   = ground.turn⁻¹ * (body.at - ground.at)   // subtracted sector by sector
turn = ground.turn⁻¹ * body.turn
```

Rounding to single precision comes after that, against each view's own
origin. `Planets::place_in_system(point)` goes the other way, from a point in
the scene to a `Place`, for a mover that wants to know where a ship is.

## Who owns gravity

For a walker or a body in a scene, `Planets::fall(point)` does, and nothing
else. It adds the pull of each `Here` planet from the law in its document
(`Gravity { pull, surface, reach, edge }`), and answers one of:

- `Pulled(g)`, metres a second squared in the scene's axes,
- `Free(Beyond | Middle | Balanced)`, where a body floats on,
- `Unknown`, where a body is held until somebody knows again.

`planet/weight.rs` applies it once in each step and switches the physics
scene's own gravity off meanwhile. A mover doesn't send a pull, and must not
add one: what a solver uses to move bodies is between it and its bodies. A
solver that wants walkers to feel a real field sets the law's numbers in the
document, `surface = GM / r²` with `Falling`.

Fictitious forces of a turning ground are left out on purpose. At the sizes a
scene has they are either too small to notice or a surprise, and a solver that
wants them has `spin` and `velocity_of` to work them out from.

## What a solver has to do

1. Implement `Mover` for its own ephemeris, by body id.
2. Call `guided_by` in the world with the authority when a run begins.
3. Answer `OutOfRange` past what it has worked out, and go on working. Play
   holds until it can be told.
4. Raise `generation` when it goes back in time or is edited.

It doesn't need a renderer, a Bevy system order, a planet's terrain or a
LAN message of its own.

## Left open

- Lights come from one star at the origin. A mover can't move it yet.
- Light takes no time here. The relativity work (study 528) needs the time
  light left, not the time it arrives: ask the mover for that epoch on its
  side and draw from it. `Sky` itself stays at one time.
- A scene stays on the planet it began on. Handing a body over to another
  planet's frame on the way there is part of flight and isn't here.
