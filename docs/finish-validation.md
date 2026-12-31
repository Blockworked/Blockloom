# Lustre validation

Reproduce with [the gallery](finish-gallery.md). This is a Linux development
measurement for study 529. The decision is to offer the inexpensive RGB
ramp as an optional authoring tool. No artist or player evaluation has
taken place.

## Which responses earned a place

- Ordinary PBR owns the original look, occlusion and reflections. No finish
  is the default. A zero-strength slot stays editable and renders as PBR.
- The face, transition and edge stops provide a thin-film-like hue change.
  The light weight mixes a view ramp with separation of view and half vector.
  Grain mixes in a squared projection onto a material axis. This gives an
  artist directional color, without changing the microfacet distribution.
  The dial scratches and the pointer are geometry. Both rotate with the plate.
- The debug cosine trial uses the same stops, grain, directions and filtering
  as the linear ramp. It changes interpolation only. Across five matched
  stills its mean absolute RGB difference from the linear ramp was 0.12 to
  0.18 display levels out of 255. This cannot establish perceptual equivalence
  or preference. There is no demonstrated reason to ship the extra function.
- Spectral transport needs qualified source and receiver spectra. RGB lamps
  and base colors do not identify those spectra. A film interference model
  needs thickness, optical constants and a bandwidth and footprint model.
  The gallery supplies none of those. There is no source coherence grouping
  or phase data for summing amplitudes. Polarization lacks incident states,
  reference frames and ordered layer transport. These proposals stay out.
  There is no wavelength, phase or polarization inference from screen color.

## Native measurements

RTX 5080 Laptop GPU, NVIDIA 620.85.02, Vulkan on private X11, 960 by 720,
4x MSAA, fixed EV 9.85, uncapped, default runtime features, Cargo dev profile
with debug info and incremental builds disabled. The 31 actors include the
three models, shadowed moving key, rim and moving camera. The sun is fixed.
One serial run per row in table order. Seven seconds of warmup then twelve
seconds of moving playback. No competing benchmark was observed. Other
desktop applications and a separate unprofiled game were running. This
is a shared laptop, without frequency locks or repeated confidence bounds.

GPU columns are whole-frame timestamp queries in milliseconds. Opaque is
the mean GPU span for main_opaque_pass_3d. Frame columns are delivered
intervals in milliseconds including waits. They are not GPU timings.

| Mode | GPU samples | GPU mean | GPU p95 | Opaque | Frame p50 | Frame p95 | Frame p99 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| PBR | 291 | 1.257 | 1.670 | 0.1619 | 41.732 | 46.695 | 48.657 |
| View | 278 | 1.353 | 1.844 | 0.1720 | 43.774 | 48.364 | 50.667 |
| Lit ramp | 285 | 1.340 | 1.793 | 0.1682 | 43.471 | 47.881 | 50.457 |
| Cosine | 282 | 1.302 | 1.673 | 0.1690 | 43.070 | 46.996 | 49.328 |
| Forced plain | 298 | 1.251 | 1.679 | 0.1616 | 41.092 | 46.322 | 49.737 |

The observed lit versus PBR difference is 0.084 ms for the frame and
0.0063 ms for opaque shading. Run variation, changing visibility and
other GPU work can exceed these differences. No speed ranking follows.

A separate 4 second warmup and 5 second allocator capture sampled 3 to 4
reports per player. Peak allocated bytes in table order were 169747024,
169792528, 169794256, 169794512 and 169753136. All five reserved 512 MiB
and reported 151268064 target bytes. Lit minus PBR was 47232 bytes for
the scene. That includes allocator and draw changes. The shader payload
alone is 64 bytes per binding, three bindings here. The trace showed one
finish specialization in each lit or view player, one with an additional
debug define for cosine, none in plain, PBR or zero. This counts observed
finish pipelines on these meshes, without claiming a global variant count.

## Test record

- Two editor tests passed for data entry, reset, copy to a second shape,
  file creation, linking, overriding, reimport, undo, redo and reopen.
  The core finish test passed. Both golden schema and byte round-trip
  tests passed. The fixture regeneration helper stayed ignored.
- GPUI Game and Play ran with the paired player. On a disposable copy,
  selecting Nacre, setting the middle stop from 0.085 to 0.29 and applying
  changed the strip and the material. Saving, exiting and reopening showed
  0.29 and Nacre. A turned the pointer in Play. The Linux export was built
  from the original reopened project through the desktop builder. Running
  the launcher from /tmp bound all three slots and D turned the pointer.
  The older installed player rendered lit-0 identically to the PBR still.
- A, D and the close and distant cuts were captured with finishes disabled.
  Grayscale captures retain a pointer, a contrasting outline and a fixed
  scale. This verifies geometry and motion only. No readability study.
- The exposed linear camera meter runs after bloom and before tone mapping.
  At pose 6 its settled log average was 0.07752312 PBR, 0.07513373 view,
  0.07489631 lit and 0.07495020 cosine. Raising EV by one gave 0.03876156
  PBR and 0.03744816 lit. With direct sources off both read 0.02929680
  and the display images agreed exactly. This is an aggregate readback,
  without per-pixel path decomposition or a radiometric reference.
- The center 144 by 144 pixels differed by up to 28 levels when lit, zero
  behind an opaque cover, 3 with the plate at 81 degrees, 21 for a rough
  sphere and 50 for a smooth one. At distance 22 a 0.01 camera move gave
  frame differences of 0.0825 lit and 0.0833 plain, with 0.0078 mean
  absolute difference between those signed changes. These full-frame
  means dilute small features. Scratches still alias at a distance.
- Missing slots and blended GLBs yielded identical images to plain. SSR
  and automatic exposure logged fallback and no finish pipeline or binding.
  SSR differed by 0.100 levels, versus 0.101 between two plain launches.
  Automatic exposure differed by 1.587 versus 0.614 between plain launches.
  Adaptation is time dependent. No image equality is claimed there.

## Motion and review files

Six continuous player sessions stepped through 12 matched poses. Every
forced plain frame equalled its ordinary PBR frame. All 25 checkpoints
across five modes and five independently launched stills matched exactly.
The 1920 by 1440 lit render reduced to 960 by 720 with a display-space
box filter differed from native by 0.544 levels on average. Consecutive
signed frame changes differed by 0.514 levels on average. These are
stepped samples of the path. They cannot reveal every intermediate flash,
transient shader load, history error or missed input. Reference error is
unknown. Full-speed playback is available in the moving packs.

The local evidence directory is target/review under this checkout.
It is outside version control. The gallery generator and runner are tracked.

| File or directory | Contents |
| --- | --- |
| finish.png, finish-edited.png, reopen.png | Authored controls before and after editing and after a fresh launch |
| preview.png, play.png, play-a.png, desktop.png | Game viewport, Play, rotated dial and exported game |
| images, motion, checkpoints.json | Matched stills, stepped captures, binding logs, metrics and cross-checks |
| comparison.png, steps.webp, cues.png | Five-way still, looping step comparison and pointer and cut samples |
| final-stress | Perturbed packs, raw captures, logs and checks.json |
| timing, memory | Separate profile JSON and player logs for each mode |
| opt-tests3, core.log, opt-golden | Focused test output |
| legacy.png, legacy-mae | Older player comparison |

The timing shell reported exit 143 at collection. All five JSON files
were complete with over 12 seconds each and valid timestamp samples.
Use those records as measurements only. The sequence runner exited cleanly.
The desktop ZIP passed its integrity check and its game pack and six
model and material files matched the local outputs byte for byte.

## Remaining checks

Review the choice of colors, lighting legibility and cost independently.
The sample has no supported reflected-view finish. SSR deliberately draws
base PBR. Traced reflections, probe refreshes, dynamic render mode changes,
native plugin reads, live glTF replacement and real device loss need
separate tests. No dedicated area-light integration, source spectrum,
coverage reconstruction, new indirect response or physical hue matching
is claimed. Windows, macOS, mobile, web, other GPUs, release throughput,
the full workspace suite and human testing remain unqualified.
