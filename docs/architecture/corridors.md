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
  seams of the picture. Where two faces lean towards each other, as a deck
  and its kerb do, each runs a millimetre on into the other instead of
  sharing the corner. Rapier's internal-edge fix takes a shared hollow corner
  for one that sticks out, and without this a fast crate trips in the middle
  of a flat road (`blockloom-physics-probes/tests/corridor_seams.rs`).
- `glb.rs`: the picture as a self-contained GLB carrying its revision.
- `footprint.rs`, `network.rs`: what worldgen and navigation read.

A bad source is refused with the knot and the place: knots on the same spot,
a bend tighter than the profile, a corridor through itself. Going over itself
is allowed, and an overpass is never a junction: only an authored `Join`
connects two corridors.

`COMPILER_VERSION` and `METRIC_VERSION` are part of a bake's identity. Raise
the first when the same source gives other bytes, and the second when the same
distance lands somewhere else. The `SUMS` test fails when the bytes move.

## In a project

The `Corridor` component (`blockloom-core/src/corridor/`) holds the source and
what it last baked to. The bake is made in the editor, never while playing.

- **The receipt.** `Corridor::baked` names the bake by key, a hash of the
  source, the texture and model files it uses and the two versions. The files
  are on the shelf, `.blockloom/cooked/corridors/<key>.{glb,cook,track}`: the
  picture, the solid and the distance table. The renderer, the physics cook and
  the `Track` all find theirs by that one key, so they can't disagree.
- **An edit is baked before it is filed.** `commands::commit` calls
  `corridors::settle`, so an undo step, a save and the running world hold the
  same corridor, whoever made the edit. Files are written before the receipt
  names them. `Corridor::carry` takes the receipt from the document before the
  edit, so a client can't write one.
- **A bad edit keeps the last good corridor.** `refused` says what is wrong and
  at which knot, `baked.source` keeps what the bake was made from, and Discard
  goes back to it. Problems lists it. A game won't build while a corridor has
  never been baked.
- **The shelf is a cache.** Delete it and the same bytes come back. A shipped
  game carries the shelf files its scenes name and only reads them.
- **Opening, reloading and Play** look at the texture, model and profile files
  again, so a file changed outside the editor is noticed there.
- **A `.blockprofile`** is a cross-section that any number of corridors follow,
  the way materials do: each keeps its own copy and its overrides.
- **`ColliderShape::Corridor`** is a static collider of the actor's own bake.
- **`corridor::ground`** shapes a hand-made terrain to corridors, with a limit
  on how far it may raise the ground so that a bridge stays one.

## Editing one

`edit/corridor.rs` in the runtime puts grips on the selected corridor: each
knot, one above it for its height, the handles of a `Smooth` knot, and one
between two knots that adds another. Letting go sends `CorridorShaped` with
the key of the source the drag started from, and one that changed meanwhile is
refused.

While a grip is held, `corridors/live.rs` shows the corridor as it will be. It
compiles the draft off the main thread, one at a time and always the newest,
and puts it in the picture's place with the picture's own materials. The
picture comes back when the bake of what was let go is in the world, or at once
when the drag is put back or can't be built. What bodies touch, and models set
along the way, stay the last bake's until then.

The same edits are commands (`create-corridor`, `add-knot`, `set-knot`,
`join-corridor`, `corridor-report` and the rest), so the shell and MCP can do
all of it. The Corridor section of the inspector shows what it baked to, and
the knots, strips, surfaces, lanes, attachments and joins as lists whose items
open one at a time (`components/items.rs`; another component's lists take an
entry in `LISTS`). A strip's points are lines of `across, up`.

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

## In a game

Blocks and scripts read the corridors of the running world through
`CorridorSense` (`corridor/measure.rs`), and Rust can call the same functions.

- `place_on_corridor` sets an actor on a corridor at so many metres, on a lane
  or so far to the right, facing along it. The first time is a jump. Called
  every tick it is a ride, and the cart takes along whoever stands on it.
- `corridor_at` is the place, heading, slope or width at a distance,
  `corridor_near` how far along, beside and above one an actor is, and
  `corridor_length` how long it is.
- `corridor_route` is the way from one actor to another over the joins: the
  metres left, the corridor to be on now, where to leave it and which is next.

A Pathfinder ([pathfinding](pathfinding.md)) reads its ground off solids, so
it takes a corridor and its bridges as they stand, with nothing to set up. It
doesn't read lanes or joins.

What a lane is for is its `usage` word. The engine gives it no meaning: that a
river carries a boat or a road is faster than grass is the game's to say.

## Not here yet

- Editing while playing, by hand or by blocks. A running world has the bake it
  started with.
- Baking only the stretch that changed. A whole bake costs little enough
  (`cargo run --release -p blockloom-corridor --example measure`: 10 km of road
  in 34 ms, a 200 m one in 0.3 ms) that nothing needs it yet.
- A curve-exact distance. Metres are the baked rings' own, and `short_by` in the
  stats says how much longer the true curve is.
- Lanes that weigh a Pathfinder's way, and a cart on a corridor as one of its
  moving decks.
- The browser editor shows and plays corridors but can't bake one.
- Terrain, grass and scatter don't move out of a corridor's way by themselves:
  ask a `Footprint`.

## The sample

Corridor valley (`physics/sample/corridor_valley.rs`) is a road with a bridge,
a closed railway with a railcar to ride, a river, and a path that goes back
through a pipe over the water. The ground is shaped by the corridors on it.
