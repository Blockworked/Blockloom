# Corridors

A corridor is a shape swept along a path: a road, a rail line, a river, a
footpath, a pipe. They are one system with different profiles, not five.
Study 452 is where the decisions come from.

## Kernel

`blockloom-corridor` has no Bevy and no I/O, so the editor, the runtime and a
build all run the same code.

- `path.rs`: knots with stable ids. `Auto` knots work out their own handles,
  `Smooth` ones hold authored ones. Each knot carries a width factor and a
  bank angle. `insert` cuts a cubic without changing its shape,
  `Path::through` threads a path through points and `drape` sets a path on a
  height function.
- `profile.rs`: strips (open or closed outlines), surfaces and lanes, in
  metres across and up. `Preset` holds a road, a path, rails, a river and a
  pipe, all of them plain profiles with nothing special about them.
- `frame.rs`: which way is up. `Level` keeps the world's up and refuses a
  path going straight up. `Carried` turns the frame as little as it can (the
  double reflection method) and spreads the leftover turn around a closed
  loop. Banking is applied afterwards.
- `compile.rs`: the bake. Rings are placed until the swept surface is within
  `Quality::deviation` (1 cm) of the true curve, counting the profile's own
  reach, so a wide road gets more rings on a bend than a cable does.
- `track.rs`: metres along a corridor. This is the chord length of the baked
  rings, so a distance always lands on the surface the player sees.
- `sweep.rs`: the picture is cut into pages of at most 64 rings or 64 m so
  culling works, with vertices repeated wherever the texture needs it. The
  solid is one welded mesh, because a wheel or a walker must not feel the
  seams of the picture.
- `glb.rs`: the picture as a self-contained GLB carrying its revision.
- `footprint.rs`, `network.rs`: what worldgen and navigation read.

A bad source is refused with the knot and the place: knots on the same spot,
a bend tighter than the profile, a corridor through itself. Going over itself
is allowed, and an overpass is never a junction: only an authored `Join`
connects two corridors.

`COMPILER_VERSION` and `METRIC_VERSION` are part of a bake's identity. Raise
the first when the same source gives other bytes, and the second when the same
distance lands somewhere else. The `SUMS` test fails when the bytes move.

## Reading one

- **Movement** asks a `Track` for the pose at a distance, the nearest
  distance to a point, or a point along a named lane.
- **Worldgen** builds a `Footprint` from a track and a rule (how far the
  corridor reaches, how it fades, what height it wants) and asks each column
  for its influences. An answer depends on that column only, never on which
  tile asked, so tiles meet. `Footprint::changed` is the tiles an edit
  touches: those the old corridor reached and those the new one does.
- **Navigation** asks a `Network` for a route over the joins, one leg per
  corridor.
