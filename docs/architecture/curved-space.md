# Curved space

A scene whose whole space curves: hyperbolic H³, spherical S³, or flat E³ by
the same rules. Up curves as sideways does, and there is no height on the side.
How to make one is in [Curved worlds](../curved-worlds.md). Scenes where only
the ground curves are in [Curved ground](curved-worlds.md).

It is `World.geometry` with `fills: Space`. Without it a scene runs none of
this, and its files don't mention it.

## What study 527 settled and what it didn't

The study compared ways to make a loop turn a needle, and its probes are of
surfaces: S² and H² with a height. It settled that transport has to come from
the metric and not from a trigger, that a place needs one answer however it is
reached, that ambiguous shortest ways must be named, and that what isn't
supported must say so. Those hold here. It did not cover space that curves in
three directions: turns are then rotations about any line and don't commute,
solids are bounded by planes that spread or meet, and a whole picture has to be
drawn from inside. That part is this page's own, held to its own oracles.

## The model

`blockloom-curved/src/volume/`, no Bevy and no I/O, `f64` throughout.

- A **point** is four numbers: on the unit hyperboloid, the unit 3-sphere, or
  `w = 1`. A **pose** is the matrix of an isometry: its columns are right, up,
  back and where it is. One type is position and direction, so nothing can
  forget to transport one with the other. Going straight is a product of two
  poses, and so is being carried.
- A **Transform** is the exponential chart at the scene's middle: position is
  true distance and direction from there, rotation is against the frame carried
  straight out. `Volume::typed` and `type_out` go between. On a sphere the
  point opposite the middle is the chart's one seam, and nothing but a typed
  number ever goes through it.
- **Drift**: `tidy` puts a pose back on the group after every step, and `drift`
  says how far off it is. Two shortest ways being as short gives `Way::Every`.
- **Solids** are a block (six planes, each at its distance along an axis), a
  ball and a capsule, with an optional skin. Distance between two is a
  projection onto the nearest faces with its own check, and a **sweep** cuts a
  step so that what moves can't pass what stands, or says `Unsure` and stops
  short. It keeps for each thing in reach how far along the way is surely clear
  of it, and looks again only at the one that ends soonest. What moves itself is
  met by how the two near each other, so a deck carries its rider.
- A **ray** meets a solid at exact roots, once for each time it passes.

`tests/volume*.rs` and `tests/walking.rs` hold these to closed forms: laws of
cosines, angle sums of triangles in any plane, holonomy by quaternions in one
model and matrices in another.

## In a project

`blockloom-core/src/curved/`:

- `space.rs`: `SpaceWorld`, everyone's pose and every solid. It is the scene's
  `QueryService` too, so casts, sight, touching and picking ask one list of
  solids with the ids the physics plan gave them.
- `motion.rs`: a step. Glides, then movers, then what they hold, then props.
  Each is swept through the rest. `Saved` is all of it.
- `free.rs`: the settings of `SpaceMover` and `SpaceProp`.
- `frame.rs`: what a step's end looks like to blocks and to the picture.
- `rooms.rs`: slabs that close a room or a hall in this space. `setup.rs`: an
  ordinary scene made into one, for `open-space` and for samples.
- `check/space.rs`: what a scene can't hold here. Components are known by name
  and every other one is refused, in Problems, before Play, before a build and
  when a pack is read. Nothing runs by flat rules instead.

A held prop that keeps its direction is turned by its carrier's frame, which is
carried along every step and never turned by looking about. No code knows what
a loop is.

## In a game

`blockloom-runtime/src/curved/`:

- `space.rs` runs the step in the fixed schedule in place of Rapier, hands
  blocks their verbs, writes Transforms for what else reads them, and keeps the
  save. A server sends the frame to its own window beside the tick.
- `picture.rs` and `shaders/space.wesl` draw. Every corner is brought to the
  eye's own frame by one matrix. There every straight line is straight at
  `xyz / w`, so an ordinary projection covers exactly the pixels it should, the
  hardware clips it right, and depth is one over the tangent, sine or hyperbolic
  tangent of the distance: it sorts exactly. Light falls off with how far a
  ball of that size spreads, and a shadow is a straight way cut by the solids'
  own planes. Depth goes first, so only what shows is lit, and `shade.rs`
  works out ahead which solids can come between each lamp and each thing, a
  bit for each, and keeps that while nothing moves. On a sphere each thing has a second sight, from behind, in the
  far half of the depth range. Both are one actor.
- `studio.rs` is the editor's eye. Handles, outlines and the pointer's ray are
  worked out about it and written back as a Transform.

The pointer picks with `picture::pointed`: the ray of that pixel against the
solids that are drawn.

## Limits

| | |
| --- | --- |
| Radius | 2 to 10000 m |
| Edge, hyperbolic | 7 times the radius: past it nearby points can no longer be told apart to a micrometre |
| A block, hyperbolic | the squares of `tanh(half / radius)` add up to less than 0.98, or it has no corners |
| A block, spherical | no more than a quarter of the way round from its middle |
| Speed | 2000 m/s; a step that can't be followed stops short and says so |
| Lights | the 16 that reach the eye most, each stopped by its 128 nearest solids |

Approximate, and where: a walker's capsule stays upright by turning about its
foot; a tumbling prop is a rigid body with one number for its inertia and flat
equations within one step; a model is laid out flat about its own middle, which
is off by about `size³ / (6 radius²)`; the eyes of a carried view are blended
between steps along the motion that joins them.

## Not here

Refused with what to do instead: Rigidbody, joints, character motors, water,
terrain, corridors, portals, particles, decals, skinned animation, navigation,
2D, LAN play, VR, ray tracing, web and Android. Sky, volumetric fog, ambient
occlusion and depth of field read flat depth and stay off.
