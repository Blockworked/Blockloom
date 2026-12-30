# Growing a scene

A World generator grows land from a graph into an ordinary scene. It works in
3D and 2D projects. (VOXEL's cube worlds use the same graphs through the
plugin.)

## Quick start

1. Add a **World generator** to an actor. A `Terrain` form grows that actor's
   Terrain component, and a `Solid` form grows a 3D mesh in a box over it
   without needing Terrain. `Side` and `Above` grow the tiles of an actor
   whose visual is a Tilemap. In a 3D scene, **Add > Generated land** makes a
   Terrain with a stock graph, and **Add > Generated crags** makes a Solid
   actor with one. In a 2D scene, add a Tilemap actor, put the World
   generator on it, and choose `Side` or `Above` for its form.
2. Open the **World generation** panel. **Graph** opens the nodes, **Use a
   graph** picks a saved `.blockgen` file, and **Preview** shows the land from
   above or cut along a line before the scene changes. The component has
   **Grow** and **New seed** buttons.
3. **Grow** writes the result into the scene as ordinary Terrain layers,
   scatter, prefabs, corridors, meshes or tiles. **New seed** grows different
   land by the same rules. The same graph and seed make the same world.

Growing the scene is one undo step. The `.blockgen` file and the generated
terrain or mesh files stay in the project like any new asset after an undo.
What grew is saved with the scene.

## Forms

| `form` | UI label | Needs | What it grows |
| --- | --- | --- | --- |
| `Terrain` | Terrain | The actor's Terrain component | One height a spot, painted layer weights, scatter, prefab copies, standing water, river and way corridors. |
| `Solid` | 3D mesh | Nothing else on the actor | Closed triangle-mesh ground with caves, overhangs and floating islands, saved as GLB chunks with triangle mesh colliders. |
| `Side` | Tiles, from the side | The actor's Tilemap visual | One slice through the land at `centre[1]`, one tile per graph step, including caves and floating ledges. |
| `Above` | Tiles, from above | The actor's Tilemap visual | Top ground cover and water per column, routes painted as tiles, structures, objects or prefabs. |

`form` defaults to `Terrain`. On a Terrain or Solid, graph X and Z map to actor
space through `centre` and `metres`, and graph height Y maps through `floor`
and `metres`. On a Side or Above map, one graph step is one tile and `metres`
is ignored: the tile at a column is the graph cell at that X/Z, and a Side
map's rows run down through graph height Y around `floor`.

### World generator fields

These are the component's schema fields, defaults and limits.

| Field | Type | Default | Notes |
| --- | --- | --- | --- |
| `graph` | blockgen asset | empty | Must be a saved `.blockgen` in the project. |
| `seed` | whole number | `1` | The same seed always grows the same world. |
| `form` | `Terrain`, `Solid`, `Side`, `Above` | `Terrain` | See [Forms](#forms). |
| `size` | `[east, up, south]` metres | `[128, 64, 128]` | Used only by `Solid`. Each side is clamped to 1 to 8192 m, and the whole box is limited to 12,000,000 sampled cells. |
| `surfaces` | list of `{name, color}` | empty | Used only by `Solid`. At most 64 surfaces. Missing graph materials get a first look unless they are water. |
| `each_run` | switch | off | **New every run**: the game grows a world at run start instead of keeping the saved one. |
| `seed_from` | text | empty | **Seed variable**: shared variable holding the seed for `each_run`. |
| `metres` | number 0.05 to 100 | `1.0` | Advanced. Metres one graph step covers. Used only by `Terrain` and `Solid`. |
| `centre` | `[x, z]` | `[0, 0]` | Advanced. Graph X and Z at the actor. Each is clamped to -8,000,000 to 8,000,000. |
| `floor` | number | `0` | Advanced. Graph height at the actor's own height. Clamped to -8,000,000 to 8,000,000. |
| `wear` | list of erosion settings | empty | Used by `Terrain` and `Solid`. At most 8 entries, each `thermal` or `hydraulic`, applied before buildings, rivers and roads. |
| `strokes` | switch | on | **Keep brush strokes**: used on `Terrain`, `Side` and `Above`; hidden and ignored on `Solid`. |
| `kept` | list of kept areas | empty | Used on `Terrain`, `Side` and `Above`; hidden and ignored on `Solid`. At most 64 areas. Each has `name`, `at`, `size` and `fade`. |

When a `Solid` box is made, its horizontal sides round to even numbers of
steps centred on rounded `centre`, its bottom starts at the first whole step
at or above `floor`, and its height rounds to whole steps. The box is
limited on sampled cells including its boundary: `(x steps + 1) * (y steps +
1) * (z steps + 1)` must be at most 12,000,000. A bigger box is refused with
its step dimensions: use a longer step (`metres`) or a smaller `size`.

A Terrain looks for ground from `floor - 512` to `floor + 2048` steps and
flattens ground below `floor` at the actor's height; ground missing from that
window is also flat there. Notes report either when it covers at least 0.05%
of the land. A Solid looks only inside its box. An Above map looks from
`floor - 256` to `floor + 1024` steps and leaves columns with no ground empty.
A Side map reads the map-sized rectangle of cells around `centre` and
`floor`. A form stops with an error if the graph has nothing in view.

## Names, materials and objects

Material names match ignoring case and treating `_` and `-` as spaces, so
`oak_leaves` matches a layer or surface called `Oak leaves`.

- On a **Terrain**, material names are its paint layers. Missing names are
  added with a first look, up to the Terrain's limit of 4 layers. A graph
  naming more layers than fit stops with an error listing the layers it has.
  `water` is built in and is not a layer.
- On a **Solid**, material names are its Surfaces. Missing names are added
  with a first look, up to 64 surfaces. If a graph still names one that did
  not fit, growth stops with an error listing the surfaces it has. `water` is
  built in and is not a surface.
- On a **Side** or **Above** map, material names must match an existing
  named autotile set on the Tilemap, or be a sheet tile index below 16384
  written as a string such as `"57"`. Tile sets are not added automatically:
  a missing name stops with an error listing the map's tile sets. A water
  material on a map needs a tile set named Water (or its tile index). A named
  set paints its fill tile (the fully surrounded rule, or its first rule) and
  normal autotiling then picks its edges.
- An **object** prop on a Terrain is a scatter layer of that name, created
  if missing. If the name ends in `.blockprefab`, it places prefab copies
  instead. On a Solid, every object must name a prefab and there are no
  scatter layers. On a map, an object first paints a matching tile set or
  tile index; otherwise it must name a prefab, which stands as a child actor.
  On a Side map, objects only go on empty cells.
- A prefab is a `.blockprefab` file saved in the project. A graph that names
  a `.blockworld` cube prefab is refused: name a `.blockprefab` instead. At
  most 2000 prefab object placements are stood per growth; extras are left
  out with a note. Terrain scatter spots and structure prefab pieces are not
  counted against that limit. An object name that matches no prefab leaves a
  note when it has placements; a missing `.blockprefab` path stops growth.
- **Structures** place prefab pieces. Only prefab pieces are built: boxes
  and chests are left out with a note. On Terrain and Solid they level their
  ground (`bed` controls the blend); on Solid a building under an overhang
  gets a ledge of its own. On a Side or Above map they are placed flat
  without levelling; a Side map cannot turn them.
- **Routes** are solved as described below. `through` takes 2 to 32 `[x, z]`
  graph points, `steep` is 0.01 to 1 (default 0.12), and `kind` defaults to
  `Road`. On Terrain and Solid the kind must be `Road`, `Path`, `Rails` or
  `Pipe` (case-insensitive); an unknown kind is left out with a note.

```json
{"routes": [{"id": "road", "kind": "Road", "through": [[-104, 84], [102, -88]], "steep": 0.14}]}
```

On Terrain and Solid the route finds its way over the finished ground,
takes a gentler curve when the curve would exceed `steep`, bridges water
where going round costs more, and becomes an ordinary Corridor actor. On an
Above map, `kind` names a tile set (or tile index), the route paints that
tile along its solved course and reports how much of its length crosses
water; it keeps 4 tiles clear of building rooms. On a Side map routes are
left out with a note: a side view has no room for them.

## Examples

Each example below is a complete `.blockgen` graph. The field values beside
it are the World generator settings that grow the described form. Save the
graph under `assets/worlds/` before selecting it.

### Terrain

Use an actor with a Terrain component. A default Terrain is 256 by 256 metres
at 257 samples a side. Give its World generator `form: "Terrain"` (or leave
the default), `graph: "assets/worlds/valley.blockgen"`, `seed: 5`,
`metres: 1`, `centre: [0, 0]` and `floor: 0`. The graph grows hills with sand
near sea level, grass above, pines, a sea at height 10 and a road.

```json
{
  "version": 2,
  "parameters": {
    "land_height": {"value": 18, "min": 4, "max": 60, "unit": "metres"},
    "relief": {"value": 16, "min": 0, "max": 60, "unit": "metres"},
    "width": {"value": 90, "min": 20, "max": 400, "unit": "metres"},
    "sea_level": {"value": 10, "min": 0, "max": 60, "unit": "metres"}
  },
  "climate": {"temperature": 0, "moisture": 0},
  "exports": {
    "land": {"type": "sum", "inputs": [
      {"parameter": "land_height"},
      {"type": "multiply", "inputs": [
        {"parameter": "relief"},
        {"type": "noise2d", "scale": {"parameter": "width"}, "octaves": 4, "persistence": 0.42, "seed": "land"}]}]}
  },
  "biomes": [{
    "name": "valley",
    "terrain": {"type": "sum", "inputs": [{"type": "import", "name": "land"}, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
    "materials": {"type": "solidity",
      "solid": {"type": "queue", "queue": [
        {"type": "range",
          "density": {"type": "sum", "inputs": [{"type": "y"}, {"type": "multiply", "inputs": [-1, {"parameter": "sea_level"}]}]},
          "ranges": [{"to": 1.5, "material": "sand"}]},
        "grass"]},
      "empty": {"type": "horizontal", "top": {"parameter": "sea_level"}, "material": "water"}},
    "props": [{"id": "pines", "positions": {"type": "triangular", "spacing": 8, "jitter": 0.8, "seed": "pines"}, "on": ["grass"], "chance": 0.5,
      "prop": {"type": "object", "name": "Pine", "scale": [0.8, 1.5], "radius": 1.2}}]
  }],
  "routes": [{"id": "road", "kind": "Road", "through": [[-60, -40], [60, 40]], "steep": 0.18}]
}
```

On a default Terrain, growth adds `Sand` and a `Pine` scatter layer with a
first look. It writes Terrain layers `Grass` and `Sand`, a `Pine` scatter
layer, standing water at graph height 10, and a `Road road` Corridor. The
Terrain's `size`, `resolution` and `height` set the sampled area and
resolution; `height` is raised if the highest ground needs it (4% headroom
plus 1 m, rounded up to a multiple of 8). Terrain has one height a spot:
graph caves are left out with a note, and lower hollow ground keeps only its
highest surface, noted when it covers at least 0.05% of the land. Keep
heights inside `floor - 512` to `floor + 2048` steps, and keep the graph
within the Terrain's `size` around `centre`.

### 3D mesh with caves and a sky island

Give the actor a World generator with `form: "Solid"`, `graph:
"assets/worlds/crags.blockgen"`, `seed: 5`, `metres: 1`, `centre: [0, 0]`,
`floor: 0`, `size: [128, 48, 128]` and these surfaces:

```json
{"surfaces": [{"name": "Moss", "color": "#47602F"}, {"name": "Rock", "color": "#77736C"}]}
```

The box covers X and Z from -64 to 64 metres and Y from 0 to 48. The graph
is hills from 12 to 24 metres, a floating slab from Y 32 to 39 bounded to
X and Z -12 to 12, and a cave route through the hills around Y 11 to 12.

```json
{
  "version": 2,
  "climate": {"temperature": 0, "moisture": 0},
  "caves": [
    {"points": [[-40, 12, 0], [0, 11, 0], [40, 12, 0]], "radius": 4, "wander": 0.3}
  ],
  "biomes": [{
    "name": "crags",
    "terrain": {"type": "max", "inputs": [
      {"type": "sum", "inputs": [
        18,
        {"type": "multiply", "inputs": [
          {"type": "noise2d", "scale": 36, "octaves": 3, "seed": "hills"},
          6]},
        {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
      {"type": "min", "inputs": [
        {"type": "sum", "inputs": [{"type": "y"}, -32]},
        {"type": "sum", "inputs": [39, {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
        {"type": "sum", "inputs": [12, {"type": "multiply", "inputs": [-1, {"type": "abs", "input": {"type": "x"}}]}]},
        {"type": "sum", "inputs": [12, {"type": "multiply", "inputs": [-1, {"type": "abs", "input": {"type": "z"}}]}]}]}]},
    "materials": {"type": "solidity",
      "solid": {"type": "queue", "queue": [
        {"type": "depth", "layers": [{"thickness": 2, "material": "moss"}, {"thickness": 3, "material": "rock"}]},
        "rock"]}}
  }]
}
```

The 129 by 49 by 129 sampled lattice (815,409 cells, under the 12,000,000
limit) becomes a closed triangle-mesh surface saved as GLB chunks 32 steps
across, each with a triangle mesh collider: solid ground, a tunnel with a
floor and roof, and a floating slab with an underside. `Moss` and `Rock`
colour the surface by the depth queue. Floating islands are ordinary terrain
density, here `max` of the ground and a bounded slab; version 2 `domains`
can stack an island over a valley with its own biomes and materials. Solid
has one mesh level of detail, plain surface colours, no brush strokes or
kept land, and leaves out water under a roof with a note. Use a larger
`metres` or a smaller `size` to keep the box inside the cell limit; raising
`metres` makes every graph step cover more ground.

### Tiles, from the side

Use an actor with a Tilemap visual of 64 by 48 tiles (tile size 16 by 16 in
this example) and autotile sets named `Grass`, `Stone` and `Bush`, each with
an Edge rule for mask 85 on sheet tiles 1, 2 and 3. Give its World generator
`form: "Side"`, `graph: "assets/worlds/side.blockgen"`, `seed: 5`,
`centre: [0, 0]` and `floor: 0`. `metres` is ignored.

```json
{
  "version": 2,
  "climate": {"temperature": 0, "moisture": 0},
  "caves": [{"points": [[-26, 6, 0], [0, 5, 0], [26, 6, 0]], "radius": 3, "wander": 0.2}],
  "biomes": [{
    "name": "hills",
    "terrain": {"type": "sum", "inputs": [
      14,
      {"type": "multiply", "inputs": [
        {"type": "noise2d", "scale": 28, "octaves": 2, "seed": "hills"}, 3]},
      {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
    "materials": {"type": "solidity",
      "solid": {"type": "queue", "queue": [
        {"type": "depth", "layers": [{"thickness": 2, "material": "grass"}]},
        "stone"]}},
    "props": [
      {"id": "bushes", "positions": {"type": "row", "spacing": 6, "jitter": 0.7, "seed": "bushes"}, "on": ["grass"], "chance": 0.5,
        "prop": {"type": "object", "name": "Bush"}}
    ]
  }]
}
```

`Side` reads the single graph plane at Z = `centre[1]`, one graph step per
tile. The 64 columns cover graph X -32 to 31 and the 48 rows cover graph
height 23 at the top down to -24 at the bottom, so the two middle rows stand
at graph heights 0 and -1. The graph cuts hills, a tunnel under them and
bushes on the grass: a `Bush` object paints its tile set where the cell is
empty, and a graph step that is empty is tile -1. Tile sets already on the
map paint tiles; prefab objects still stand as child actors on empty cells.
There is no scatter layer. Routes are left out with a note. A side map
cannot be matched from a reference, because matching reads land from above.
A Tilemap is at most 256 tiles a side.

### Tiles, from above

Use an actor with a Tilemap visual of 64 by 64 tiles (tile size 16 by 16)
and autotile sets named `Grass`, `Sand`, `Water`, `Path` and `Tree`, each
with an Edge rule for mask 85 on sheet tiles 1 to 5. Give its World
generator `form: "Above"`, `graph: "assets/worlds/country.blockgen"`,
`seed: 5`, `centre: [0, 0]` and `floor: 0`. `metres` is ignored.

```json
{
  "version": 2,
  "climate": {"temperature": 0, "moisture": 0},
  "biomes": [{
    "name": "country",
    "terrain": {"type": "sum", "inputs": [
      16,
      {"type": "multiply", "inputs": [
        {"type": "noise2d", "scale": 30, "octaves": 3, "seed": "land"}, 8]},
      {"type": "multiply", "inputs": [{"type": "y"}, -1]}]},
    "materials": {"type": "solidity",
      "solid": {"type": "queue", "queue": [
        {"type": "range",
          "density": {"type": "sum", "inputs": [{"type": "y"}, -15]},
          "ranges": [{"to": 1.5, "material": "sand"}]},
        "grass"]},
      "empty": {"type": "horizontal", "top": 15, "material": "water"}},
    "props": [
      {"id": "trees", "positions": {"type": "triangular", "spacing": 8, "jitter": 0.7, "seed": "trees"}, "on": ["grass"], "chance": 0.35,
        "prop": {"type": "object", "name": "Tree"}}
    ]
  }],
  "routes": [{"id": "lane", "kind": "Path", "through": [[-28, -20], [28, 20]], "steep": 0.4}]
}
```

The 64 columns cover graph X -32 to 31 and the 64 rows cover graph Z -32 to
31 from north to south. `Above` reads each column's top cover from the
graph, with caves and hollows off: grass above the beach, sand on low
ground, and water where the empty material fills below height 15. A route
whose `kind` names a tile set paints that tile along its solved course (here
`Path lane`, about 69 tiles long, with about 7 tiles over water); a `Tree`
object paints its tile set on ground clear of building rooms and cells the
route painted. Cells with no ground or no cover are empty (tile -1). Only
tile sets already on the map are available; objects that do not name a tile
set or tile index must name a prefab, which stands as a child actor on its
cell. Structures place prefab pieces without levelling, and only prefab
pieces are built. A map from above is matched from its covers only; heights
are unknown on it.

## Limits and omissions

### Hard constraints

- A graph is a version 1 or version 2 `.blockgen` in the project. It holds
  at most 4096 density nodes after imports expand (material providers, props
  and positions each have their own 4096 cap). Other graph limits are 8
  domains, 8 overlays, 8 structures (1 to 64 pieces each, at most 256 cells
  on a side), 64 cave routes (2 to 64 points each, radius 2 to 16, wander 0
  to 1), 8 cave networks, 4 river networks, 16 routes (2 to 32 `[x, z]`
  points, steep 0.01 to 1), and props reaching at most 16 cells from their
  anchor. See [Voxel worldgen graphs](voxel-worldgen.md) for the node format
  and the rest of the graph limits.
- `metres` is 0.05 to 100. `size` sides are 1 to 8192 m, and a Solid box is
  limited to 12,000,000 sampled cells including its boundary. `centre` and
  `floor` are clamped to -8,000,000 to 8,000,000.
- A Terrain has 1 to 4 layers. A Solid has at most 64 surfaces. `wear` has at
  most 8 entries and `kept` at most 64 areas. A Tilemap holds at most 256 by
  256 tiles (the graph's own slice reader also caps one slice at 4,000,000
  cells).
- A Terrain needs its Terrain component; `Side` and `Above` need a Tilemap
  visual; `Solid` needs neither. The graph and prefab files must be saved
  files in the project. Tile sets on a map are never created by a graph, and
  prefabs must be `.blockprefab` files, not `.blockworld`.
- At most 2000 prefab object placements are stood per growth; extras are
  left out with a note. Terrain scatter spots and structure prefab pieces do
  not count against that limit. An object name that matches no prefab leaves
  a note when it has placements; a named `.blockprefab` path that does not
  exist stops with an error.
- A route needs 2 to 32 `[x, z]` graph points within 16,777,216 either way
  and `steep` in 0.01 to 1. Land examples hold 16 to 512 samples on each
  side (256 to 262,144 samples); a match uses at most 8 examples and 16
  rules and places. `every` is 1 to 64 and picture `width` is 16 to 32768,
  in the form's unit: metres when `metres` is 1, graph steps otherwise, or
  tiles on an Above map. Files under `references/` are at most 64 MiB;
  pictures are at most 4096 pixels a side. A View example uses 10 to 150
  degrees across, horizon 0 to 100% and eye height 0.1 to 500 units.
- Matching stops with an error on a `Side` map: it reads land from above. It
  reads Terrain land, Solid ground as the Terrain its graph would grow, and
  an Above map from its cover only. A rule marked Must that is broken or
  unknown stops the match writing a graph. References are kept under
  `references/`; builds and project archives leave them out.

### Not supported, or left out with a note

- **Terrain**: one height a spot, so no caves, overhangs, arches or stacked
  floors. Graph caves are left out with a note; lower hollow ground keeps
  only its highest surface with a note; below `floor` and columns with no
  graph ground are flat, with notes when they cover at least 0.05% of the
  land. Standing water becomes one Water actor per level, for the six
  largest levels with at least 48 samples each; graph streams become river
  Corridors for the 24 longest streams. Layers are limited to 4 painted
  slots, and there are no mesh-only surfaces.
- **Solid**: no hand sculpting, brush painting or Kept land; `strokes` and
  `kept` are hidden and ignored. There are no Terrain layers or scatter
  layers; surface colours are plain vertex colours and there is one level of
  detail. Water under a roof, such as a flooded cave, is left out with a
  note. `size` must fit the cell budget; ground outside the box is not made.
- **Side**: only the plane at `centre[1]` is read; routes are left out with a
  note; structures cannot be turned; objects only go on empty cells, where
  tile objects paint them and prefab objects stand on them; a Side map cannot
  be used as a matching example.
- **Above**: tiles show only top cover and water; the map has no vertical
  axis, caves or lower floors. Routes paint tiles rather than making
  corridors. Objects paint tiles or stand prefabs; structures stand pieces
  without levelling. Only tile sets already on the map can be used.
- **Matching**: it reads land from above, so it cannot recover a road or
  river course from an example, nor caves, overhangs or stacked surfaces.
  Solid examples ignore caves and overhangs; Above examples have no height
  data. A View example assumes an ordinary lens and its stated width,
  horizon and eye height; a view alone leaves numbers open. A built game
  carries neither `references/` nor the match record, only the resulting
  graph as an ordinary asset.
- **New every run**: a multiplayer game plays the world saved in its scene
  instead and reports a message. If growing at run start fails, the game
  reports the error and plays the saved world.

## Keeping your own work

Edit what grew like anything else.

- Something you moved, changed, deleted or hung something of your own on
  stays that way when you grow again. Generated actors such as prefabs,
  corridors and water are tracked by a receipt of what the generator made.
  Changing a prefab's own file is not a hand change to its copies: copies
  follow the file and still make way for new land.
- **Keep brush strokes** (`strokes`, on by default) lays hand sculpting and
  painting over new land as differences from what last grew. It covers
  Terrain height and paint, and tiles painted by hand on a map when their
  tile or set differs from what last grew. It does not apply to `Solid`. If
  the Terrain or map changed size since it last grew, brush strokes cannot
  be laid back and a note says so.
- A **Kept land** area (`name`, `at`, `size`, `fade`) holds its ground. On a
  Terrain it blends the held height into new land over `fade`, keeps paint
  where the hold is over half, and keeps scatter spots where the hold is
  over half. On a tile map it keeps tiles where the hold is full (inside the
  box); `fade` does not keep partial tiles. It is hidden and ignored on
  `Solid`.
- A Corridor of your own parented to the generator actor stays as it is
  drawn, and new ground comes to its bed; buildings and new ways keep clear
  of it. The generator's own route corridors are tracked by the receipt like
  every other grown actor.

## A new world every run

Turn on **New every run** (`each_run`) and the game grows its own world when
it starts, in place of the one saved in the scene. The generated files are
held in memory for that run, not written back into the project, and stopping
the game restores the authored scene.

Name a shared variable under **Seed variable** (`seed_from`) to choose the
seed. A numeric value is used as the seed (a fraction is truncated); text
holding a whole number is parsed as one; anything else counts as 0. 0 (or an
empty variable) draws a seed from 1 to 1,000,000,000 and writes it back to
the variable, so a saved variable brings a player back to the same world.
With no seed variable each generator draws its own fresh seed; generators
sharing a seed variable name share its seed. The grown seed is written to
the variable for blocks to read as well.

In a multiplayer game no new world is grown: the game reports a message and
plays the saved world instead. If growing at run start fails, the game
reports the error and plays the saved world.

## From a reference

Show it the land you want and it turns a graph's numbers until the graph
makes land like it. In the **World from a reference** panel, **Add an
example** reads part of this scene, another graph, a height picture, a
coloured map or a drawing, and **Match examples** makes an ordinary graph
from them. It runs on your computer, needs no service, and the finished game
carries neither the examples nor the match record.

Pictures go in the project's `references/` folder first. An example is kept
in `references/<name>.blockref`, the ask and answer in
`references/<name>.blockmatch`, and a new graph is written to
`assets/worlds/<name>.blockgen`. Neither existing graph nor project files are
overwritten by the match; choose the new graph with **Use a graph**, then
**Grow** it. The same ask gives the same answer.

**Add an example** can read:

- **World**: part of this scene's land as it stands, sampled at `every`-unit
  intervals. On a Terrain this includes hand edits; on a Solid it reads the top
  ground the graph grows, since a solid has no sculpting; on a map from
  above it reads the painted tile sets as cover. Ground under and within 2
  metres of roads and buildings on a Terrain or Solid is unknown. On a map
  from above, cells painted by graph objects or route kinds, and loose tiles
  outside any tile set, are unknown.
- **Graph**: land another `.blockgen` grows on a seed (the generator's seed
  if empty), in that graph's own material names.
- **Heights**: a grey height picture, brighter is higher. Set both Black is
  at and White is at, or leave both empty and give the relief (1 to 2048
  units) between them when the level is unknown.
- **Map**: a flat-colour picture seen from above with a legend for layers,
  surfaces or tile sets and water, optionally with a height picture of the
  same place. A colour left out of the legend is unknown.
- **View**: a drawing or photograph from the ground with sky over the land,
  with its width in degrees, horizon percent and eye height. Its legend must
  name the sky and at least one ground cover. It gives the skyline and shares
  of ground colours, not exact heights.

**Match examples** tries graphs against the examples. Each example's **Use**
is Fit (match its land and prefab placements), Stamps (only its prefab
placements) or Check (only compare, do not fit). Leave **Start** on `Any` to
try the stock kinds (hills, peaks, ridges, mesas, isles, dunes), or set
`File` to turn the numbers of a graph you have; its parameters turn within
their ranges, and **Leave alone** keeps chosen parameter names or JSON
places. **Place prefabs** (on by default) turns prefab placements from the
examples into placement rules. Add **Rules to keep** (`ground` share,
`water` share, `height` range, `count` of a scatter thing, a dry
`flat_spot`, or a walkable `route` whose ends lie within 192 units on each
axis). A rule set to `Every` is checked on the generator's seed and eight
more; set `World` for only its seed. A rule marked **Must** is on by
default; if it is broken or unknown, the match writes no graph. Read the
answer before keeping the graph: it gives how far off the match is on seeds
it wasn't fitted on, a held-back score (a third of each Fit example at least
96 by 24 samples when no Check example is given), each rule's result, the
numbers that were turned, the numbers the examples don't settle, and what
was taken for granted. A score near 1 is as far off as another seed of the
same land.

The steps, rules and answer lines follow
[cube worlds](voxel-references.md), with these scene differences: rules
speak in metres when `metres` is 1 and in graph steps otherwise, and in
tiles on a map from above; covers are layers, surfaces or tile sets instead
of blocks; `ground` and `water` rules use those covers; and a `route` is
walked the way the scene's character controller walks (on an Above map,
terrain slopes do not stop it but water does). Scene **Add an example**
captures prefab placements, and **Place prefabs** in **Match examples**
turns them into placement rules. A Side map is refused by matching; a Solid
is matched as its top ground; an Above map is matched by its covers with
heights unknown. Built places and drawn roads are not separate fields here:
use Kept land or a Corridor in the scene to hold features still.

The **Sketched valley** sample is defined in
`blockloom-core/src/physics/sample/sketched_valley.rs`, with its source
files in `res/samples/sketched-valley/`. Its project has:

- `assets/worlds/country.blockgen` (the graph the match started from) and
  `assets/worlds/valley.blockgen` (the matched graph the scene uses).
- `references/valley-map.png` and `references/valley-heights.png`, the two
  pictures. `references/valley.blockref` is the map example captured with
  the height picture: 160 by 160 samples, 2 units apart, 320 wide, black at
  0 and white at 64, covers Grass, Moss, Sand, Rock and water, and an unknown
  corner where the map was left blank. `references/valley.blockmatch` is
  the record that repeats the match. It starts from `country.blockgen`,
  fits `valley.blockref`, and keeps two dry flat spots (9 units square,
  uneven by at most 2, within 30 units of `[-106, 86]` and `[106, -92]`)
  plus at most 45% water over X and Z -160 to 159. Its result reports close
  (1.6) on seeds it was not fitted on, 1.3 on the held-back land, and 5.3
  before fitting.
- `make.py` draws the two pictures and runs **Add an example** and **Match
  examples** again. `make.py --check` replays the recorded match, checks it
  gives the same graph, reopens and plays the project, builds the game, and
  checks nothing from `references/` ships.
- The sample's Terrain actor is 320 by 320 metres at resolution 257 with
  layers Grass, Moss, Sand and Rock, using `valley.blockgen` with seed 7,
  `each_run` on and `seed_from: "valley"`. The graph places the Inn and
  Cottage prefabs, an inn, cottages and farms, Pine, Oak, Bush and Boulder
  props, and a Road from `[-104, 84]` to `[102, -88]` with `steep: 0.14`.
  The project starts with the shared variable `valley` at 0, so each run
  grows a new valley, while the world saved in the scene is seed 7.
