# Impact scars

A hot cap on a turning sphere, seen and felt from wherever one stands. Study
554 (Research in the Blockworked repository) is where the numbers come from.
How to use one is in [Impact scars](../impact-scars.md).

It is two components and one clock. `ImpactScar` goes on an actor with a
Sphere look, `ScarSite` on an actor in the middle of a place to light. A
project with neither runs none of this, and its sky is what it was.

The moon in `sky.rs` is a different thing. It is a disk painted at infinity
with one directional light for the whole world, so it looks the same from
everywhere and can't be dark here and lit there. A scarred body is an ordinary
actor with a place, which is all the rest needs.

## The sum

`blockloom-core/src/scar.rs`, without Bevy or I/O.

- `ImpactScar::heat` and `turned` are functions of the clock alone. Nothing is
  counted down, so a jump of the clock, a save and a second run all land on
  the same answer.
- `arriving` adds the cap up over 32 rings of 64 pieces, by area. Each piece
  has its own direction, distance and horizon, and may lie behind another
  body. What comes out is lux for one nit, the direction it comes from, and
  the distance.
- `far_share` is the same sum for a far observer. Its tests hold it to
  `scar/study-554.json`, which the study worked out by other means.

## One tick

`blockloom-runtime/src/scar.rs`.

1. `tick`, in the fixed step and only where the authority is, moves
   `ScarClock` on by one fixed step unless the game is paused, takes `set
   impact clock`, and sets each body's rotation from it. It writes the clock
   into the save every 2 seconds and whenever a block moves it.
2. The bodies' rotations reach the drawing world with every other pose.
   `ServerTick::scar_clock` brings the clock beside them.
3. `publish` tells `sense.rs`, where the blocks read.

## One frame

- `dress` gives a scarred body its own `ScarMaterial` and a finer ball, and
  takes it out of the instanced batches.
- `paint` writes the uniform. `shaders/scar.wesl` adds the glow after
  lighting, in nits times the view's exposure. It works out the cap's edge in
  the fragment, over 16 rays a pixel, so a scar under a pixel keeps its share
  of light. The crater is a bent normal and lasts when the glow is gone.
- `light` runs `arriving` for each `ScarSite` and each scar, and keeps one
  spot for every pair that shows, 8 at most for one place. The spot stands at
  the scar, or on the line to it when that is more than 40 site radii off. Its
  strength is the lux at the middle of the place, its cone covers the radius,
  and it casts the stock spot shadow.

No camera takes part in any of that. Looking from somewhere else changes what
is drawn and nothing else, so a view that cuts from one place to another shows
the right light in its first frame.

## Checking it

- `cargo test -p blockloom-core scar`: the sum against the study, a 0.25 degree
  sweep, the limb, poles, the seam, things in the way, cooling.
- `cargo test -p blockloom-runtime scar`: whole headless worlds. Both sides of
  the moon round a turn and back, drawing at 30, 60 and 120 frames a second,
  the pause, cameras coming and going, a cold start at the limb and behind.
- `cargo test -p blockloom-runtime -- --ignored scar::tests::pictures`: linear
  frames before bloom at a fixed exposure, for a wide moon and one under two
  pixels. They need a Vulkan device.
- The `Scar light` sample has a test of its own in Play, and `scar` is a flow
  of `scripts/smoke.py`.

## Not here yet

- Guests in a LAN game see the bodies turn, and not the host's clock, so the
  scar doesn't cool for them.
- The ray-traced lighting, probes, mirrors and screen-space reflections don't
  know the glow as a light. They see the spot like any other.
- Places that overlap are lit by both their spots.
- One place has one strength and one direction. Far across a very wide place
  under a near body the true ones differ.
- Only other bodies with an `ImpactScar` stand between a scar and a place, like
  an eclipse. A plain sphere doesn't, past what the spot's shadow map sees.
- The crater is drawn. Its edge doesn't stand out against the sky, and nothing
  bumps into it.
