# Streamed detail

Dense models that are only ever partly in memory. Studies 480 and 450 are where
the decisions come from. How to use it is in [Streamed detail](../detail.md).

A model is the same model whichever way it is drawn. Collision, picking, saves
and blocks read the actor and its collider, never the pieces.

## The crate

`blockloom-geometry` has no Bevy, no files and no clock. Its `bake`
feature is only for the editor, so a player can't bake.

- `lattice.rs`: one grid a pack, a power of two fine. Every position is a whole
  number of steps, so an edge two clusters share has the same bits on both
  sides, and errors are measured on what is drawn and not on what was meant.
- `bake.rs`: sections by place, clusters grown from neighbours, groups of eight.
  Each group is simplified with the places it shares with others held still,
  then split into clusters again. A section's bake depends on nothing outside
  it, so a bake after an edit keeps every section whose faces didn't change, and
  the file is the same to the byte as one baked from nothing.
- `simplify.rs`: edge collapses by quadrics that count position, normals and
  textures, onto places that exist. Corners keep to their side of a seam until a
  group won't get simpler that way; then they may take the nearest corner across
  it, which is how models with a normal per face get a coarse level at all. A
  face may not turn far from its shading, which still is the source's, so ground
  never folds over however many levels are on top. Where a face ends along
  another's side the gap closes.
- `measure.rs`: how far apart two surfaces are at most, both ways, and whether
  their faces cross. `error` is the sum on the way up, so it only grows.
- `cut.rs`: groups form a graph. A cut is a set of open groups closed upwards,
  and any such set covers the surface once.
- `pack.rs`: the file. A head with the graph, bounds and materials, then one page
  a group, each with its own digest. Page nought is the coarsest level.
- `budget.rs`: the `Keeper`. See below.
- `gltf.rs`: reads a model, and refuses what can't stream with a way out.

The coarsest level is off by a fiftieth of the model's size at most, unless that
takes more than 12288 triangles: then it goes on until it has no more than those.
Going on for the others saved no memory worth having and lost whole stones of a
wall. A model that stays heavy at its coarsest says so in
the panel, and so does one with faces thinner than the grid.

## Memory

`Keeper` decides what is read, sent, shown and let go, and counts every byte of
it: reading, unpacked, copies on their way, room for what is arriving, ready, and
what was let go but may still be drawn. Nothing is asked for until its bytes are
set aside, and they are given back when the graphics card says that it is done
with the frame that last used them.

Each frame it picks groups by how many pixels their error shows, most first, for
as long as they fit. Groups out of the picture count for a quarter of that and
come last, or for half and sooner when their shadow can fall into it. A group opens when its whole page is ready and closes at once, since
the coarse side it goes back to is still loaded. Detail that is on show stays
until its error is down to 0.6 of the limit, so that nothing flickers.

While a new bake gets ready behind the one on show, the two have half the room
each. It takes over once all that it was given is there, or after 600 frames.

What every open pack needs at least, `Need`, is its tables, its coarsest level
and the biggest page on its way. A pack that would go over is turned away, and
when the limits are lowered under it the newest packs go until the rest fit.

Pages are named by what is in them. Two models, or two bakes of one model, share
the pages that are the same.

The limit holds on the card as well. `patches/bevy-render/mesh-pools.patch` puts
these meshes in slabs of one size and makes no more of them than the limit
allows. A page with no place side by side is refused, which is rare as long as a
twentieth is free, so pages nobody wants go before that. After one the rest of
them go, and if there were none the plan asks for a little less, until pages
leave.

## In a project

`blockloom-core/src/dense.rs`. What an author asks for (`DenseSpec`) is with the
file's id in `assets.index`. Bakes are in `.blockloom/geometry/`, with
`shelf.json` naming which pack is for which model and every file it was made
from, by SHA-256. A pack file is never written twice, so a game that has the old
one open goes on reading it.

`find` says whether a pack matches the source, settings and strokes, or why not.
Studio shows the last bake until the next is ready. An exported game has no
index, so the shelf is all there is. A build leaves a model's file out when its
pack does for it. Where the models of one scene don't fit the limits together,
their files go along, since the game will draw some of them whole as Studio does.

`commands/dense.rs` bakes, one model at a time, away from the window. It reads
each source file once and bakes those bytes. What it made is opened the way a
game will before the shelf names it, and dropped if the author changed their mind
meanwhile.

## In a game

`blockloom-runtime/src/dense/`. `mod.rs` attaches a model, asks the keeper and
carries out what it says: a piece is an entity with an ordinary mesh and
material, so shadows, fog, prepasses and materials need nothing of their own.
`load.rs` reads and checks pages on threads. `gpu.rs` tells what the renderer
placed and what the card is done with. `show.rs` answers the Detail panel.

- All cameras that draw the scene count. One set of pieces serves them all.
- Occlusion culling is off while any model streams. A piece that just came has no
  depth of the last frame to be tested against, and was hidden for one frame.
- If the card is lost, everything is asked for again.

What can't stream says why on its actor (`NotStreamed`) and draws whole. A pack
that was turned away or is damaged isn't tried again until its file or the limits
change.

## Strokes

An edit is a `Stroke`: a place, a radius and a push in the model's own units. It
moves positions by a function of place alone, before the grid, so seams move as
one. `physics/cook/lookup.rs` applies the same strokes to what the model collides
with, and the strokes are part of the cooked mesh's key. They are the ones in the
pack on show, so what is drawn and what collides change together. `companions` names other
files with the same origin that follow.

Voxel worlds, terrain, water, cloth and bones change all over every frame or
have levels of their own. They don't go through this.

## Trials

Without a window, on any computer:

```bash
blockloom-runtime --try-detail card
blockloom-runtime --try-detail <project or game folder> track.json out [streamed|stock|lods|meshlets]
blockloom-runtime --try-detail compare out-stock out-streamed out-apart
```

It plays the game along the track and writes `frames.jsonl`, `summary.json` and
pictures. `stock` loads models whole the way Bevy does, `lods` draws one of five
whole versions of each. `meshlets` is the engine's own experimental renderer and
only in a player built with `--features meshlet-trial`; `card` says whether the
graphics card has what it needs. Frames note where every actor was, so that two
ways can be checked to have played the same game. A track:

```json
{"size": [1920, 1080], "fps": 30, "film": 1, "gpuMb": 48, "cpuMb": 32,
 "steps": [
  {"name": "wall", "at": [9, 20, -9], "look": [9.5, 20, -11], "picture": true},
  {"name": "overlook", "seconds": 3, "at": [40, 33, 40], "look": [0, 12, -2], "picture": true},
  {"name": "back", "at": [9, 20, -9], "look": [9.5, 20, -11], "sudden": true, "picture": true}]}
```

A step with no `seconds` jumps. `picture` waits until nothing more is coming,
`sudden` keeps the first frame after a jump. `slowReads` adds milliseconds to
every read, `brokenPages` damages one page in so many, `cover` draws models white
on black to look for holes, `still` leaves out everything that moves, `wait` keeps
every picture after so many frames instead, so that moving things are in the same
place every way, and `bake` puts another bake in the project midway.
The run fails its audit if the books are ever over a limit or don't add up.

## Not here yet

- Choosing detail on the graphics card. Here it takes under a millisecond on the
  processor for three million triangles, so there is little to gain yet. The
  engine's experimental meshlets hold a whole model in memory and need 64-bit
  atomics on textures, so they are no way to stream; the trial above is for
  finding out what they gain on a given card.
- Reading pieces of a pack on the web and on Android. The files there are held
  whole, compressed as they are, and only the graphics memory is limited. The
  panel says how much that is.
- Streaming textures. A model's pictures load whole.
