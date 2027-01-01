# Patched Dependencies

Only diffs are committed here. Full crate sources are recreated in the ignored
`.patched-deps/` directory from pinned crates.io release archives.

```sh
just prepare-patched-deps
just build
```

Cargo recipes in the justfile prepare dependencies automatically, as does the
editor's Android runtime cross-build. Before running Cargo directly on a fresh
checkout, run `just prepare-patched-deps`. Preparation requires Bash, curl, tar,
patch, and either sha256sum or shasum. On Windows the justfile finds Git Bash
itself (PATH first, then the default install location).
Windows preparation also caches checksum-verified Vulkan 1.3.290 headers from
Khronos. Qt's native texture import needs headers, but no SDK library linkage.

`dependencies.txt` pins the crate name, version, archive SHA-256 and generated
directory name. Preparation first checks Cargo's archive cache, then downloads
missing archives from crates.io. Every archive is checksum-verified. Patch files
apply in filename order, with no fuzz; changed source files are normalized to LF.
Cargo's shared cache is never modified.

Unchanged inputs are a no-op. A changed patch, version, checksum or preparation
script recreates that crate in a temporary directory before replacing its old
generated copy. Failed downloads or patch applications leave the old copy intact.
Do not edit generated sources; edit the patches instead. Delete `.patched-deps/`
and run preparation again to recreate everything. Cached preparation works offline.
If a killed process leaves `.patched-deps/.prepare-lock`, remove that empty lock
directory only after confirming that no preparation process is still running.

```sh
bash scripts/prepare-patched-deps.sh --check
bash scripts/test-patched-deps.sh
```

`--check` fails when a generated crate is missing or its input stamp is stale.
The integration test uses isolated local archives and does not access the network.

## Native audio

- Rodio 0.22.2 (`first-span.patch`) waits for the first queued source before
  connecting a player to the mixer. An empty queue reports mono at 48 kHz.
  Applying the initial speed and releasing the spatial position lock before
  append lets the resampler read the real format and pull its first frames.
- Bevy audio 0.20.1 (`playback-settings.patch`) applies volume, mute, speed
  and pause to both kinds of sink before that first read.
- Rodio (`live-pitch.patch`) checks the source rate at frame boundaries
  within long or unbounded spans. A live speed change starts a new span.
  Unchanged rates keep the current interpolator. `dither-import.patch`
  gates the optional bit depth import with the feature that uses it.
- Rodio (`spatial-pan.patch`) gives the nearer ear the stronger directional
  gain. Its inverse-square distance term and equal-distance gain stay the
  same. The unpatched directional term favoured the opposite ear, reversing
  left and right for a 2D source 250 pixels from the camera. Ears rounded
  to a single point now keep a centred image. An invalid distance is silent.

After an upgrade run the [stereo and pitch checks](../docs/audio-mono.md)
with both ordinary and positional playback. Also run the runtime's
`sound_fx` tests to check loop and recorded room boundaries.

## Doorway physics

- rapier2d 0.36.1 adds a quarter-turn map for scalar impulse joints and contact
  rows across room boundaries. The runtime uses these rows to solve stacks and
  constraints with local contacts. See [Doorways](../docs/architecture/physics.md#doorways-between-turned-rooms-study-027).
- The second patch adds opt-in joining of flush stationary 2D supports. Both
  contacts keep their own impulse data. After an upgrade run the runtime's
  `doorways` tests and the release `doorway` probe, including its timing gate.
- rapier3d 0.36.1 maps scalar impulse joints between room faces. Mapped
  contacts use up to four normal rows and a pair of friction rows per point.
  The second patch lets a pair filter opt in to joining stationary rectangular
  supports and reusing uncut contacts. The third patch delays swept contacts
  until their impact substep and rotates the lever arms to the predicted hit.
  Patch 0004 keeps the signed-axis fast path and pulls arbitrary proper
  rotations into the second owner's coordinates before computing mobility.
  Patch 0005 uses the same contact stiffness and correction limits as
  ordinary Rapier rows for the event-time pilot. Legacy rows retain their
  original correction and restitution.
  Patch 0006 adds prescribed map velocity at the second witness to each
  event-time normal and tangent. Refresh the pose and velocity each segment.
  Read `ImpulseJoint.mapped_work` once per accepted active solve. It sums
  minus the drift dotted with the impulse on the second owner in the first
  room, including projected friction. Discard receipts from rejected trials.
  Patch 0007 accepts the same motion on a mapped impulse joint. It projects
  drift at the mapped center of mass and angular velocity onto the final
  lock, motor and limit rows. The receipt includes work by the moving map
  against these loads. Account for the motor's own drive separately.
  Patch 0008 preserves the signed gap measured by the clipped manifold
  for the first solve at that pose. Mapping the two world anchors again
  can lose micrometres of separation. Short event intervals would amplify
  this cancellation into a visible impulse error.
  Patch 0009 allows two direct collision meshes on a single soft body to
  observe the same material particles in different frames. The mapped mesh
  supplies the transformed point, velocity and impulse axes to contact rows.
  Patch 0010 applies the same map to particle attachments. Update the socket
  frame when its rigid owner changes rooms, keeping the local anchor.
  Patch 0011 advances the witness during internal impact substeps and
  refits the meshes at the accepted end pose. Read the integrated impulses
  on particles and their two-way attachments before the next solve.
  Patch 0012 handles vertex-face and edge-edge contact between two such
  meshes. The caller must admit exactly one pair of images.
  Patch 0013 retains the material normal and signed separation for contact
  events. The clock discards these records whenever it retries an interval.
  Patch 0014 maps each free particle's solved displacement and velocity
  into the end frame before refitting either mesh. This consumes the
  map once. Resample it for each step, including a shorter retry.
  Patch 0015 takes a prescribed COM velocity and spin alongside a
  position target for one substep. A sub-microsecond retry can move a
  platform less than one representable position increment. Sample the
  whole leg for velocity and still land on the exact position target.
  Patch 0016 applies the same rule to a prescribed particle. Its position
  target persists, while its supplied velocity lasts for one solve.
  Patch 0017 lets the staged solver integrate the same COM arc as
  Parry's sweep. Only the event clock enables it on the active body set.
  A saved set loads with the default linearized rotation step.
  Patch 0018 uses that setting on driven 3D hinges. Inside the angle
  range, one signed limit row projects onto the speeds that reach either
  stop within this interval. An existing violation keeps Rapier's bias.
  Patch 0019 puts the thickness offset on the deformable side of a
  soft-rigid pair. Reversing insertion order must leave the lever arm of
  a rolling sphere and the load at a rotating pin unchanged.
  Patch 0020 lets a contact modification hook also filter the predictive
  vertices of a soft-rigid pair once. A hook clipping manifold anchors
  alone can otherwise leave a load from a hidden vertex.
  Patch 0021 streams distance rows in their existing color order. It
  skips empty strain sweeps and avoids repeated claims on a single worker.
  Patch 0022 lets an active soft body set apply all its cached element
  impulses before relaxing the first row. At equilibrium a hanging spring
  needs the balancing load from later rows as well. The event clock opts
  in with a bounded timestep and restores the prior setting afterwards.
  The setting defaults to off and is excluded from saved state.
  Patch 0023 keeps a force estimate for preloading distance springs.
  Short substeps contribute in proportion to the spring's angular
  frequency times the elapsed time. Their damping spikes would otherwise
  seed large impulses on the next long interval. Reaction readback
  keeps the exact solved impulse.
  Run the native `cloth` and `cloth_calibration` probes, then the runtime
  `ordinary_curtain` tests, on every backend upgrade.
  Run `cargo test -p blockloom-physics-probes --test portal_rows` for the
  locked axes, motor, friction disk and simultaneous impact checks.
  Check floor loads, hook invalidation, grazing hits and the timing gate
  with the runtime's `doorways3` tests and the release
  `doorway_3d` probe after an upgrade.

## Preserved Workarounds

- Winit 0.30.13 (`android-destroy.patch`) exits the event loop on Destroy.
  Android waits for the native thread to finish during activity teardown.
  Check Home, resume and "Don't keep activities" when updating Winit.
- On the Android 10 x86_64 emulator, `android-10-emulator.patch` skips
  Vulkan initialization so wgpu can use OpenGL ES. The guest advertises
  Vulkan features it cannot forward and can crash the emulator process.
  Check a cold start with `-gpu swangle` after upgrading wgpu-hal.
- Bevy render 0.20.1 (`surface-views.patch`) checks separate support for
  sRGB views of the swapchain and the camera's textures. After a resize
  the new frame uses the same format as the original surface.
- On Android, `android-mesh-buffers.patch` keeps lighting, mesh metadata
  and visibility ranges in uniform buffers when the adapter has fewer
  than six storage buffers per stage. The shader definitions and layouts
  must agree. Check a 3D scene with instanced materials on a four-slot GPU.
- The paired `texture-cubes.patch` files in bevy_render and bevy_pbr
  use the adapter's cube array flag for shadow shaders, texture views and
  bindings. Check a lit 3D scene with and without cube arrays.
- The paired `uniform-alignment.patch` files pad the graphics globals
  and contact shadow settings on both sides of the shader interface.
  Android GLES needs 16 byte uniform bindings. Its shader flag selects
  the single-sampler shadow path in `gles-shadow-sampling.patch` and
  avoids unsupported depth loads for transmission.
- On GLES, `gles-readback.patch` logs the normal buffer map fallback
  at trace level. Check that GPU readback leaves startup logs readable.
- In wgpu-hal, `gles-pixel-upload.patch` explicitly binds or clears
  the pixel unpack buffer after a GPU barrier. Check font atlas uploads
  on an Android 10 emulator with the multiplayer controls visible.
- In bevy_core_pipeline, `android-window-color.patch` converts linear
  colors to sRGB when Android exposes only a plain unorm window.
  Check that offscreen targets keep their requested format.
- wgpu-hal 30.0.1: descriptor allocation retries once in a fresh pool instead of
  panicking on pool exhaustion/fragmentation; Android/Mali command pools request
  resource release every 64 resets. The latter remains experimental.
- bevy_pbr 0.20.1: Mali-only view and preprocessing bind-group reuse caches.

## Preserved Optimizations

- The wgpu 30.0.1 browser backend (`device-capabilities.patch`) reads
  features and limits from each WebGPU device once at creation. Subsequent
  queries use the device's own copy, including after a device replacement.
  Rebuilding these tables crossed the Wasm boundary for every field.
- In bevy_pbr 0.20.1 (`mesh-bindings.patch`), mesh draws use the skin buffer
  mode that the mesh pipeline already computed for this device.
  Mesh phases create their tables lazily and skip the two skin bindings
  per metadata slab when the skin table is empty.
- bevy_pbr 0.20.1 (`prepass-depth.patch`): the main pass doesn't write depth
  again for materials the depth prepass already drew. Without it, a cut-out
  material (or any shader with `discard`) shades hidden pixels in full, because
  the GPU can't reject them early while the shader may still change depth.
  Materials with no prepass, or a vertex shader the prepass doesn't share, keep
  writing depth.
- bevy_pbr 0.20.1 (`shadow-indirect.patch`): the sun's cascades build their
  indirect draws together, before the first one draws. Doing it cascade by
  cascade stalls the GPU between them. The late pass skips cascades that have no
  occlusion culling, which never drew anything there.
- bevy_pbr 0.20.1 (`cluster-buffers.patch`): a view keeps its light clustering
  buffers while their sizes hold, instead of making new ones each frame, and
  only the counts are cleared. A view with no lights, probes or decals skips
  the clustering passes.
- bevy_pbr 0.20.1 (`shared-sun-shadows.patch`): a camera with `SharedSunShadows`
  reads the cascades another camera drew instead of drawing its own.

- bevy_render 0.20.1 (`mesh-pools.patch`): meshes named in
  `MeshAllocatorSettings::pool` go in slabs of one size, and there are never
  more bytes of those than the limit, slabs the GPU may still be reading among
  them. A mesh with no place there is left without one. Streamed detail counts on
  it: without the pool, slabs double in size and its memory limit means nothing.
  Check `cargo test -p blockloom-runtime dense` and a `--try-detail` run.

## Both eyes in one pass

`stereo.patch` in bevy_render, bevy_core_pipeline and bevy_pbr 0.20.1 lets a
headset's two cameras (`StereoEye`) share a pass over their opaque meshes. See
[VR](../docs/architecture/vr.md#one-pass-for-both-eyes) for how it works. A
camera without `StereoEye` draws as it did.

- bevy_render: `view/stereo.rs` is new and holds the types and `per_eye`, the
  shader step. The rest puts the two main textures in one, writes both views into
  one buffer and sets a pipeline's multiview mask.
- bevy_core_pipeline: the depth texture, and the prepass and opaque pass that
  draw both layers.
- bevy_pbr: which eye queues which meshes, the bind groups with both views, and
  both eyes' light clusters before the left one's prepass.

After an upgrade run `cargo test -p blockloom-runtime one_pass -- --ignored`.
Bevy may grow multiview of its own (bevyengine/bevy#24422 was one try), which
would replace this.

The workarounds are the changes from the former vendor copies, not new stability fixes.
See [the Android investigation](../docs/android-mali-debugging.md) for evidence
and limitations. To retire an override, remove its Cargo patch entry and its row
in `dependencies.txt`, then remove that crate's patch directory and update Cargo.lock.
