# World generation

One graph format, one editor and one set of matching tools grow every kind of
world: VOXEL's cubes, a Terrain, real 3D ground and flat tile maps. Study 471
is where the decisions on matching come from. The format itself is in
[voxel-worldgen.md](../voxel-worldgen.md), and what a creator does with it
outside VOXEL is in [worldgen.md](../worldgen.md).

## Who owns what

| Part | Where | Knows |
| --- | --- | --- |
| The graph | `blockloom-worldgen` | Nodes, parameters, seeds, noise, climate, biomes, regions, masks, positions, structures, routes, rivers. No blocks, no scene, no files. |
| Editing it | `source.rs`, `edit.rs`, `catalog.rs` there | A `.blockgen`'s text as cards and wires, and edits that rewrite only the bytes they change. |
| Matching | `fit/` there, behind the feature `fit` | Examples, measures, starting graphs, the search, rules and held-out scores. |
| Cubes | the VOXEL plugin | Pages, block states, stamps, storage and streaming. |
| Scenes | `blockloom_core::worldgen` | The `Worldgen` component, and turning a graph into a Terrain, meshes or tiles. |
| The editor's side | `blockloom-app/src/commands/worldgen/` | The panel's tools, previews, and the file and undo work around them. |
| Playing | `blockloom-runtime/src/worldgen.rs` | A new world every run. |

A material is a number to the crate (`Matter`). Whoever owns the world says
what a name means through one function, `resolve(name)`: a block for VOXEL, a
layer for a Terrain, a surface for a solid, a tile set for a map. A graph that
names something the world lacks is refused with the names it does have.

VOXEL re-exports the crate, so its graphs, its `.blockgen` files and what
every seed makes are what they were. `plugins/voxel/src/graphgen/pinned.rs`
checks fifteen graphs on three seeds each against `tests/worlds/pins.txt`. A change that moves one
changes somebody's world: raise the evaluator version and say so.

## What a graph can be asked

`Graph` answers questions instead of building a world, so each kind of world
asks only what it needs.

| Question | Used by |
| --- | --- |
| `page`, `column` | cubes |
| `land`, `land_at` | Terrain: the height of the top ground between cells, what covers it, water |
| `shell` | 3D ground: the whole surface, roofs and undersides included |
| `slice`, `stood` | tiles from the side |
| `field` | tiles from above |
| `objects`, `sites`, `ways`, `streams` | all of them: what stands where, by an id that stays |

None of these goes through another one's data. A solid is never a height map
with holes, and a slice is read from the graph and not from a mesh.

## Growing into a scene

`worldgen::grow(place, actor, seed)` is a function of the scene and the
project's files. It answers with actors to add, change and remove, the files
they name, and a report. The editor writes that to disk as one undo step. A
running game holds it in memory (`vfs::hold`). One seed is one world in both.

What grows is ordinary: Terrain layers and scatter, prefab instances,
corridors, tiles. Everything that works on those by hand goes on working, and
nothing at run time needs the graph unless **New world every run** is on.

The component keeps a receipt (`Grown`) of what it made, by keys such as
`building/huts/3,-1` that name the rule and the place. Growing again

- changes and removes only what the receipt lists and nobody touched since,
- lays brush strokes back over the new ground as differences from the ground
  that grew,
- keeps the land inside a kept area, faded into the new land around it, and
- leaves anything moved, changed or deleted by hand as it was left.

The order on a Terrain is fixed: height, wear, corridors that were there
already, levelled sites for buildings, rivers, routes, covers, plants. Routes
look for their way on the finished ground, so one graph gives a road that goes
round each seed's own hills.

### Solid ground

`shell` is a surface net over the graph's density: one vertex a cell that the
surface passes through, moved to where the density crosses zero. The top
ground is still laid out as a Terrain's is, and the difference is handed to
the net as a shift, so roads and floors are level in the mesh too. Buildings
under an overhang get a ledge of their own. The result is saved as one GLB per
32 steps with a triangle mesh collider.

### Tiles

One step of the graph is one tile. A material is a tile set of that name,
which picks its own edges, or a tile's number. An object is a tile set too, or
a prefab. Tiles painted by hand stay.

## Matching

`fit` never sees a scene. It gets examples as `Evidence`: heights, covers and
marks, each spot with what is known there and nothing where it isn't. A
candidate graph is measured the same way, on several seeds, and the search
turns its parameters until the measures are as far apart as another seed of
the same land would be. Whatever an example can't settle is said to be open,
a third of each example is held back to check with, and rules are checked on
seeds the search never used. The answer is a `.blockgen` like any other.

Scenes reach it through `fitting.rs`, which reads a Terrain, a solid or a map
into evidence and names the layers or sets there are. VOXEL reaches it through
its own `reference` module. Both use the panel's one form.

`references/` is never copied into a build, and the search is behind a feature
that the runtime doesn't turn on. In this workspace Cargo shares features, so a
player built here alongside the editor can carry that code, unused.

## What it doesn't do

- A multiplayer game plays the world saved in its scene.
- A Terrain has one height a spot. Caves in its graph are left out with a note.
- Solid ground has one level of detail and plain colours, keeps no brush
  strokes, and leaves out water under a roof.
- A tile map is at most 256 tiles a side. Roads need the view from above.
- Matching reads land from above. A side-on map can't be an example.

## The sample

Sketched valley (`physics/sample/sketched_valley.rs`) is a graph matched to a
height picture and a coloured map, with woods, houses and a road to an inn.
Every run is a new valley. `res/samples/sketched-valley/make.py` draws the
pictures and makes the match again.
