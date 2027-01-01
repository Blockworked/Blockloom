# Texture sets

How a folder of maps becomes a `.blockmaterial`, and how it is drawn.
[The guide](../texture-sets.md) is for the people who use it.

## The pieces

`blockloom-core/src/texture_set/` does the work and knows nothing of projects:

- `names.rs` reads a file's name into a `Role`, the channels of a packed map
  and how sure that is. `look.rs` decodes the picture and measures it: gray or
  not, normal-like, which way green fits its slopes.
- `find.rs` sorts files into sets. `check.rs` lists `Issue`s: `Stop` has to be
  put right, `Ask` has to be answered (its id goes into `Set::confirmed`), `Note`
  is only told. Nothing is made while one of the first two stands. `drawn` says
  of every file what will be seen of it.
- `make.rs` writes the PNGs, the same bytes for the same set.
- `show.rs` is the small software preview of a ball and a flat piece.
- `record.rs` is what the `.blockmaterial` keeps under `texture_set`.
- `fixture.rs` draws the made-up maps of the sample and the tests.

`blockloom-app/src/commands/texture_sets.rs` has the commands, the files and the
undo. `blockloom-gpui/src/textures.rs` is the panel, on those commands alone.

## The contract

What is made is what `SurfaceMaterial::maps` (`MapReading`) says it is:

| Slot | Holds |
| --- | --- |
| `albedo_texture` | sRGB color |
| `normal_texture` | Linear, green up (`NormalGreen::OpenGl`). DirectX maps are turned once, in `make` |
| `roughness_texture` | Linear: red is occlusion, green is roughness, blue is metal |

A channel nobody gave is white, and its flag in `maps` is off. The dials multiply
what is read, so a material with a metal map has `metallic` at 1 and one without
at 0. `tiling` is one over the coverage in metres with `texel_density` 1.

A material whose `maps` is plain (the default, left out of the file) is drawn as
it always was, down to the bit: green for roughness, no metal from a map, no
occlusion, relief by its own convention. Turning any of the fields on is what
picks the reading below.

## Drawing

A material with `maps` set always goes through `box_pbr.wesl`, projected or not.
`map_flags` in `blockloom-runtime/src/materials.rs` packs the fields into
`options.w`. Occlusion goes into `diffuse_occlusion` and, by way of roughness and
the angle it is seen at, into `specular_occlusion`, as the screen-space pass
does. Metal has no diffuse light, so without the second it would do nothing
there. Neither touches lamps or the sun.

Relief on a model's own UVs comes from screen derivatives, or from tangents where
the mesh has them, so no mesh has to carry any. `upright` keeps pictures upright
on walls and `object_space` measures from the object.

`mipmaps` has smaller copies made off the main thread (`TextureVariants::chains`).
The renderer writes a changed picture over the old one only at its largest size,
so these are replaced whole and the materials that wear them prepared again.

## Making it again

`Record` holds the set, the digests of sources and outputs, and the fields the
import decided, as it left them. On reimport a field that still has that value is
the import's to change, and one that differs is its author's and stays. The
material's file, its id in `assets.index` and those of its textures are kept, and
so are all fields the import doesn't own. An output that was edited by hand stops
the import until its author says which one to keep.

Files go through a `FileStep` (`file_step.rs`): all of them are written beside
their places first, then swapped in, and a failure puts back what was there. The
same step is filed with the undo history. Originals are copied to
`references/textures/`, which `build.rs` never packs.

## Not here yet

Height, emissive, opacity and specular maps aren't drawn. Loom's export refuses
these materials. A GLB keeps the maps in its own file, without smaller copies. A
skinned character needs its own UVs: projection would swim over it.

## Checking it

`cargo test -p blockloom-core texture_set`, `cargo test -p blockloom-app --test
texture_sets`, and on a GPU or lavapipe `cargo test -p blockloom-runtime --lib
texture_sets -- --ignored --test-threads 1`. The last one draws known channel
values, a metal mask, ridges, a checker of known size and the brass fitting, and
compares light in linear numbers. The **Material inspection** sample turns single
maps off with the keys 1 to 5.
