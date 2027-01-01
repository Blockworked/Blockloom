# Luminous bodies

Glows on turning spheres, seen and felt from wherever one stands. Study 554
(Research in the Blockworked repository) is where the first numbers come from.
How to use them is in [Luminous bodies](../luminous-bodies.md).

It is two components and one clock. `LuminousBody` goes on an actor with a
Sphere look and holds its `GlowEvent`s, and `GlowSite` goes on an actor in the
middle of a place to light. A project with neither runs none of this, and its
sky is what it was.

The moon in `sky.rs` is a different thing. It is a disk painted at infinity
with one directional light for the whole world, so it looks the same from
everywhere and can't be dark here and lit there. A luminous body is an
ordinary actor with a place, which is all the rest needs.

## The body

`BodyFrame` is everything the light knows of a body, as plain `f64`s in metres
and the scene's axes: `body`, `at`, `radius`, `turn` and `seconds`. `frame_of`
in the runtime is the one place that makes one, out of the actor's pose. With
a period a body turns by the clock. With a period of 0 nothing here touches
its pose, so an orbit, physics or blocks can move it, and the light follows.

The planets of study 470 answer with a `Sample` of the same names, and this is
how one would become a `BodyFrame`:

- `body` is theirs, a body id. Here it is the actor's id so far.
- `at` and `turn` are what `Sky::seen_from` gives, in the scene's axes. Theirs
  before that are in sectors of the system.
- `seconds` is `epoch.step / epoch.rate`.
- Longitude 0 is +Z there and -Z here, the way an actor faces, so `turn` takes
  half a turn about the body's own up first.
- `radius` is the planet's own. A `Sample` has none.

There is no orbit, impact or relativity here, and nothing should grow one.

## The sum

`blockloom-core/src/luminous.rs`, without Bevy or I/O.

- `luminous/region.rs` is an event's outline. `near` answers how far a
  direction lies past the edge, from strokes on the sphere with widths, tapers
  and a ragged edge. The patches that are added up and the picture that is
  drawn are both made from it, so they can't disagree.
- `luminous/history.rs` is what started and when. Heat is a function of that
  and the clock. Nothing is counted down, so a jump of the clock, a save and a
  second run all land on the same answer. It is `SaveData::luminous`.
- `arriving` adds the patches up by area. Each has its own direction, distance
  and horizon, and may lie behind another body. What comes out is lux for one
  nit, the direction it comes from, and the distance.
- `luminous/sense.rs` is what blocks are told.
- The tests hold a round event to `luminous/study-554.json`, which the study
  worked out by other means, and a ragged one that branches to a look along
  rays that shares no code with the sum.

## One tick

`blockloom-runtime/src/luminous.rs`.

1. `tick`, in the fixed step and only where the authority is, moves
   `GlowClock` on by one fixed step unless the game is paused, takes what
   blocks ask of it, notes what started, and sets each turning body's rotation.
   It writes the history into the save every 2 seconds and whenever something
   starts or a block moves the clock.
2. The rotations reach the drawing world with every other pose.
   `ServerTick::glow_clock` brings the clock beside them, and
   `ServerTick::glow_history` the history when it changed.
3. `publish` tells `sense.rs`, where the blocks read. Walls and roofs are a
   physics ray there, from the place towards the glow.

## One frame

- `dress` gives a body its own `GlowMaterial` and a finer ball, and takes it
  out of the instanced batches.
- `picture.rs` turns an outline into a texture of distance to the edge and
  half-width, 512 wide at once and finer from a task in the background.
- `paint` writes the uniform. `shaders/luminous.wesl` adds the glow after
  lighting, in nits times the view's exposure. It reads the edge over a number
  of rays that goes by how much of the body one pixel covers, so something
  under a pixel keeps its share of light. The mark is a bent normal and a
  stain, and lasts when the glow is gone.
- `light` runs `arriving` for each site and event, and keeps one spot for
  every pair that shows, the 8 brightest for one place. The spot stands at the
  glow, or on the line to it when that is more than 40 site radii off. Its
  strength is the lux at the middle of the place, its cone covers the radius,
  and it casts the stock spot shadow. A site whose middle stands inside a
  bigger one gets no spots of its own.

No camera takes part in the light. Looking from somewhere else changes what is
drawn and nothing else, so a view that cuts from one place to another shows
the right light in its first frame. Bloom, exposure and tone mapping come
after and feed nothing back.

## In the editor

`GlowView` in the scene view is the panel's time, event and brush. With no
time, every event shows at its hottest. `edit/glow.rs` is the scene tool: it
lays points on the ball under the mouse and sends `GlowShaped` once when the
button goes up, which the app turns into one undoable edit. The commands are
in `blockloom-app/src/commands/glows.rs`, and the panel in
`blockloom-gpui/src/glows.rs` calls nothing else.

## Checking it

- `cargo test -p blockloom-core luminous`: the sum against the study and the
  rays, the limb, poles, the seam, eclipses, histories, cooling.
- `cargo test -p blockloom-runtime luminous`: whole headless worlds. Several
  places round a turn, eclipses, many glows, jumps, the pause, cameras coming
  and going, cold starts, 30, 60 and 120 frames a second.
- `cargo test -p blockloom-runtime -- --ignored luminous::tests::pictures`:
  linear frames before bloom at a fixed exposure, over sizes of moon, sizes of
  picture, places under a pixel and a camera that pans. They need a Vulkan
  device, and a software one takes several minutes.
- `cargo test --release -p blockloom-runtime -- --ignored --nocapture
  glows_cost`: what 1, 8 and 64 bodies cost.
- `python3 scripts/smoke.py scar ember`: both projects, with their own tests,
  saved, opened again, built and started cold.

## Not here yet

- Guests in a LAN game see the bodies turn, and not the host's clock, so
  nothing cools for them.
- The ray-traced lighting, probes, mirrors and screen-space reflections don't
  know the glow as a light. They see the spot like any other.
- One place has one strength and one direction for each glow. Far across a
  very wide place under a near body the true ones differ, and shadows have no
  soft edge from the glow's own size.
- Places that overlap without one holding the other are lit by both.
- Only bodies with a `LuminousBody` eclipse. A plain sphere doesn't, past what
  the spot's shadow map sees.
- Marks are drawn. An edge doesn't stand out against the sky, and nothing
  bumps into it.
