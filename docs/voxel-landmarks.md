# Landmarks on Highlands land

VOXEL's Highlands terrain is generated from the seed alone. `landmarks` on the
voxel `world` resource fixes places on it, so a game can build a starting area
that is the same on every seed. Highlands terrain needs `packed_terrain`, the
`infinite` preset and a first noise layer named `foothills` (or `ranges`, an
earlier style). Without landmarks no place is special, except that the sea
stays away from the middle of the map.

Each landmark is one line of text, up to 64 in a world. Positions are blocks
east and south of the middle of the map, which is cell 8208, 8208, up to 8000
either way. Heights are cells, and the water level is 40.

| Line | What it does |
| --- | --- |
| `pad <x> <z> height <y> radius <r>` | Levels the ground to `height` (12 to 122) and eases it back over the next 22 blocks. |
| `path <x> <z> <x> <z> ... height <y>` | Evens the ground along a line of two or more points. Pads on the way keep their own height. |
| `... climb <dx> <dz> <from> <to> <rise>` | Ends a `path` line. The path rises by `rise` per block between two distances from the middle, measured along the direction. |
| `river <x> <z> <half width> ... join <x> <z>` | Runs a river through two or more points, then into the generated river nearest to `join`. |
| `spring <x> <z> <half width> bend <x> <z> <half width> lift <blocks>` | Starts the river before it in a pool at least `lift` blocks above the water level, which falls into the river's first point. Each seed moves the pool a little and adds up to 16 blocks. |
| `crossing <x> <z>` | Keeps the banks near a point from wandering, so a bridge fits. |
| `clear <what> <x> <z> <x> <z>` | Keeps generated `rivers`, `peaks`, `caves` or `trees` out of a box. |
| `mountains <x> <z> <inner> <outer>` | Inside the inner radius only `ridge` lines raise mountains. The generated ones return by the outer radius. |
| `ridge x <a> z <b> at <c> width <w> height <h>` | Raises mountains along the line `a * x + b * z = c`. `height` is 0 to 1. `wave <blocks>` bends the line, and `start <dx> <dz> <from> <to>` lets it rise along a direction. |

Pads and paths stop at water, so a path that meets a river leaves the channel
open for a bridge. A river usually wants a `clear rivers` box around it, or
generated rivers may cross it.

```
pad 0 0 height 46 radius 16
pad 90 -70 height 54 radius 12
path 0 0 90 -70 height 48
river -60 -200 4 40 -30 9 -20 120 9 join -20 200
crossing 40 -30
clear rivers -150 -200 150 150
clear trees -20 -20 20 20
```

Checkpoints hold only what players changed, so a saved world moves with its
landmarks: change them for new worlds, not for a game people have saves in.

## Terrain from another plugin

An engine plugin can bring its own generator for packed worlds.
`blockloom_voxel::worldgen::register_terrain` takes a `Terrain`: a name, a
function for the ground height of a column and one that fills it. Register it
from the module's `link`. A world uses it when its first noise layer has that
name, or after `Worldgen::set_terrain`. Landmarks reach it through
`Worldgen::landmarks`, but it applies them only if it chooses to.
