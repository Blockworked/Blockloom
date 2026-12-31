# Captures

Photos, depth maps and scans of a place, worked out into ordinary actors that
their author can correct. Study 522 is where the decisions come from. How to use
it is in [Captures](../captures.md).

Four things are never mixed up:

- what was **seen**, and how well
- what was **worked out** from that
- what its **author** said
- what is in the **scene**, which is ordinary data that knows nothing of photos

## The crate

`blockloom-capture` has no Bevy, no files and no project in it. Only the editor
links it, so no player or export can hold any of it.

- `spec.rs`: the `.blockcapture` document. By whose leave, raw files by name and
  SHA-256, lenses, poses, marks, rulers, what its author decided per piece, and
  what they added.
- `camera.rs`: lenses with their bends, poses, and the frame that puts a capture
  in the world. A camera looks along +Z with X right and Y down. The world is
  right-handed, Y up, in metres.
- `calibrate.rs`: marks from two shots or more, rulers and which way is up.
  Answers a `Claim` for the size and for up, each with a `Standing` and why.
- `read.rs`: COLMAP text, `transforms.json`, PLY, OBJ and splats.
- `stereo.rs`: depth from posed photos, by sweeping planes through a box. Two
  other photos have to agree, and a plain surface gets none.
- `volume.rs`, `surface.rs`: every depth put together in a sparse grid that
  keeps what was seen solid, what was looked through and what nobody saw apart.
- `pieces.rs`, `slab.rs`, `land.rs`, `simplify.rs`, `model.rs`: told apart into
  slabs with openings, boxes, posts, things as they were seen, and ground with a
  known mask.
- `work.rs`: all of the above in order. `work` goes by the shots alone, `finish`
  lays its author's decisions over that, so a decision costs no new sweep.
- `bake.rs`: textures, from the photos that see a spot best and with what is in
  front of it left out.
- `check.rs`, `score.rs`: whether it holds up. See below.
- `splat.rs`: draws and judges splats.
- `show.rs`, `draw.rs`: the panel's pictures.
- `fixture.rs`, behind a feature: made-up places whose truth is known, and
  photos of them. Tests and the two samples use it.

`work` gives the same answer for the same input on any number of cores.

## What is claimed

There is no single score for how sure it is. A `Standing` goes with each claim:
`Seen`, `Thin`, `Conflicted`, `Unseen` or `Authored`. These rules follow:

- Photos alone give no size. Without rulers that agree, or its author's word for
  the files, nothing is worked out.
- Behind a surface is unseen, not solid. Only what a shot looked through is
  known to be empty.
- An opening counts when shots looked through it, and it reaches the floor only
  when the floor was seen on both sides.
- A gap that is filled says `Authored`, in its area as in the picture.
- Colliders are made from the pieces' shapes and are never the picture's own
  mesh taken on trust. `check` holds them against the shots: solid where a shot
  looked through is `air`, seen with nothing to stop a body is `bare`.
- Splats are how a place looks and nothing else. They are only shown when they
  match photos that were kept out better than one plain color does, no piece or
  collider is made from them, and no game carries them.

Shots marked `held` take no part in anything that is made, textures included.
`score` compares them with the result: how much of what they saw is there, how
far off, what is solid where they saw nothing, and how close the colors are next
to one plain color.

## Where the raw files are

`references/captures/<name>/`, beside the document. Builds never look in
`references/`, and three more things hold:

- `core::captured::may_leave` refuses a build whose scenes have a piece of a
  capture that isn't marked as shareable. Adopting copies the mark into the
  capture's document only, so a build reads that. A capture whose document is
  gone counts as not shareable.
- `strip` takes the `Captured` receipt out of every packed project, and `spare`
  leaves textures nobody uses out of the assets.
- `leaks` looks through what a build wrote for any raw file of a capture, by
  content, and fails the build if one is there.

A document can only name files that `add-capture-files` copied in, and a raw file
that isn't what its hash says is refused.

## Adopting

`core::captured::settle` holds what the capture has now against the scene. The
actor that pieces hang off carries a `Captured` receipt: per piece, the actor it
became and a hash of each component as it was adopted.

- A component that still has that hash is brought up to date.
- One that doesn't was changed by somebody, and stays.
- An actor that is gone was deleted by somebody, and stays out.
- A piece no shot shows this time stays.
- A piece its author left out goes, unless somebody changed its actor.

A plan is bound to the capture's revision, and adopting is turned down if the
capture or the scene moved on. It is one undo step.

A piece keeps its id between runs by where it is and which way it faces
(`Known`). If two could be it, `finish` doesn't guess: the panel asks, and
nothing is adopted until its author answers.

Files are named by what is in them, under `assets/captured/<name>/`, so painting
on one never gets lost and undo never finds one missing. What nobody uses is
deleted when the project opens, if it is still what the capture wrote.

## In the editor

`blockloom-app/src/commands/captures.rs` and its folder. The slow part runs on a
copy without the project locked, and what it came to is held until something it
hangs on changes. `make.rs` turns pieces into actors: a GLB and a JPEG, a
Material that names the JPEG, Box, ConvexHull or TriangleMesh colliders, a
Rigidbody for what is loose, and a Terrain with up to three painted looks for
open land.

A model wears its actor's Material when that names a color texture (see
[Rendering](rendering.md)), so a captured surface is changed like any other.

`capture-land-reference` writes the ground that was seen as a `.blockref`, with
nothing where nobody saw it. Working out rules from it is
[worldgen](worldgen.md)'s `fit`, not another copy of it.

`try-capture` starts the runtime with `--try-walk`, which loads the scene
without a window and walks a body through each opening
(`blockloom-runtime/src/walkthrough.rs`). The body is the scene's own player, or
a stock one, and `Engine::cooks` lets a trial make collision shapes that no
editor has made yet.

The Captures panel is `blockloom-gpui/src/captures.rs`. `form.rs` holds every
field and the changes they make, without drawing. `stage.rs` is the picture and
what a click in it does.

## Not here yet

- Working out where photos were taken from. Poses come from a list.
- Taking the light of the day out of textures.
- Rounded shapes other than posts, and rooms whose walls curve.
- Joining captures of the same place. They can hang off two actors.
- Training splats.

## The samples

Both are made as anybody would make one, when the project is created
(`commands/captures/samples.rs`): photos of a made-up place are drawn, brought
in, measured with rulers, worked out, named and adopted. The scripts, lamps,
stakes and the machine round them are in
`blockloom-core/src/physics/sample/captured.rs`.

- **Captured workshop**: photos and depth maps. The crate that was captured
  holds down a plate, which opens a shutter in the captured doorway.
- **Captured outcrop**: a near round with depth maps and a far one with photos
  alone, of ground, boulders and a ledge that hangs over. What nobody saw of the
  ground is filled by its author's word.
