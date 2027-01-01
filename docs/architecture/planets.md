# Planets

Round worlds to stand on, dig into and look at from space, as one surface at
every distance. Study 470 is where the decisions come from, with its frame and
movement rules from 455 and 427. How to make one is in
[Planets](../planets.md). Who decides where bodies are is a boundary of its
own, in [Where bodies are](planet-bodies.md).

A planet is one document in the project's list, `Project.planets`, and a
`Planet` component on an actor stands it in a scene. A project with neither
runs none of this, is saved as it was and sends nothing new.

## The crate

`blockloom-planet` has no Bevy and no I/O. The editor, the runtime and a build
run the same code, in double precision, with `libm` for every function whose
last bit could differ between machines.

- `doc.rs`: what is saved, a `.blockplanet`. `FORMAT` is `1`. Unknown fields
  and newer formats are refused. `body` names the body for good.
- `check.rs`: what stops a planet, and what is only odd, each with the field
  it is about.
- `sphere.rs`: the cube sphere. A `Tile` is a face, a level and two whole
  numbers. Corners are found from whole numbers along shared edges, so two
  tiles ask about the very same direction, and get the very same answer.
- `ground.rs`: `Ground` answers for a direction: height, slope, color. Land
  comes from noise in space, never from a face's own coordinates, so no seam
  or pole shows in it. Landmarks, strokes and dig sites lie over that in a
  grid that finds the few near a tile.
- `mesh.rs`: a tile's 32 by 32 cells. Where the next tile is coarser, its edge
  skips every other corner. `seams` lists the edges of a whole surface that
  meet nothing, and the tests want none.
- `cut.rs`: which tiles to show. Tiles side by side differ by at most one
  level, and a tile is split only when all four children are there.
- `volume.rs`: a dig site. Solid or not is a number in each cell of a block
  whose top cells are the ground's own, so the rim has the ground's corners.
  Air is written down as air. What was never dug is the ground as grown.
- `air.rs`, `gravity.rs`, `motion.rs`, `place.rs`, `pick.rs`, `edit.rs`.

`LAND_VERSION` goes up when the same recipe would grow other land.

## In a game

`blockloom-runtime/src/planet/`. `Planets` holds what stands in the scene, and
everything else asks it.

- `solid.rs` lays the finest tiles under whatever can touch the ground, for
  each body and never for a camera. What a step needs is there in that step.
  What will be needed soon is made ahead on a task. Each piece has the
  triangles of its neighbours that touch its edge (`Patch::solid`): physics
  drops a push at an edge with nothing on its other side, and a body that
  comes down right on a seam would fall through both pieces.
- `weight.rs` is the one owner of weight. While a planet pulls, Rapier's own
  gravity is off, and each loose body gets its weight as one force for one
  step. Controllers ask for theirs. Nobody gets both. Where nobody knows, the
  physics step waits.
- The motor and controller have a basis of their own. When up changes, the
  heading is carried over along the shortest turn, and velocity in the scene
  isn't touched. An ordinary motor state is byte for byte what it was; a
  leaning one starts with `0xff` and its basis.
- `draw.rs` draws one cut for all cameras, so two views never disagree.
  Changed ground is made whole and swapped in at once. A tile is hidden only
  when the solid ball under the lowest ground hides it from every camera.
- `air.rs` and its pass work out air, clouds, stars and the sun for each pixel
  from where the eye is, inside or outside. The engine's own sky, fog and
  cloud layers are off while a planet is there, so no sky is drawn twice.
- `outlook.rs` pulls the view out. It moves a camera and nothing else.
- `verbs.rs` are the blocks. `share.rs` is the network. `tool.rs` is what the
  editor sees. `trial.rs` plays a list of steps and keeps what is seen.
- Rays that meet nothing in the physics world are asked of the planet itself,
  so a long shot ends on a mountain that nobody stands near.

## What a change goes through

In Studio a change goes into the planet's document, in one undo step. In Play
it is an `Edit` in the run, laid over the author's planet, which stays as it
was. The world with the authority numbers them. `News { body, from, edits }`
is taken in order: what is there already is skipped, and a gap is refused.
They are saved half a second after the last one and when a run ends, in
`SaveData.planets`, by the save's own write and swap.

A LAN guest gets them as pages of 64 under `@planets/`, which a late one gets
like everyone else. The time the sky is at goes in every snapshot's `sky`.
`blockloom_net::game::SCHEMA` is 15 for that, and the editor's protocol is 58.

## How exact it is

`cargo test -p blockloom-runtime --lib far_ -- --nocapture` measures this with
the functions a frame uses, a 1920 by 1080 picture and a field of 60 degrees.
Results are in the tables it prints. `cargo run --release -p blockloom-planet
--example choose` times the choice of tiles the same way.

`blockloom-runtime --try-planet sample:round-worlds scripts/planet-trip.json
DIR` walks, pulls the view out to the whole planet and back, and walks on. It
keeps every frame as a picture, and what each one cost in `frames.jsonl`.

Places between bodies are a `Place`, whole sectors and a rest, subtracted
before anything is rounded. Within a scene the engine's single precision
places count from the scene's origin. A tile's corners are snapped to the grid
that single precision has at that radius, and a tile's own origin is on it
too, so the corners that two tiles share are the same number after they are
added up.

## Not here yet

- Floating the whole scene's origin. A planet of over 8 km radius is off by
  more than about a millimetre on its far side.
- Navigation meshes on a planet, and a sea to float in.
- Shadows of mountains past the reach of the scene's shadow maps.
- Flying from one planet's ground to another's.

## The sample

`physics/sample/round_worlds.rs`. Seabright has the coast, a quarry to dig in
and a lighthouse. Ember is its moon, and the second scene stands on it. Both
were made with the same fields as any other planet.
