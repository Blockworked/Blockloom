# Growing a scene

A World generator grows land from a graph into an ordinary scene. It is for
any project, 3D or 2D. (VOXEL's cube worlds use the same graphs through the
plugin.)

1. Add a **World generator** to an actor. On an actor with a Terrain it grows
   that Terrain, on one with a Tilemap it paints that map.
2. Open **World generation**. Start a new graph there or pick a `.blockgen`
   file. The panel edits it as nodes and shows the land before anything in the
   scene changes.
3. Press **Grow** on the component. **New seed** grows other land by the same
   rules.

It is all one undo step, and what grew is saved with the scene. The same seed
always grows the same world.

## Forms

| Form | What grows |
| --- | --- |
| Terrain | One height a spot, painted layers, plants, buildings, rivers and roads. The best choice for open country. |
| 3D mesh | Ground with caves, overhangs, arches and floating islands, solid all round. |
| Tiles, from the side | A Tilemap cut through the land, for a platformer. |
| Tiles, from above | A Tilemap of what covers the land, for a top-down game. |

A graph names materials: `grass`, `rock`. On a Terrain these are its layers,
on a 3D mesh its **Surfaces**, on a map its tile sets. Names the scene doesn't
have yet are added with a first look that you can change.

An object such as `Pine` is a scatter layer of that name. One that names a
`.blockprefab` places that prefab. Structures place prefabs on levelled
ground. `routes` lays a road or a path between places:

```json
"routes": [{"id": "road", "kind": "Road", "through": [[-104, 84], [102, -88]], "steep": 0.14}]
```

The road finds its own way round each seed's hills, never steeper than
`steep`, bridges water where going round costs more, and is an ordinary
Corridor afterwards.

## Keeping your own work

Edit what grew like anything else.

- Something you moved, changed, deleted or hung something of your own on stays
  that way when you grow again. A change to a prefab's own file is not one of
  these: every copy follows it, and still makes way for new land.
- **Keep brush strokes** lays your sculpting and painting over the new land.
- A **Kept land** area holds its ground and what stands on it.
- A Corridor you drew yourself stays, and the new land comes to it.

## A new world every run

Turn on **New every run** and the game grows its own world when it
starts, in place of the one saved in the scene. Name a shared variable under
**Seed variable** to choose which. A number in it is that seed. 0 draws a new
one and writes it there, so saving that variable lets a player come back.
Players in a multiplayer game share the saved world instead.

## From a reference

Show it the land you want and it turns a graph's numbers until the graph makes
land like it. In the World generation panel, **Add an example** reads part of
this scene, a height picture, a coloured map or a drawing, and **Match
examples** makes an ordinary graph from them. It runs on your computer, needs
no service, and a finished game holds nothing of it. The steps, the rules it
can keep and how to read its answer are the same as for
[cube worlds](voxel-references.md), with metres for blocks and layers for
block names.

Read the answer before you keep the graph. It says how far off the match is on
seeds it wasn't fitted on, which numbers the example can't settle, and what
was taken for granted.

The **Sketched valley** sample was made this way. Its pictures are under
`references`, and `assets/worlds/country.blockgen` is the graph it started
from.
