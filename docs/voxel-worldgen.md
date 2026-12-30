# Voxel worldgen graphs (`.blockgen`)

A `.blockgen` asset describes a whole voxel world as node trees, in the
shape of Hytale's Worldgen V2: a world structure picks biomes from a
density map, and every biome is a terrain density, a material provider
and a list of props. Set the voxel `world` resource's `preset` to `graph`
and `worldgen_file` to the asset. Finite and streamed worlds give the same
cells, since a cell depends only on its coordinates, the seed and the graph.
An `infinite` world on Highlands land takes a graph too, for what stands
[above the land](#above-highlands-land).

```json
{
  "version": 1,
  "constants": {"base": 40, "sea": 36},
  "exports": {"hills": {"type": "noise2d", "scale": 60, "octaves": 3, "seed": "hills"}},
  "biome_map": {"type": "noise2d", "scale": 400, "seed": "biomes"},
  "default_biome": "plains",
  "transition": 8,
  "biomes": [
    {"name": "plains", "min": -1, "max": 0.3,
     "terrain": {"type": "sum", "inputs": [
       {"type": "multiply", "inputs": [{"type": "import", "name": "hills"}, 6]},
       {"type": "curve", "points": [[-16, 16], [16, -16]],
        "input": {"type": "base_height", "name": "base"}}]},
     "materials": {"type": "solidity",
       "solid": {"type": "queue", "queue": [
         {"type": "depth", "layers": [
           {"thickness": 1, "material": "grass"},
           {"thickness": 3, "material": "dirt"}]},
         "stone"]},
       "empty": {"type": "horizontal", "base": "sea", "top": 1, "material": "water"}},
     "props": [
       {"positions": {"type": "triangular", "spacing": 9, "jitter": 0.6, "seed": "trees"},
        "on": ["grass"], "chance": 0.7,
        "prop": {"type": "tree", "trunk": "wood", "leaves": "leaves", "height": [4, 6]}}]},
    {"name": "desert", "min": 0.3, "max": 1,
     "terrain": {"type": "curve", "points": [[-16, 16], [16, -16]],
       "input": {"type": "base_height", "name": "base"}},
     "materials": {"type": "solidity", "solid": "sand"}}
  ]
}
```

## World structure

- `constants`: named numbers (`base_height` and `horizontal` read them).
- `parameters`: numbers to tune without opening the graph, each
  `{"value", "min", "max", "unit", "help"}` (all but `value` optional).
  Anywhere a number goes, `{"parameter": "name"}` reads its value. A value
  outside its own range, or a reference to a parameter that isn't listed,
  stops the graph with a message naming it.
- `exports`: named density trees; `{"type": "import", "name": ...}` copies one in.
- `biome_map`: a density read at y 0 for each column.
- `biomes`: each has `min`/`max` over the biome map, a `terrain`, `materials`
  and `props`. `default_biome` answers where no range does.
- `transition`: cells over which neighbouring biomes' terrain densities blend.
- `foliage` on a biome: the leaf style its trees are drawn with, one of
  `autumn`, `jungle`, `dry`, `boreal`, `frost` or `birch`. Only distant
  Highlands terrain reads it, and it changes no cell.

### Climate charts (version 2)

Set `"version": 2` to pick biomes from two climate fields instead of one
map. `climate` holds a `temperature` and a `moisture` density, both read at
y 0 like `biome_map`. Each biome draws its preferred rectangle on that chart
with `temperature` and `moisture` as `[low, high]`; leave one out to accept
any value on that axis.

```json
{
  "version": 2,
  "climate": {
    "temperature": {"type": "noise2d", "scale": 400, "seed": "temperature"},
    "moisture": {"type": "noise2d", "scale": 300, "seed": "moisture"}
  },
  "biomes": [
    {"name": "dunes", "temperature": [0.2, 1], "moisture": [-1, -0.3], ...},
    {"name": "meadow", "temperature": [-0.4, 0.6], "moisture": [0, 1], ...},
    {"name": "swamp", "temperature": [0.3, 1], "moisture": [0.6, 1], "priority": 1, ...}
  ]
}
```

A column goes to the nearest rectangle: on each axis the distance to the
nearest edge (0 inside), squared and summed. An exact tie goes to the higher
`priority` (a whole number, default 0), then to the name that sorts first,
so reordering the list never changes the world. Every point has a winner, so
there is no `default_biome`; a gap between rectangles is split between its
neighbours, and a small rectangle alone in a large gap wins much of it.
Names must differ. `transition` blends terrain across the chart's borders
the same way. Version 1 graphs keep `biome_map` ranges and pick exactly as
before; `climate`, `temperature`, `moisture` and `priority` need version 2,
and version 2 has no `biome_map`, `default_biome`, `min` or `max`.

### Biome regions (version 2)

Climate alone gives patches of any size, can leave a rare biome out of a
whole continent and lets any two biomes meet. Add `regions` to a version 2
graph, or to one of its domains, to plan biomes instead. The world splits
into square regions `size` cells across (64 to 4096, default 512), each cut
into `sites` by `sites` squares (1 to 16, default 4, at least 16 cells
each). Every square holds one site, moved off its centre by at most
`jitter` of the square (0 to 0.2, default 0.1), and a column takes the
biome of the site nearest it. `warp` (0 to an eighth of a square, default
0) bends the borders by that many cells.

```json
"regions": {
  "size": 512, "sites": 4, "jitter": 0.1, "warp": 16,
  "rare": ["crystal"],
  "spawn": "plains",
  "apart": [["desert", "snow"]],
  "buffer": "plains"
}
```

Each site reads the climate chart at its own spot, so climate still shapes
the land and is read once per site rather than per column. Then:

- **`rare`:** every region holds each listed biome at least once. A site
  that already has it keeps it; otherwise one site, chosen by the seed,
  takes it.
- **`spawn`:** the site that owns column 0, 0 takes this biome, so a player
  starting at the origin starts there. Give that biome land above the sea.
- **`apart`:** the two biomes of each pair never share a border. Where they
  would, the site that ranks lower takes the `buffer` biome instead. Rare
  and spawn sites outrank the rest; between two ordinary sites the seed
  decides. The buffer cannot be in a pair, and two biomes that are both kept
  (rare or spawn) cannot be kept apart.

With jitter up to 0.2 every patch holds a disk whose radius is 0.3 of a
square before warp, so a 128-cell square never makes a sliver. A region's
plan reads only the seed, its coordinates and the first pass of the
regions around it, so any page reads the same biome at a column whatever
order pages load in, across region seams and below zero. `transition`
blends terrain across the planned borders as before.

### Stacked surfaces (version 2)

`domains` stacks up to 8 named surfaces at the same x and z: a valley
floor, a floating island over it and a cavern under it, each with its own
`climate`, `biomes` and `transition`. A graph with `domains` keeps those
three inside its domains, not at the root; `caves`, `constants` and
`exports` stay shared.

```json
{
  "version": 2,
  "domains": [
    {"name": "ground", "priority": 0,
     "climate": {"temperature": {"type": "noise2d", "scale": 400, "seed": "t"}, "moisture": 0},
     "biomes": [{"name": "meadow", ...}, {"name": "dunes", ...}]},
    {"name": "island", "priority": 2,
     "climate": {"temperature": -1, "moisture": 0},
     "biomes": [{"name": "frost", ...}]}
  ]
}
```

Each domain picks its own biome from its own climate and fills its own
terrain. Where two domains are solid in the same cell, the higher
`priority` owns it, so priorities must differ. Materials count depth and
space within the owning domain's run: the top of each domain is its own
surface, and `min_space` counts only open cells, not another domain's rock.
Open cells take the lowest-priority domain's `empty` material. Biome names
are unique across the whole graph. A prop belongs to the biome of the
domain whose floor it stands on, so an island grows its own props over a
valley of different ones. Cubic pages grow props on every floor; a full
column, the reference path, grows them on its top floor only. The board
draws each domain as a card holding its climate and biomes.

### Overlays (version 2)

`overlays` lists up to 8 bands of cells that take another biome's
materials and props without changing the terrain: snow on high land, lush
walls in caves under deep ground. The first overlay that holds at a cell
wins; otherwise the cell keeps its biome. Each overlay has a `name` (unique
among all biomes), `materials`, optional `props`, and any of:

- `altitude`: `[low, high]` on the cell's y.
- `height`: `[low, high]` on the column's `surface`.
- `depth`: `[low, high]` on `surface - y`, how far the cell is under the
  land.
- `where`: a density that must be positive at the cell.

Either end of a band may be `null` for open. `height` and `depth` need a
`surface` density beside the overlays: a 2D height read once per column at
y 0, which must not read y, so whole columns and pages measure from the same
land. Materials still count depth and space through the domain's own runs.
A prop belongs to the overlay that holds at the floor it stands on, so an
overlay with no props keeps trees off a summit. In a graph with `domains`,
each domain has its own `surface` and `overlays`.

```json
"surface": {"type": "import", "name": "height"},
"overlays": [
  {"name": "summit", "altitude": [72, null], "height": [62, null],
   "materials": {"type": "solidity", "solid": "snow"}},
  {"name": "lush", "altitude": [20, 40], "depth": [32, null],
   "materials": {"type": "solidity", "solid": "moss"}}
]
```

A band on altitude alone would also put snow on a tall pillar rising from
low ground; `height` is what limits the summit to high land.

### Cave routes (version 2)

`caves` lists up to 64 routes, each a tunnel through `points` (2 to 64
`[x, y, z]` cells) that is sure to connect them, from a sink at the surface
to a spring or a deep outlet.

```json
"caves": [
  {"points": [[63, 48, -1], [63, -70, -1], [127, -70, 65]],
   "radius": 3, "wander": 0.5, "seed": "upper", "water": {"level": -72}}
]
```

- `radius`: 2 to 16 cells (default 3).
- `wander`: 0 to 1 (default 0.5). Each stretch is cut where it crosses a
  64-cell region and bends once inside each region, by up to this share of
  its half length. The cuts sit on region faces, so neighbours always meet
  and any page carves its part without generating the rock in between.
- `water`: `level` and an optional `block` (default `water`). Cells of the
  route at or below the level are that block, the rest air. This is static
  fill for the generator; flowing water is still the fluid ticks' job.

Caves only hollow out terrain that would be solid, so a route through open
sky adds nothing. Where two routes overlap, water wins. Full columns and
cubic pages carve the same cells. Routes are authored, so a world has the
tunnels you list; `cave_networks` generates them.

### Cave networks (version 2)

`cave_networks` lists up to 8 networks that fill whole 64-cell layers
between `bottom` and `top` (1 to 16 layers) with a chamber in every cube,
joined by tunnels to the cubes next to it.

```json
"cave_networks": [
  {"top": -1, "bottom": -320, "seed": "deep", "radius": [2, 4], "chambers": [0, 6],
   "links": 0.3, "wander": 0.5, "entrances": 0.2, "entrance_top": 96,
   "water": {"level": -200}}
]
```

- `radius`: tunnel radius, 2 to 8 (default `[2, 4]`).
- `chambers`: chamber radius, 0 to 12 (default `[0, 6]`); under 2 leaves
  just the tunnels meeting.
- `links`: 0 to 1 (default 0.3), the chance of each extra tunnel. Every
  chamber reaches every other with `links` at 0; extra tunnels close loops.
- `wander`: 0 to 1 (default 0.5), how far a tunnel bends from straight.
- `entrances`: 0 to 1 (default 0), the chance a top-layer chamber has a
  shaft up to `entrance_top`, which opens wherever it meets the surface.
- `water`: static fill as for routes.

Rows of tunnels run unbroken along x every fourth cube in z, every other
cube is joined toward a row, and every fourth cube in x those joins cross
to the next row; where a row meets a crossing, tunnels join the layers
above and below. Whether two cubes are joined, and where the tunnel bends,
comes from the lower cube alone, and a tunnel never leaves the two cubes it
joins, so a page carves its part from the cubes in its own column and needs
nothing in between. The pieces of up to 1024 columns of cubes are kept
between pages. Aquifers that fill by topology from a spill level, and
outlets tied to the surface's watershed, are not generated yet.

### Rivers (version 2)

`rivers` lists up to 4 river networks. Each reads `height`, the land's
height in cells (a density that does not read y, usually the same one the
terrain compares y with), and runs streams down it to `sea`.

```json
"rivers": [
  {"height": {"type": "sum", "inputs": [30, {"type": "multiply", "inputs": [{"type": "x"}, 0.08]}]},
   "sea": 0, "spacing": 64, "seed": "rivers", "width": [2, 8], "flow": 32,
   "depth": 3, "water": {"depth": 2}, "bed": "sand", "bank": 1, "cut": 24, "wander": 0.5}
]
```

- `spacing`: 16 to 512 (default 64). A node sits somewhere in each square
  cell this many cells across, and a stream starts halfway below every node.
- `width`: narrowest and widest, 1 to 32 cells (default `[2, 8]`). A
  stretch widens with the nodes that drain through it, counted up to 6
  steps upstream, and is widest from `flow` of them (2 to 160, default 32).
- `depth`: 1 to 32 (default 3), how far the bed sits under the height.
- `water`: an optional `depth` (0 to the river's depth) and `block`
  (default `water`) filling the channel above the bed.
- `bed`: an optional block for the two cells under the channel.
- `bank`: 0 to 4 (default 1), how many cells the channel widens for each
  cell above the bed, and `cut`: 1 to 64 (default 24), how high above the
  bed it carves. A ridge taller than that between two nodes leaves a
  tunnel.
- `wander`: 0 to 1 (default 0.5), how far each stretch bends.

Each node drains to whichever of the eight around it it falls to most
steeply, so a stream only runs downhill, never crosses a divide, and ends
at the sea or in a hollow with no lower neighbour (no lake fills it yet).
Streams join where their nodes drain to the same one, and the beds agree
there. Everything a stretch needs comes from nodes a few cells around it,
so any page draws its part alone and full columns carve the same cells.

Like caves, rivers only change cells the terrain made solid: the channel
becomes air or water, so where the land dips below the water line between
two nodes the stream runs dry rather than float. Water there is static fill
for the generator; flowing water is still the fluid ticks' job.

## Density nodes

A density is a number or `{"type": ..., "inputs": [...]}` (or one `input`).
Positive means solid.

| Type | Fields |
| --- | --- |
| `constant`, `x`, `y`, `z` | `value` |
| `base_height` | `name`, `distance` (default true: `y - base`) |
| `noise2d`, `noise3d` | `scale`, `octaves`, `persistence`, `lacunarity`, `seed` |
| `cell2d` | `scale`, `jitter`, `seed`, `returns` (`distance` or `value`) |
| `sum`, `multiply`, `min`, `max` | inputs |
| `abs`, `pow` | `exponent` |
| `clamp` | `min`, `max` |
| `normalize` | `from_min`, `from_max`, `to_min`, `to_max` |
| `curve` | `points` as `[in, out]` pairs |
| `select` | inputs: condition (not 0), then, else |
| `less`, `greater` | two inputs, answers 1 or 0 |
| `mix` | inputs: a, b, t |
| `scale`, `offset` | `scale` / `offset` as a number or `[x, y, z]` |
| `y_override` | `value` |
| `white_noise` | `seed`: a new value from -1 to 1 for every cell |
| `positions_cell` | `positions`, `max_distance`, `flat`, `returns`, `density`, `default` |
| `anchor` | `reversed` |
| `distance` | how far the cell is from 0, 0, 0 |
| `corridor` | `points`, `width`, `fade`, `returns` |
| `warp` | noise fields plus `strength`, moves x and z |

Seeds are text (or numbers) mixed with the world seed. Nodes that don't
depend on y are worked out once per column.

`positions_cell` splits space into cells around the points of a
[positions tree](#positions) and answers for the nearest one within
`max_distance` (up to 4096):

- `returns: "distance"`, `"distance2"` or `"distance2_sub"`: how far that
  point is, how far the second nearest is, or the gap between the two.
- `returns: "cell_value"`: its `density` read once at the point, so the whole
  cell shares one value. Feed it to `climate` to give each cell a biome.
- `returns: "density"`: its `density` read here, with the point as its anchor.

`flat` measures across x and z only, so a cell runs the full height of its
columns. Farther than `max_distance` from every point it answers `default`:
-1 (air) for the last two, `max_distance` for the others.

`anchor` reads its input as if the anchor stood at 0, 0, 0. Without one it
reads the input as it is. `reversed` inside it goes back to world coordinates.
Together they give one shape many places. This puts a floating rock 30 cells
across at every point of the `rocks` tree:

```json
{"type": "positions_cell", "positions": {"type": "import", "name": "rocks"},
 "max_distance": 24, "returns": "density",
 "density": {"type": "sum", "inputs": [
   15, {"type": "scale", "scale": -1, "input": {"type": "anchor", "input": {"type": "distance"}}},
   {"type": "multiply", "inputs": [{"type": "noise3d", "scale": 12, "seed": "rough"}, 3]}]}}
```

`corridor` runs a [corridor](architecture/corridors.md) through its points
and says how it bears on a column. `returns: "weight"` is 1 across `width`
blocks and falls to 0 over `fade` more on each side. `returns: "height"` is
the height it wants there. Mix the two with a biome's terrain and the land
comes to the road, whatever the seed:

```json
{"type": "mix", "inputs": [
  {"type": "import", "name": "hills"},
  {"type": "sum", "inputs": [
    {"type": "corridor", "points": [[0, 34, 0], [40, 26, 30], [80, 30, 60]], "width": 4, "returns": "height"},
    {"type": "multiply", "inputs": [-1, {"type": "y"}]}]},
  {"type": "corridor", "points": [[0, 34, 0], [40, 26, 30], [80, 30, 60]], "width": 4}]}
```

Give a corridor in the scene the same points to lay its road on that land.

## Positions

A positions tree is a field of points. `positions_cell`, prop rules and
structures all take one, and an export can hold one, so an `import` in each
of them agrees on every point. A page finds the same points whatever loaded
before it.

| Type | Fields |
| --- | --- |
| `grid`, `triangular` | `spacing` (1 to 4096), `jitter` (0 to 1 of the spacing), `seed`: points at height 0 |
| `row` | the same, along the X axis alone: for a world seen from the side |
| `list` | `points` as `[x, z]` or `[x, y, z]` |
| `jitter` | `positions`, `magnitude` as a number or `[x, y, z]`, `seed`: moves each point at random |
| `offset` | `positions`, `offset` as `[x, y, z]` |
| `clusters` | `around`, `cluster`, `reach`: lays `cluster` again around every point of `around`, as far as `reach` |
| `field` | `positions`, `density`, `min`, `max`: keeps points where the density is from `min` up to `max` |
| `occurrence` | `positions`, `density`, `seed`: keeps each point with the density as its chance |
| `union` | `positions` as a list of trees |
| `import` | `name` of an export |

Inside `cluster`, `anchor` reads from the point the cluster is laid around,
so a `field` over `{"type": "anchor", "input": {"type": "distance"}}` keeps a
ring.

## Material providers

A provider is a block name (`air` and `empty` are air) or typed:

| Type | Fields |
| --- | --- |
| `constant` | `material` |
| `queue` | `queue`: the first provider that answers |
| `solidity` | `solid`, `empty` |
| `depth` | `layers` of `{thickness, material}` counted down from the surface; `min_space` (open cells above); `from: "ceiling"` counts up |
| `range` | `density`, `ranges` of `{from, to, material}` |
| `horizontal` | `bottom` up to but not including `top`, both counted from `base` (a constant), `material` |
| `weighted` | `seed`, `entries` of `{weight, material}` |

## Props

A prop rule is `{id, positions, prop, on, chance, where}`. `positions` is a
[positions tree](#positions), read for x and z. A prop stands on the column's surface, only where the
surface block is in `on` (any when empty) and `where` (a density) is
positive, and belongs to the biome at its anchor. Props fill air only.
An optional `id`, unique in the graph, seeds the rule by name. A rule
without one is seeded by its place among the others without one, so adding
a named rule anywhere leaves every other prop where it was.

With `"blend": true` a rule thins out through its biome's edge instead of
stopping where the centre biome changes: it can grow wherever its biome has
weight in the anchor's `transition` ring, and grows there as often as that
weight times `chance`. Trees then give way to cacti over the transition
while the ground blocks still change on one line, so a river or a sand
edge stays sharp. Where an overlay holds, its own rules decide as before.
Rules keep their order, so where two blended rules pick the same anchor
the earlier one is written.

| Type | Fields |
| --- | --- |
| `cuboid` | `from`, `to` (relative to the anchor), `material` |
| `sphere` | `radius`, `offset`, `material` |
| `tree` | `trunk`, `leaves`, `height` (`[min, max]`), `radius` |
| `column` | `material`, `height` |
| `prefab` | `file`, or `files` of `{file, weight}` |
| `weighted` | `entries` of `{weight, prop}` |

A `prefab` stands a `.blockworld` file on the surface, bottom centre on the
anchor. `files` picks one at random for each anchor. A cell cleared by hand
in the file is air, and one nobody touched is left alone. Prefabs hold whole
blocks only. Make one with `blockloom-voxel-convert` or any tool that writes
a `.blockworld`. Keep them in `assets/prefabs`, which a hosted web build loads
before the world starts.

A prop reaches at most 16 cells from its anchor, and a graph holds at most
4096 nodes after imports are expanded.

## Cubic pages

`Graph::page` (`graphgen/cubic.rs`) generates one signed 32-cell cube
without the columns above or below it: page -1 covers cells -32 to -1, so
a world has no floor at y 0 and a cave 4000 cells down costs the same as
the surface. The biome plan is read once per column and density only
through the cube plus the reach its `depth` providers need: a floor stack
of thickness T with `min_space` A reads T + A - 1 cells above, a ceiling
stack of thickness T reads T below. A page reading more than 1024 cells
past itself is refused. Away from a v1 world's floor and ceiling a page's
terrain matches `column` cell for cell.

Props in a page stand on every floor (a solid cell under air), not only on
a column's highest one, so an island, the valley under it and a cave each
grow their own; use `on` and `where` to pick floors. A page finds every
anchor whose prop can reach it, so a tree across a page corner comes out
whole whichever page loads first. In a cubic world a prop reaches at most
64 cells above or below its anchor. Worlds and previews use pages; the
canvas doesn't yet.

## Worlds below zero

Graph worlds fill their grid from cubic pages, streamed or whole: grid
section `[x, y, z]` is page `[x, y, z]`, so a whole world, a streamed one
and a preview agree cell for cell. A world's cells run from `min_cell`, a
multiple of 32 on each axis within 16777216 of 0, for `size` cells, so

```json
{"preset": "graph", "worldgen_file": "assets/karst.blockgen", "streamed": true,
 "size": [65536, 6144, 65536], "min_cell": [-32768, -4096, -32768]}
```

runs from 4096 cells under height 0 to 2048 above it and is centred on
x and z 0. Cell coordinates are the graph's own, below zero too, and a
page loads alone, so a cave far down costs what the surface does. The
ground height `ground_height` reads looks at most 2048 cells under the
world's top, so keep the top that close to the ground. Lighting doesn't
use it: see sky light below.

Only graph and empty worlds move `min_cell`; the other presets start at
cell 0. A world's identity includes `min_cell`, so a save made for other
bounds won't load into it. A graph world checks its graph can make pages,
so a prop taller than 64 cells or a depth stack reading past 1024 cells is
refused when the world loads.

Saves are checkpoint version 3: each holds its world's `min_cell`, and
saves from before signed cells don't load. A `.blockworld` header carries
`min` too.

## Sky light

A light field over part of a graph world needs to know whether anything
opaque stands above it, up to the world's top, without generating the
pages between. `graphgen/bounds.rs` works out a range for every density
node over a box of cells: noise stays within its octaves' amplitude, `y`
runs to infinity, a `less` or `greater` whose inputs can't cross is 0 or 1,
a warp widens x and z by its strength, and ends that rounding could move
are pushed one step outward. The ranges are loose but never miss a value
a node can take.

Cells are proven air when no domain's biome can be solid in a box around
them, widened sideways by the farthest prop and down by the tallest one,
and when no material of the lowest domain or its overlays can fill air
there (a sea under its level fills air, so it is not open). Above the
field the light reads cells only where the proof fails, a page at a time,
and asks the proof again after each page of air. Edits count where they
stand. A column whose cells stay unproven for 2048 cells is taken as
shaded, never as open sky nobody has seen.

So a field 300 cells under a floating island is dark without the pages
between them being made, and a field under open sky is lit without any
page above it. A graph whose terrain is bounded in y, such as
`base_height` plus noise, proves open sky from its highest possible land
plus its tallest prop. Other presets still scan down from their own
height bound.

## Above Highlands land

An `infinite` world on Highlands land (`packed_terrain` with a `foothills` or
`ranges` noise layer) keeps its own terrain below y 512. Name a graph in
`worldgen_file` and it fills the world from y 512 to the top, with the seed of
the world being played. Any other `infinite` world refuses the graph and asks
for the `graph` preset.

Nothing in VOXEL knows about sky islands. A project makes them from the nodes
above: a positions tree says where they are, `positions_cell` gives every one
a biome through `climate` and a shape through `anchor`, and biomes, props,
structures and prefabs dress them. Cairnlight's `assets/worlds/sky.blockgen`
is a full example.

Plugins linked into the runtime can ask the grid about the graph:

- `graph_positions(name, lo, hi)`: the points of an exported positions tree,
  to put a landing spot or a route where the graph put its ground.
- `graph_biome_above(x, z)`: the biome of a column's highest ground.
- `generates_air(lo, hi)`: whether nothing is generated in a box.

The distant terrain samples the graph a column at a time. Large open gaps cost
little, because a tile is skipped once its nodes are proven to be air. Give
`positions_cell` the smallest `max_distance` that fits its shape.

## Structures (version 2)

Towers, ruins and dungeons are too big for a prop, so a version 2 graph
lists up to 8 of them under `structures`. Each is a list of pieces, boxes
chests and prefabs, up to 256 cells a side, placed at fixed `points`, at every
point of a [positions tree](#positions) (`positions`) or once per square
region `spacing` cells across (32 to 4096):

```json
"structures": [
  {"name": "tower", "seed": "towers", "spacing": 256, "chance": 0.5,
   "floor": [-40, 120], "rotate": true, "priority": 1,
   "pieces": [
     {"type": "box", "from": [-2, 0, -2], "to": [2, 20, 2], "material": "basalt", "hollow": true},
     {"type": "box", "from": [0, 1, -2], "to": [0, 2, -2], "material": "air"},
     {"type": "chest", "at": [0, 1, 0], "material": "wood"}]}
]
```

A `{"type": "prefab", "file": "assets/prefabs/hut.blockworld", "at": [0, 1, 0]}`
piece stamps a `.blockworld`, bottom centre on `at`, and turns with the plan.
It takes `files` with weights the way the prop does.

A structure placed by `positions` stands at each point's own height.
Otherwise `y` puts its anchor anywhere in a range; `floor` puts it one
above the highest floor (a solid cell under air) in that range of the
anchor's column, searching at most 512 cells, and places nothing where
there is none. `rotate` turns each plan a random number of quarter turns.
Pieces write in order, so a later box (here the door of air) cuts an
earlier one. With `replace` false a structure only fills air, so a ruin
can sit in a hillside without carving it out.

Every plan comes from the world seed and its own region alone, so a page
finds each plan whose box meets it and stamps its part without making any
page around it: a dungeon across 18 pages comes out whole whichever page
loads first. Where two plans overlap, each cell goes to the higher
`priority`, then the structure listed first, then the anchor with the
lower x, y and z in that order, never to whichever page or worker came
first. Props don't grow into a structure's cells.

Each chest is reported on its page with its owner: the plan and the
chest's place in that plan's list. Two pages that both see a chest name the
same owner, so inventories and loot can key off it later. The sky light
proof counts a structure as possibly anywhere in its range (a `floor`
range counts whole), so open sky stops at the highest cell a structure
could reach. Structures come out in cubic pages only, so the v1 `column`
path and old-style previews don't show them.

### Selection stamps

Use a [selection stamp](voxel-stamps.md) in a structure to give a handmade
gate the same pivot, opening and facing in generated and player-built
terrain. For a single choice use `"file": "assets/stamps/gate.blockstamp"`.
To vary it by plan, put the choices together in one piece.

```json
{
  "type": "prefab",
  "at": [0, 0, 0],
  "turns": 1,
  "files": [
    {"id": "arch", "file": "assets/stamps/gate.blockstamp", "weight": 3},
    {"id": "lit", "file": "assets/stamps/lit.blockstamp", "weight": 1}
  ]
}
```

`at` places the saved pivot relative to the anchor. `turns` is 0 through
3 positive quarter turns about Y. One turns (x, z) into (z, -x). The
structure's optional random turn composes with that rotation. VOXEL
checks every possible named facing up front. A stamp's declared size
sets its bounds, even along an empty edge. A placed cell claims its
state, a clear claims air and an omitted cell stays available to another
piece. Higher priority plans write first. `replace: false` protects
occupied terrain even from a clear. Props can use a stamp with no clears.
Express a shape as a block state before generating it. Per-cell shape
overrides belong to manual edits.

Each stamp choice uses its path as its key unless you supply an `id` of
1 to 64 ASCII letters, digits, underscores, dots or hyphens. Keep that
ID when moving the file. Choices sort by key, so reordering this list
keeps the same placements. A weight defaults to one. Use positive
integers with a total up to 4,294,967,295. Give each entry a distinct
key and keep `.blockworld` choices in separate lists. Their existing
order and bottom-centre pivot still apply.

Keep within 64 stamp files, 64 keys and 1 MiB of stamp text per graph,
including the copies needed for distinct keys. The compiler estimates
stamp work on a 32-cell cube before generating terrain. It allows up to
4,096 candidates and 262,144 cell visits. The estimate counts list
entries before filtering and includes the extra search area for turns,
jitter and clusters. For props it allows for multiple floors. Reduce
the number of points, the reach or the size of the stamp if it is over
budget.

## Preview and identity

Every compiled graph has a generator id: a stable hash of the evaluator
version, the graph's JSON with key order and whitespace ignored, the seed
and the block each name resolved to. Moving a node's text around changes
nothing; changing a number, the seed or the block palette changes the id,
and undo returns the old one.
Parameters are read in before the id is taken, so turning a number into a
parameter with the same value keeps the id, and a parameter's unit, range
and help never change it.
Members that change no cell stay out of the id too: a note, an unknown
field, a value equal to its default, an export nobody imports. VOXEL finds
them by compiling the graph once without each member and comparing, up to
1024 trial compiles per graph (past that, the rest count). Array order and
seed spelling still count outside the normalized stamp choices. For example,
`"seed": 1` and `"seed": 1.0` fold differently.

### Choose what to preview

In the desktop World generation panel, choose a file under **Preview**.
Leave File empty for the world's saved graph. Run samples that file even
if **Graph** has unsaved edits. Pasting nonempty Text overrides File.
Clear Text to go back to the saved file. A graph opened from pasted text
is read-only because it has no verified save target.

To try an edit, open a saved file under **Graph**, choose a card, change
its fields and click **Set values**. Choose **Preview this draft** on the
board. It uses the Preview settings without changing File or Text. Look
under Preview for the new picture and its caption. The caption records
the run number, source, actual bounds, seed and generator. The last
picture can still describe earlier settings. Running Preview again clears
it, including when the requested asset is missing.

Save or discard edits before opening another graph. Undo belongs to the
file you opened. If another editor changes or moves that file, Save draft
leaves the file alone and keeps your draft. Record the changes you need,
discard the draft and open the current file to reapply them.

`sample_box` and `sample_map` build preview boxes, vertical slices and
overhead maps from the same cubic pages, so they agree with generation
cell for cell.

The `preview_worldgen` command (module op `worldgen.preview`) is how the
editor asks for a picture. It takes an unsaved draft as `text`, or a
`.blockgen` file, or else the world's own `worldgen_file`, and answers with
the draft's generator id, the caller's `token`, and either a `map` (the
height and top block of every column in `x0..x1` by `z0..z1`) or a `slice`
(the cells of `x0..x1` by `y0..y1` at `z`, rows top down), plus a color and
name for every block it shows. It samples a fresh grid with the world's
own bounds, so it works below zero, and never touches the live world or its
saves. The answer identifies the actual source in `source.kind` (`file`
with a resolved `source.file`, or `text`). The inclusive `bounds` label
describes the clipped region. Editor run numbers are independent of the
plugin's caller-supplied token. Cell pictures ask for nearest sampling
when enlarged. An answer holds at most 65,536 columns or cells. The test
`plugins/voxel/tests/edit_terrain.rs` checks that a draft with taller
meadow hills previews exactly what Play then builds, that the dunes stay
put, that undo and a layout-only reformat give back the old generator id,
and that a world reaching below zero previews, digs and saves its cells.

Each answer also carries a `picture` that the editor's World generation
panel draws under its Preview button: the map lit from the west, so a
column above its western neighbour shows brighter, and the slice in block
colors with empty cells dark. In the editor no game is running, so the
preview builds its bounds, seed and blocks from the project's world
resource, which `plugin_call` passes as `$project`.
The Preview seed box takes another whole number to preview with. It
changes only that preview, never the world or its saves; left empty, the
preview uses the world's seed.

Saves and LAN guests are pinned to the graph by its generator id. A
checkpoint records the id as `worldgen`, and a world whose graph has another
id (the `.blockgen` text, its seed or the blocks it names changed) refuses
it rather than laying old edits over different land. A LAN host sends the id
in its identity, and a guest with another graph refuses the host's
sections. Worlds without a graph record no id.

For stamps a v11 checkpoint also keeps all choices used by the recipe,
including variants in unvisited regions. Loading combines those copies
with the current graph and block set, checks the generator ID, then
restores the player's edits over that base. New worlds use the edited
files. Keep the referenced files valid and available. A missing key or
an incompatible graph, seed or block mapping refuses the load and
preserves the save. LAN peers still need matching generators.

Above Highlands land, a graph without stamps can change between saves
because that format stores only edits. A graph with stamps is pinned.

### Inspect a placement

The returned `generation` report counts generated pages, terrain samples
and density nodes. `stamp_budget` gives the estimate and limits for stamp
work. Open `plans` to see each rule's priority, anchor, inclusive bounds,
orientation, placed blocks, clears and blocked attempts in the sampled
region. Identify a plan by rule, anchor and ID together. Two rules can
use the same seed at the same anchor. Each source lists its key, file,
hash, pivot, final turns and local bounds. A blocked clear means another
claim or protected terrain kept the opening from being cut.

The report draws from the generated pages. Repeat visits count as work
but only the first visit contributes claims. It keeps up to 32 plans,
64 source entries and 4,096 distinct pages for claim tracking.
`truncated` marks a partial report. Request a tighter slice to inspect
the rest. GPUI shows the first matching prefab and its plan counts.

### Start from an example

[World from a reference](voxel-references.md) turns a graph's numbers
until its land is like a built place, a height picture, a map or a drawing,
and checks rules such as a walkable route on seeds it wasn't fitted on.

## Cards and one-value edits

The node editor reads a draft through `outline_worldgen` (op
`worldgen.outline`). Every object in the file is a card named by its JSON
pointer, such as `/biomes/0/terrain`, with its `type`, a `family` (density,
material, prop, positions, or a part like biome, rule or layer), its
`fields` (each value's name, pointer and value) and its `inputs` (the cards
wired into it, by port). A bare number where a density goes, like the `6`
in `"inputs": [{"type": "import", "name": "hills"}, 6]`, is a constant card
marked `literal`. Each export is a card labeled with its name, and every
import of it is wired from that card, or names the export it misses. The
root card is `""`. Cards come children first. A draft that can't generate
still outlines: the answer's `problem` says why and `generator` is null;
otherwise `generator` is the id a preview and Play would use, with what
the graph costs: `density_nodes` after imports are copied in, against
`max_nodes` (4096); `exports`, each with its `imports` and the `nodes` its
copies add (every import is its own copy, nested imports included); and
`ignored`, the pointers of members that change no cell. When copies pass
the cap, the refusal names the export being copied.

The outline also answers `checks`: each problem the node catalog finds, as
`{code, severity, path, message, fix}`. Codes are `unknown_node`, `arity`,
`missing_input` (an input, parameter, constant or export that isn't
there), `type_mismatch`, `limit_exceeded`, `unknown_block` and
`unknown_field`. Errors are what parsing refuses; warnings (a value that is
clamped, a field that changes no cell, a switch or choice the parser reads
loosely) still generate. Fields named `note` or starting with `x_` are
never flagged.

`worldgen_catalog` (op `worldgen.catalog`) lists that catalog: every density
node, material provider and part (layer, range, entry) with an id like
`voxel:noise2d`, its ports (`family`, and `arity` one, optional, a count,
or `variadic_ordered`) and its params (`type`, `default`, `min`, `max`,
`open_min`, and `strict` when out of range is refused rather than clamped).
Tests hold the catalog to the parser: it lists exactly the node names
graphgen matches, each node parses with its defaults, and each strict
bound parses at the edge and is refused past it.

Graph jobs in the plugin host key their node cache by the plugin and its
module hash as well as the node's name, version, params, inputs, tile and
seed, so two plugins with a same-named node, or a reloaded module, never
read each other's results.

`set_worldgen_value` (op `worldgen.set`) takes a pointer to one number, word
or switch and a new value (`64`, `true` or `"64"` as JSON; a bare word is a
word) and answers the new text with its outline. Only that value's bytes
change, so spacing, key order, unknown fields and a seed spelled `1.0` stay
as written, and setting the value already there returns the file byte for
byte. It refuses a pointer to a card or to nothing, and a file that names a
key twice.

In the editor, the World generation panel's Graph button draws the outline
as a node board: each card one column left of what it feeds, exports left
of their imports, a missing export named on the import's row, and what
stops the draft from generating above the board.

Selecting a card lists its values in boxes, one per number, word or switch
(a list opens into one box per item). Set values sends each changed box
through `set_worldgen_value` in turn, so the board redraws from the edited
text and keeps it as an unsaved draft. Undo steps back through the drafts,
Discard draft returns to the saved file, and Save draft writes the draft
over the `.blockgen` file. Preview uses the unsaved draft while there is
one, so the map and slice show the edit before it is saved.

The board lists the graph's parameters above the selected card, as boxes
named with their units, and Set parameters sets the ones that changed. Next
to each number on the selected card, Expose (`expose_worldgen_value`) turns
it into a parameter named after the card and field, such as `hills_scale`,
with that number as its value: the number becomes a reference, the entry
goes after the last parameter written, and the cells stay the same.

## Compared with Hytale's Worldgen V2

The structure follows V2: a noise-range world structure, biomes as terrain
density plus material provider plus props, `Exported`/`Imported` densities,
`BaseHeight` with named constants, `SpaceAndDepth` layering, `Queue` and
`Solidity` providers, and props placed by position providers on a floor
pattern. Named surface domains stack terrain at one x and z the way study 063
describes.

These follow the V2 node of the same job:

| Here | Worldgen V2 |
| --- | --- |
| `positions_cell` and its `returns` | `PositionsCellNoise` and its return types |
| `anchor`, `distance`, `white_noise` | `Anchor`, `Distance`, `WhiteNoise` |
| `grid`, `triangular` positions | `SquareGrid2d`, `TriangularGrid2d` |
| `list`, `jitter`, `offset`, `clusters` positions | `List`, `Jitter3d`, `Offset`, `Clusters` |
| `field`, `occurrence`, `union`, `import` positions | `FieldFunction`, `Occurrence`, `Union`, `Imported` |
| `prefab` props | `Prefab` |

Not here yet: environments, tints other than `foliage`, framework positions,
scanners and patterns beyond the floor, saving a selection as a prefab from
the editor, and caves made from carving densities.
