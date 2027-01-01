# Streamed detail

A model with millions of triangles can load only the detail you can see. Turn
streaming on for it and Blockloom bakes the model into small pieces at many
levels. While the game runs it loads the pieces the picture needs, and never
holds more than the memory you set aside.

New project > **Weathered coast** has five models that stream. Walk up to a wall
or jump to the overlook with 1 to 4.

## Turn it on

1. Import a `.glb` or `.gltf` model and use it in a 3D scene.
2. Open the **Detail** panel and pick the model.
3. Press **Stream detail**. Studio bakes it in the background, and the scene
   view changes over by itself when the bake is ready.

The model file stays as it is. Save over it, or press Reimport, and it is baked
again. Until that is done the scene shows the last bake. **Stop streaming** goes
back to the ordinary way and keeps your edits for later.

| Setting | What it does |
| --- | --- |
| Triangles a cluster | Smaller pieces fit the picture better, and cost more draws |
| Keep shading | How much bumps and hard edges count when triangles are dropped |
| Keep textures | How much it counts that a texture would slide |
| Keep thin parts | Refuses a simpler piece whose faces would pass through each other |

## What can't stream

These draw the ordinary way, whole, and the panel says why and what would
change it:

- models with bones, morph targets or animations
- materials that are see-through, cut out by a texture, or let light through
- points and lines
- files with compressed triangles, and files that are damaged

If only some parts of a model are like that, those parts are drawn whole and the
rest streams.

## How much it may take

**Limits** in the Detail panel are for the whole project:

| Limit | At first |
| --- | --- |
| Graphics memory | 256 MiB. Counts what is on its way in and out as well |
| Loading memory | 96 MiB. What is being read and unpacked, and the tables of what there is |
| Sent per frame | 4 MiB. Less is smoother, more is sooner sharp |
| Error | 1 pixel. How far a surface may be from the real one on the screen |

With too little memory the picture gets coarser, farthest and smallest first. It
never gets holes: the coarsest level of every model is always loaded. If even
those don't fit, the model draws whole and the panel names the amount it needs.

## Why is this coarse?

Open the **Detail** panel and point the camera at it. **In the middle of the
picture** says which level is on show, how many pixels it can be off by, and why
it isn't finer: it is fine enough, there is no room, it is on its way, or its
page can't be read.

**Show in the scene** colours every piece by level, by error or by that reason.
**Hold still** stops choosing, so that you can walk round and look at what was
loaded for where you stood.

## Edit it

Point the camera at a place on the model, pick a size and press **Push out** or
**Push in**. Only the pieces near it are baked again. What collides with the
model changes with it, also when that is another, simpler file: name such files
as companions.

```
set-dense path=assets/cliff.glb on=true companions=["assets/cliff simple.glb"]
edit-dense path=assets/cliff.glb at=[2,8,-5] radius=3 push=[0,0,-1.5]
undo-dense-edit path=assets/cliff.glb
```

## What it doesn't change

Collisions, picking, blocks, saves and multiplayer go by the actor. None of them
can tell how much detail is loaded. Give a dense model a simple mesh to collide
with, as the sample does: a collider made of a million triangles is slow to cook.

A model that moves keeps streaming. Each actor picks its own detail, and actors
with the same model share what is loaded.

## In an exported game

A build bakes whatever is out of date and takes the packs along. The model file
itself stays home unless something else in the game reads it.

## Compare it

The player can film a scene streamed, whole, and with ordinary levels of detail,
along the same camera track, and measure how far apart the pictures are. See
[Trials](architecture/detail.md#trials).
