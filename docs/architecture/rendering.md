# Rendering

Batching, LOD, quality scaling, GPU measurement, streaming, shader plumbing, import roles, models and surface shaders. Split out of `CLAUDE.md`; the index there lists every page.

## Web material limits

WebGPU box projection reuses StandardMaterial's albedo and
metallic-roughness bindings. The `LOOM_BOX_MAPS` fragment specialization
masks the standard sampling flags so the projection shader applies each
map once. This fits 16 sampled textures in the fragment stage while keeping
normal and depth bindings available. Native layouts keep their own slots.

The browser backend maps WebGPU limits and features once for each new
device (`device-capabilities.patch`). These values belong to the device
that was granted, which can support fewer features than its adapter.
Bevy's mesh draw command reads the pipeline's skin buffer mode directly
(`mesh-bindings.patch`). Phase bind groups initialize on first use. Bevy
only prepares skinned mesh bindings when the current skin table can supply
joint offsets.

Web ray tracing uses a separate pass with its own storage buffers for
geometry, voxel cells and material texels. Path tracing writes a surface
guide and motion alongside the color target, using all 32 bytes per sample
when rendering in FP16. Its filter uses four writable textures per compute
pass. No extra texture is bound on the forward material shaders.

## Instancing and batching

`blockloom-runtime/src/batching.rs`, 3D only. A plain surface (no graph
shader, no box projection, not a tilemap) draws through `InstancedMaterial`:
the shared material is keyed by `surface_key`, the surface minus color and
UV transform, and those two ride per actor in one storage buffer indexed by
its `MeshTag` (`InstanceTable`, slot 0 the identity). So `set color` writes a
slot rather than making a material, and same-mesh actors stay one draw.

`batch_meshes` (PostUpdate) merges what instancing can't group: actors with
no body or a fixed one that hold still for `settle_frames` merge per
streaming cell and surface, on a `CellTasks` background task (members draw
themselves until it lands), and one that moves after merging draws itself for
the rest of the run; small movers merge per surface every frame. A batched
actor keeps its entity and only loses its own draw, through
`RenderLayers::none()`. Merged meshes bake tint and UVs into vertex colors and
UVs. `BatchPolicy` holds every threshold. Counts reach the profiler as
`batching/*` render metrics.

## Doorway meshes

After pose interpolation and LOD selection, `doorways3/draw.rs` checks
dynamic and kinematic boxes, planes, spheres and capsules against the live
room openings. A triangle past the face moves to the far room only where
it lies inside the opening. Both pieces keep the original winding, normals,
UVs and optional tangents. The far draw shares the surface and instance tag.
It has no actor id, rigid body or collider. Animated model scenes and
tilemaps stay whole.

A continuous pair clips in the opening's local axes after subtracting its
centre. Side A keeps coplanar faces and the material outside the four jambs.
Side B gets the intersection of the other half-space and the rectangular
aperture. Changing the actor's room swaps which piece is drawn locally
without changing which room owns a triangle. To keep a flush face visible
from A, the renderer moves the panel a fraction of a millimetre behind it
along the eye rays. From B it admits that surface at the exit clip plane.

The two meshes are private to a cut. The shared source mesh stays intact.
The renderer reuses the pair while the actor moves and restores the current
source when the cut ends. The render test in `doorways3::view` compares
the silhouettes on either side of handover. Set `BLOCKLOOM_DOORWAY_3D_FRAME`
and `BLOCKLOOM_DOORWAY_3D_CUT` to PNG paths to save the start and midpoint.

### Fabric at a doorway

Each curtain owns its render mesh. `cloth::render` samples the material
points on the pin actor's display clock, rebuilds the normals, tangents
and bounds, then clips the deformed triangles. Both pieces share the
rest grid's UVs. The cut subtracts the mouth centre before projecting a
fold into the other room. At a moving opening the camera, guide and
sheet all sample the same accepted interval. Pause or a gap in the
history holds the endpoint. The material keeps moving off camera.

Set `BLOCKLOOM_CLOTH_VIEWS` to an empty output directory for the native
GPU comparisons. They check silhouette and checker coverage in addition
to the per-instance mesh and shadow checks.

## Doorway views

From inside a [linked 3D room](physics.md#3d-room-faces),
the perspective world camera sees a live view through each opening in sight.
Leave a gap in the wall. A depth-tested rectangle fills the opening, so
nearer scenery and the local half of a crossing object cover the view.
The rectangle has no collider and casts no shadow. Only the world camera
sees it, so each view shows one link without recursion.

`doorways3/camera/window.rs` clips the opening against the sides of the
viewport before dividing by depth. It maps the eye through the link and
points a second camera straight into the exit. An off-centre perspective
projection puts the cropped rectangle on its near plane. This keeps
parallax as the viewer moves and clips scenery between the mapped eye and
the exit. Close to the door, the world camera temporarily shortens its
near distance to keep the rectangle in view.

The renderer keeps up to four views, preferring larger projected openings.
It rounds render targets up in steps of 128 pixels per axis, up to 1536.
Shrinking waits an extra step to prevent flicker at size boundaries.
Each pass reuses its camera, panel and material. Linear HDR colour passes
through the world camera's tone mapper once. Level of detail uses the
nearer eye for objects visible through an exit. Looking away, closing a
link or leaving a room releases unused passes. A continuous opening can
reuse its target only for the same viewer, link, side and topology revision.

The [accepted crossing](runtime.md#continuous-doorway-steps) turns the
player camera's full orientation and smoothed eye at the same sample as
the body. Head offsets and trailing booms can pass through the opening
independently. Motor input uses the settled body's tangent frame throughout.

For a moving pair, the renderer evaluates both openings from their rest
poses at the interpolated simulation time. Eye routing, panel cropping,
mesh clipping and exit markers all read those same openings. A moving
lip recuts a stationary object even while its body sleeps. The camera
turns at the accepted crossing using the map at that event. Third-person
boom casts use the local Rapier query service with openings sampled
at display time. Gameplay queries keep the settled openings.

Set `BLOCKLOOM_DOORWAY_VIEWS` to an existing directory to save the GPU
test's views from both rooms, the sideways shift, the crossing and the
foreground occlusion check. The same test compares an oblique opening
with an unfolded marker under the same projection, including a moving
pair on its straight leg and at the turnaround. It switches the owner
of a stationary crate with a jamb overhang or a coplanar face and compares
the pixels from both rooms. Run the ignored `doorways3::view` test on a
machine with a graphics adapter.

## Plugin texture sampling

In `plugin_arrays.rs`, meshes with `tile_texture` share a copy of the
source image with a repeat sampler. The copy refreshes on image changes.
Both tiles and texture arrays use nearest magnification for sharp pixel
edges and trilinear minification for distant faces. For RGBA8 artwork
`plugin_arrays/mips.rs` averages linear light with alpha weighting. It
includes odd edge texels, filters each layer independently and leaves
authored tile mipmaps intact. Stacks size each axis to the largest
source, bounded to 256 MiB of base pixels. Skip generated mipmaps if
the complete image would exceed that limit. Reload rebuilds the complete
GPU image. A level-zero write would misread a layer-major mip chain.
Materials key on the image handle so smooth and tiled uses of one file
can coexist.

A stopped plugin preview can replace its surfaces on each slider update.
Keep the previous preview's repeating images by source handle so the
replacement can draw immediately. Between updates, keep at most 128 older
tiles with at most 32 MiB of source and tile pixel data for surfaces that
move back into view. The normal asset events still refresh a reimported
image. A clear without a new preview drops these handles.

At `world.start`, `{"effect":"preload_tiles","textures":["art/grid.png"]}`
requests between 1 and 128 project-relative paths, up to 256 bytes each.
It uses the same repeating image cache as the meshes. Four space requests
images used only outside the initial slice. No geometry, collider or pick
target is created. Loads are asynchronous. Surfaces shown before a load
or reimport completes can still wait for the image.

## Replacing plugin geometry

The optional `guide` blend on a plugin mesh uses an unlit material and
`NotShadowCaster`. It participates in the depth test so solid surfaces
can hide guides. Replacing it with a solid removes the shadow override.
The [Four space plugin](../../plugins/four-space) submits actual sections
as ordinary opaque meshes and reserves guides for projected edges.

`plugin_meshes/handoff.rs` keeps a temporary draw of the old static
surfaces using their existing mesh and material handles. Only the named
live meshes have physics. In render cleanup, the render world checks
the replacement mesh, vertex and index allocations and prepared material.
The main world checks each handle again, including the backing texture
array. It reveals the new set and drops the old draws in one update.
This checks upload readiness. Camera visibility and the final pixels are
separate observations.

The runtime allows 128 concurrent groups and 2,048 retained surfaces
with a total geometry allowance of 32 MiB. It also bounds upload tracking
at 2,048 surfaces. A failed admission leaves ordinary publication in place.
A group still waiting after 240 updates releases its copies and warns.

## LOD and occlusion

`blockloom-runtime/src/culling.rs`, 3D only. `LodGroup` is the one LOD
selector: levels of a screen-size threshold (bounding diameter over viewport
height) plus an optional mesh, picked with a hysteresis band in `select_lod`
and announced by `LodChanged`; below the last level the entity leaves the main
view. Content hands it levels (`RenderCache::lod` does spheres and capsules)
rather than selecting its own, and batching leaves LOD'd actors instanced.

`cull_views` runs between Bevy's frustum pass and
`MarkNewlyHiddenEntitiesInvisible`, removing LOD-culled and occluded meshes
from the world camera's `VisibleEntities` only (with a headset on, both eyes'),
so shadows are untouched.
Occlusion is a software Hi-Z: the camera-facing faces of solid, opaque
`Occluder` boxes (cuboid and plane actors) are rasterized, eroded a texel and
reduced to a max-depth pyramid. Bevy's GPU `OcclusionCulling` and GPU frustum
culling (`NoCpuCulling`) are camera toggles in `OcclusionPolicy`. GPU occlusion
waits for `gpu_occlusion_meshes` (2000) meshes and drops below half that: its
depth pyramid measured 3.4 ms a frame on an Arrow Lake iGPU at 1920x1440,
more than a small scene saves. Counts reach
the profiler as `culling/*`.

Standalone Android XR caps the software depth grid at 96 pixels wide and
uses 256 light clusters with eight depth slices per eye. Both grids are
rebuilt on the CPU for each eye.

## Quality and scaling

`blockloom-core/src/quality.rs` owns saved settings, preset budgets and frame-time
feedback. `blockloom-runtime/src/quality.rs` applies run-only overrides, LOD and
render-target scaling, and publishes `quality/*` and `budget/*` profiler rows.
In a headset the controller also uses the actual display period and any
available Meta GPU timing. It keeps the requested settings separate from the
effective eye budget, so [changing VR modes](vr.md#graphics-modes-and-frame-timing)
can raise the working scale again in the same frame.
Geometry pressure drops density/distance without reducing pixel rate; frame-time
pressure lowers resolution to its floor first. Draw counts estimate mesh and
material groups in the active world camera's visible list, excluding shadow/post
passes and 2D sprites. Rebuilds clear the previous world's sampled costs.
Terrain, vegetation, VFX and debris have independent sustained auto-drop
multipliers for LOD distance, grass density and transient pool capacity. They
reach a local floor before geometry asks for a shared preset drop. These run-only
reductions reset on setting changes or rebuilds. The profiler reports terrain
and vegetation under `budget/<system>/distance_scale`, VFX and debris under
`budget/<system>/density_scale`. Fractured child meshes count toward debris.
Water has its own sustained tessellation throttle, reported as
`budget/water/tessellation_scale`. Preset density and the local multiplier thin
lake/river grids and ocean rings while keeping their full extent. Water floors
count toward water costs and keep their meshes when only tessellation changes.
Props have a local LOD-distance throttle too (`budget/props/distance_scale`),
applied to every prop level. Spheres and capsules swap to coarser meshes and
then leave the view far out; cuboids and planes carry a
cull-only level, so visible ones still merge into batches while culled ones
stay out of merges entirely. Model placeholders carry a cull-only level:
`model::sync_model_lod` keeps visible meshes intact and hides the `ModelChild`
subtree when culled, shedding the scene's draws. If props stay over budget at the local
floor, shared preset feedback takes over. Draw groups serving more than one
visible mesh count as `quality/instanced_draws`, with the absorbed meshes in
`quality/batched_instances`. The render world also counts what batching
actually issued (`indirect.rs`): the world cameras' binned opaque, mask,
deferred and transparent phases after batching, as `indirect/api_draws`,
`commands`, `instances`, `multidraw_sets` and `transparent_draws` with a
`gpu` flag saying the renderer has counted, plus per-system
`indirect/draws/<system>` membership from the CPU's grouping, since bins
don't know which system a mesh belongs to. Before the first render count
the totals mirror that grouping instead. Texture streaming maps the preset onto surface
samplers (a lod clamp plus an anisotropy cap, re-applied on quality change),
laid over per-texture distance steps (`Quality::distance_mip_steps`, tracked
from each variant's nearest material user in `materials::track_texture_distances`):
far walls stream coarser while near ones stay sharp. Baked data textures
(cloud noise volumes, grading LUTs, lens dirt) never register as variants.
Grading LUTs share one depth-stacked 3D atlas (`post::LutAtlas`, paged in the
finish shader; a new grid size rebuilds it), and authored cloud noise shares
one stacked 3D atlas too (`clouds::noise_atlas_texture` over
`pipeline::pack_volume_atlas` sizes): shape under detail in one image, paged
in the march shader through `noise_shape`/`noise_detail`, so the march and
the shadow pass bind once instead of once per volume. Baked pages render
into scratch textures and copy into their slab once. `Quality::msaa_cap` holds world
cameras to 1, 2 or 4 MSAA samples (Low, Medium, High and up) through
`cap_msaa`, from the live preset, so an auto-drop lowers it too.

The web player starts at the authored scale. On a coarse pointer display
without hover at 1.5 dppx or higher, `quality/mobile.rs` watches full-window
3D scenes of at least 1.44 million pixels at default quality. It uses real
frame intervals to include browser and GPU waits. A 60-frame average above
22 ms lowers the scene to 75% per axis. A 240-frame average below 18 ms
brings it back to native. Each interval contributes at most 50 ms. Gaps
over 200 ms, pauses and warmup discard the sample window. A rebuild or
smaller target restores native size. Authored non-default quality, runtime
overrides and interface design bypass this policy.

The main-world camera stays at native size for input. Camera extraction defers
its writes until rendering starts, so `scale_views` queues its resize after
those writes. Bevy's spatial blit fills the output. Custom sub-viewports
stay native. TAA is 3D only. A DLSS ask runs Bevy's `dlss` path in a build made
with `--features dlss` (`just player-dlss`): `just dlss-sdk` fetches the pinned
SDK once per clone (sparse, about 330MB under gitignored `third-party/dlss`;
cloning it accepts NVIDIA's license), the justfile exports `DLSS_SDK`, and a
Vulkan SDK plus clang complete the build (`VULKAN_SDK`, default `/usr` on
Linux). The `Dlss` component carries the effective perf mode on perspective
HDR world cameras - plain super resolution, or the ray-reconstruction
variant while Hybrid Solari lights the view - and drives its own render resolution while the spatial
`scale_views` stands down. Manual modes step down with the dynamic-resolution
signal; `Auto` (the default) leaves the ratio to the SDK. Otherwise - no SDK
build, no RTX, no Vulkan,
missing DLLs, 2D, or web - it rides TAA plus spatial in 3D and
spatial in 2D and on web. The probe reads `DlssSuperResolutionSupported` where
the feature exists and the adapter elsewhere, reports through the same
`dlss_available` flag the reporters read, and says why once in the run log
when a run asks for it. The redistributable (`nvngx_dlss` / `libnvidia-ngx-dlss`
plus the `dlssd` twin and a license blurb) stages beside the player payload and
ships beside each built game; without it the game falls back to TAA. With scene scaling,
a separate unlit UI camera composites at native resolution after the scene blit,
using premultiplied alpha and no world render layers. Its main texture adds
`COPY_DST` to keep Bevy from sharing the scaled scene texture when format
and sample count match. It follows the world output
and owns `IsDefaultUiCamera` while active. Under HDR the world's tone curve stays
on the scaled scene while the encode moves onto the UI camera, so the HUD is
encoded at paper white at full resolution instead of blending in linear light.
Script rendering overrides end on a world rebuild.

`ssr.rs` traces only specular light into the shared half-size scratch target,
then adds it to the scene with the depth-guided upsampler. Bevy still supplies
SSR uniforms and view layouts; `pbr_patch` makes its shader emit just the light
under `BLOCKLOOM_HALF_SSR`. Unpatched shaders, compiling pipelines and custom
viewports keep Bevy's full-size pass. The trace timing is `ssr_half`.

`CellTasks` bounds concurrent work per payload type and admits nearest cells first.
Global HDRI/noise jobs use `GLOBAL_CELL`, remain part of warmup accounting across
cell resets, and cancel when their content key changes. HDRI quality caps discard
highest-resolution baked mips before GPU upload, retaining BC6H where supported.
The preset caps authored volumetric quality too: fog grids step down to the
preset's grid and cloud march steps step down to its `CloudQuality`
(`clouds::capped_quality`), so a Low world never marches Ultra steps.

## GPU measurement

`blockloom-runtime/src/gpu.rs`. Bevy's `RenderDiagnosticsPlugin` times each
pass; `gpu.rs` adds one timestamp pair around the whole frame (an encoder
pushed in `RenderGraphSystems::Begin` and one before `Submit`, read back a few
frames later) as `gpu/frame`. Every `MEMORY_EVERY` frames it sorts the wgpu
allocator's report into `Kind`s by allocation label (`Kind::of`), so a new
render target needs a label that sorts, not code. Without a report (Metal) it
sizes the views' own textures instead. All of it reaches the profiler as
`gpu/*` and `memory/*`.

`just perf` (`scripts/perf.py`) measures the templates on the machine's own
GPU. It builds each one like the corpus, then runs the player with
`BLOCKLOOM_PROFILE_SECONDS`: `profile.rs` (in `Last`) waits out a warm-up,
samples wall frame time, `gpu/frame`, every pass and the fixed step each
frame, and writes means and p50/p95/p99 with the adapter, resolution and
the world camera's final MSAA. `--check` holds each entry to its GPU
class's `BUDGETS`.
Summaries go to `tests/perf/<label>/`, one folder per machine.

`BLOCKLOOM_FILM=<folder>` films a run instead (`film.rs`): each frame stands
for one slice of time and is saved as a numbered picture, so the film is the
same on a slow machine. Its other variables are described in that file.

For a diagnostic run set `BLOCKLOOM_PROFILE_MESHES` to a new writable
file alongside the profile. Each JSON line gives the frame and fixed
timing, camera, draw and fixed motor poses, collider counts, plugin
gauges, handoffs and up to 512 mesh names in active camera visibility
lists. A visible draw may still be behind another surface. Compare with
the displayed frames. Leave the trace off for timing comparisons.

The Linux study 092 probe tracks a drawing frame through `ExtractSchedule`
to `RenderSystems::Cleanup` after the renderer's submission and present
calls. GPU frame samples come from the asynchronous `gpu/frame` diagnostic.
They describe the workload across the run. A separate observer reads the
compositor's pixels, so the render thread can continue without waiting for
a screenshot or a GPU fence. See [desktop presentation](../multiplayer-lan.md#desktop-presentation-study-092-slice-11).

For a presentation sweep the test window explicitly requests a present
mode and desired maximum frame latency. The probe can also disable Bevy's
`PipelinedRenderingPlugin` before the app starts. The Linux observer pairs
each changed image with its Wayland presentation timestamp from grim's
client trace. It reports the remaining readback and process time separately.
The surface can clamp the requested queue depth. A present mode fallback
skips that configuration.

## Loading and streaming

In `blockloom-runtime/src/streaming.rs`, `StreamingCells` tracks XZ cells
around the world camera and visible 3D doorway exits. It admits the nearest
cells first under a shared per-frame budget. Each cell stays loaded while
any view is within its exit radius. A rebuild sends `CellLeft` for every cell.

Payloads react to `CellEntered` and `CellLeft` through `CellTasks`, which runs
on the async compute pool and keeps the cell marked as loading until its
tasks finish. Terrain chunks use the same system.

A look whose files are still loading gets `Loading`: a flat `Placeholder`
child in 3D (Bevy draws nothing for a material whose texture isn't in yet),
and a `FadeIn` on the sprite in 2D once the image lands. A model's own box is
its placeholder already.

Every rebuild opens a `Warmup` window: everything with bounds is drawn
unculled (`NoFrustumCulling`, and `cull_views` stands down), so every pipeline
compiles now rather than when a thing first turns up on screen. It closes
after a few quiet frames with no loads, no loading cells and no pipelines in
the render world's backlog (`PipelineBacklog`), or at its timeout. Start
doesn't press the green flag itself in a rendering world: `engine.starting`
holds it (reported to the editor as running) and `warm_up` calls
`world::begin_run` when the window closes, so a built player's first frame
is warm too. A bare test world (`engine.prewarm` false) starts on the spot.
At build time `build::check_shaders` compiles every `.wesl` surface file the
project draws with, and a broken one fails the build. Counts reach the
profiler as `streaming/*`.

## Shader library and pass plumbing

`blockloom-core/src/shader_lib.rs` holds Blockloom's own WESL modules
(`src/shaders/`): `hash` (PCG), `noise` (value, gradient, Worley), `fbm`,
`scattering` (phase functions, Beer, per-step integral) and `frame`, the
standard per-view `FrameUniforms`. They live in core so the editor's shader
check can link them; `shader_lib::validate` links a module against them and
runs naga, which is how their tests (and the runtime's shader tests) check
them without a GPU. The runtime registers each as `blockloom::<name>`
(`blockloom-runtime/src/passes.rs`), so built-in passes and surface files
import them like Bevy's.

`passes.rs` is also the shared pass plumbing, both dimensions. A camera
asks for it with `WorkingTargets` (like `DepthPrepass`); the render world then
gives the view a `WorkingTargetSet` (one full-res `Rgba16Float` target and a
half-res scratch pair, labelled `working_*`), `ViewFrameUniforms` into the one
`FrameUniformBuffer` filled from the extracted `Environment`, and
`ViewUpsample`'s bilateral upsample pipelines, queued up front so warm-up
compiles them. `passes::upsample` draws scratch onto a full-res target,
guided by the 3D depth prepass (plain bilinear in 2D). A half-res texel
stands for the full-res pixel at twice its coordinate (`frame::full_texel`).
Nothing asks for `WorkingTargets` yet; Phase 5's passes are the consumers.

`post.rs` reserves the two bloom textures each frame. It keeps each
view's mip views and downsample and upsample bind groups while both
texture IDs, the uniform buffer and the sampler match. `prepare_bloom`
runs after uniform upload so a reallocation or a change of scene size
rebuilds those bindings before the draw. The prefilter still binds the
current scene texture.

## Import roles, probes and the atmosphere slot

The asset pipeline (`blockloom-core/src/pipeline/`) inspects, plans and
fingerprints every file. An `ImportRole` says what a file imports *as*:
texture, HDR (`.hdr`/`.exr`, planned as BC6H), volume (`.cube` LUTs, or an
image strip of slices), heightmap (16-bit images, `.r16`/`.r32`), IES profile,
or light cookie. The extension picks one; a PNG heightmap or cookie is an
override kept in `assets.index` (`set-import-role`), and changing
a role dirties the asset. Each role's decoder is its own submodule, and a pass
reads files through `pipeline::load_volume`/`load_heightmap`/`load_ies` rather
than parsing them itself. A new format extends a role here, not a second
importer.

`blockloom-runtime/src/probes.rs` is probe capture as a service, 3D only:
`ProbeService::request` spawns six 90° FP16 face cameras (`FACES` is cubemap
order, with Bevy's z flip), announces `ProbeCaptured` after a couple of
frames, and with `readback` assembles the faces into a cube image. HDRI
baking, reflection probes and water reflections are requests with different
defaults (`ProbeRequest::hdri`/`reflection`/`water`); none owns cameras.

`Sensors::atmosphere` is the snapshot's sun/wind/fog/weather slot, versioned
by `ATMOSPHERE_VERSION`. `atmosphere::sample_atmosphere` writes it at the head
of every fixed tick, before any scheduler, from the blended `Environment` and
`AtmosphereSources` (which Phase 5's wind and weather systems fill), and
`publish_sensors` copies that sample rather than resampling, so a frame
between ticks reads what the tick read. Every reader goes through
`AtmosphereSense::field`: the `Atmosphere` reporter (VM, and compiled logic
through `sense`) and a script's `atmosphere()` (`READ_ATMOSPHERE`). A new
reading is one arm there, one entry in `ATMOSPHERE_FIELDS` and the reporter's
dropdown in the block editor.

## Models, tilemaps and surface shaders

A `Visual::Model` draws its glTF/GLB file's first scene as a child of the
actor (`blockloom-runtime/src/model.rs`), scaled by the look's `scale` and
turned half a turn about up, since a glTF model faces +Z and an actor faces -Z
(`model::scene_transform`). It
loops the animation the look names (the file's first when empty). The
actor's own collider stands in until the scene is ready (`dim3::stand_in`), when it is
one box, sphere or upright capsule at its middle. Otherwise the authored box does. It stays
for OBJ/FBX or a file that won't load. A collider that follows the look is always the
authored box. `ModelCache` keeps
loaded files alive across rebuilds so an edit doesn't flash the box.

An actor whose Material names an albedo texture has that drawn on its model in
place of the file's own materials (`model::dress`), so a model's surface can be
edited like any other. A Material with only a color leaves the model alone,
and taking the texture away gives the file's own materials back.

A model with an Animation component is driven by the same animator as 2D
(`anim2d::step_animations`, on the fixed tick, in both dimensions): states,
transitions, crossfades, markers, `when animation ends` and root motion. A 3D
clip is a model clip: no frames, a `seconds` length, and the model animation
`rig_animation` names (or the clip's name). Its markers count frames at its
`fps`, and root motion's `motion` is forward (-Z) and up. `ModelInfo::clips`
reads each glTF animation's length from its samplers' input `max` (unnamed ones
are `AnimationN`), and `animate-from-model` turns them into clips and states,
one-shot names (`jump`, `attack`, ...) playing once back to the idle state.
Looping idle, walk and run clips also become a `Locomotion` state
(`AnimationSpec::add_locomotion`): a `BlendSpace` over the motor's `speed`,
with points at 0, `walk_speed` and `sprint_speed`, leaving for the jump state
when `grounded` is 0 and coming back when it is 1. A blend space input, like a
`Variable` transition, reads the actor's motor first (`motor::has_reading`) and
otherwise a variable. One input interpolates between neighbours; two use
gradient bands. The animator keeps the shares (`AnimationPlayer::blend`), the
blended cycle length and a shared `phase` on the tick, so every clip of a blend
plays in step and root motion moves by the weighted share of each clip's
motion. The heaviest clip is the one the state reports, and the one a 2D blend
shows.

A blend point can carry a `stride`, how far one cycle of its clip carries the
body, and `contacts`, where each foot plants and lifts in that cycle.
`AnimationSpec::measure_strides` fills both from a model's feet
(`foot_plant::trace_bone`, the longest run each foot stays low) and moves each
point to the speed its feet were animated at. A strided blend
(`BlendSpace::cycle`) then makes one cycle cover the mixed stride at the
current speed, counting a point with no stride (an idle) as standing still, so
planted feet move with the ground instead of sliding. That idle plays on its
own clock (`AnimationPlayer::free`) rather than stretching the step cycle.
`BlendSpace::sync` averages the mixed clips' contacts into one footfall
schedule and `BlendSync::local` warps each clip onto it, so a walk and a run
put a foot down and lift it together however long each keeps it there.
Markers use the heaviest stepping clip's warped clock. Switching clips seeds
its current frame, so a marker on that frame can be skipped.

[Footsteps](../audio-gait.md) are optional `BlendSpace::gait_sounds` on a
3D strided state. `step_animations` checks the shared phase after transitions
and submits each crossing to the local player's positional effects mixer.
This keeps markers and transitions intact when walk and run exchange weights.
A headless simulation loads no step audio and sends no extra events.
`foot_plant_replay` in blockloom-core replays the sample's clips through
today's foot IK, a phase-gated follower and support-relative locks.

On load `model::on_ready` puts every animation in one `AnimationGraph`
with a `ModelRig` (name to node), looping the look's own animation through
`AnimationTransitions` until the animator takes over. `model::drive_animations`
is the drawing half: it removes the transitions and sets every node's weight
itself (the state's clips times the fade in, the faded-out clips, blend and
all, times the rest), seeking each to the animator's time plus the fixed
overstep, so the pose is wherever the simulation stands. Without an Animation
component the look's own animation just loops.

A body's parts are named once, in the component's `ik`: `head`, `left_eye`,
`right_eye`, `left_hand`, `right_hand`, `hips` and `feet`, each by its bone.
Everything that acts on a part goes by that name, so a model made by somebody
else, whose bones are called something else, takes the same blocks, layers and
ragdolls once its parts are named. `skeleton::Skeleton` (blockloom-core) reads
a file's bones, rest pose and keys without a renderer. Its `name_parts` guesses
the empty names from the words in the bones' names and where they sit (a hand
has two bones above it), and keeps what an author already set. That is **Find
body parts** in the inspector's Body tab and `name-body-parts` in the shell. A
name the model has no bone for, or a hand with no arm above it, is a warning in
the Problems panel (`Skeleton::check`).

An Animation component's `layers` are bone masks for models: each names bones
that it owns, with everything under them, and a layer named later wins a bone
two layers share. A layer or a ragdoll can name a body part instead (`head`,
`hips`, `left hand`, `right arm`, an arm starting at its upper arm); a bone that
really has that name comes first. The `play_layer`, `stop_layer` and
`set_layer_weight` verbs (blocks and script methods from the one verb row) play
a clip on a layer over the state machine. `anim_layers::step_layers` keeps each
layer's clock, markers and end on the tick. A `Once` clip fires `when animation
ends` and fades back out. It also eases the weight toward its target at the
spec's crossfade. `on_ready` reads the layers when the model loads and adds each
animation once per region (the base, then each layer) to the graph. Every target
joins its region's mask group, and a region's nodes mask out every other group
(`region_mask`). In a layer's region, `drive_animations` gives the base clips `1
- weight` and the layer's clip `weight`, so each bone is blended exactly once.
Changing the layers or a body part they name mid-run masks the loaded model
again (`model::remask`). Layers don't apply to 2D flipbooks or rigs, and at most
32 are kept.

The component's `ik` lays IK over a model's animated pose in `ik3d::solve_ik`,
which runs in PostUpdate after Bevy animates and before transforms propagate.
It reads each bone's world transform from the locals up its parents, since
nothing has propagated yet. Each foot named in `feet` is a leg made of the
foot and its two parents. A ray down from `foot_reach` above the ankle finds
the ground under it, ignoring the actor's own colliders and sensors. The
`hips` drop by however much the lowest foot needs, and `two_bone` bends the
thigh and shin to put the ankle `foot_height` above the hit, keeping the
knee's bend side. The foot keeps the world angle its animation gave it.
`ik.plant` picks what the feet hold to. `Follow`, the default, is the above:
the ground under the animated foot every frame. Any other mode hands the hits
to a `foot_plant::FootPlanter` kept on `IkBones`. A foot counts as down while
its animated ankle is within `foot_height` plus 5 cm of the hit. `Locked`
holds each foot where it touched down, in the frame of the collider it stands
on (the collider's entity bits are the support id), so a planted foot rides a
moving platform and stays put while the animation slides. It lets go when the
foot lifts, the motor reads not grounded, the collider is gone, the body jumps
more than a metre in a frame, or the animated foot strays past `max_slip`
(12 cm). A held spot turns with its collider as well as moving with it.
While the actor is getting up from a ragdoll the planter is cleared and the
feet follow the animation, so nothing held from before the fall pulls a leg,
and they plant afresh once it is up. The planter does its own easing. The sample's third person character
uses `Locked`. The planter advances once per fixed simulation tick: each frame
counts the ticks run since it last advanced, catching up at most eight. A frame
drawn between ticks only poses the feet with `FootPlanter::pose`, so a held foot
still follows its support as it moves but nothing it remembers changes, and the
contacts come out the same at 30, 60 and 120 fps. Without a fixed clock it
advances once a frame. A foot's fix eases in and out over 0.15 s. The bones
are found by name once the model loads and again when `ik` changes, and a
missing one is reported once.

The `look_at`, `look_at_point` and `stop_looking` verbs set `ik3d::LookTarget`
on the tick, and `gaze::Gaze` (blockloom-core) turns the eyes and head to it.
A target with a named head is looked at in the face. The eyes go first: they
get to a new target in about 0.1 s, the head follows over 0.3 s doing
`head_share` of the turn, and the eyes turn back in the head as it comes round,
staying on the target. The head turns further than its share when the eyes
would pass `eye_limit` off its facing, and never past `look_limit` off the
body's. A model with no named eyes turns its head the whole way. A target
beyond the limits is looked toward as far as they allow. Neither bone's own
axes have to be known: which way each faces is read from the rest pose, and
which way the rest pose faces from its left and right bones, since a file can
stand another way than its clips do (the sample human does).

`put_in_hand` has a model's hand carry an actor and `hold_onto` keeps a hand on
one; `let_go` ends either, and `in_hand` and `hand_gap` read them back. The two
are opposites: a carried prop goes where the hand goes, and a hand holding on
goes where the thing goes. Both keep the grip a VR hand would. An actor whose
Grabbable snaps is held at its grip point and turn, so one set of numbers does
for a controller, a hand and a model; any other is held by its middle, or
touched at the nearest place on its look. One hand carries a prop at a time,
and a VR hand that takes a carried prop has it.

`holds::carry` runs on the authority each tick, after physics writes back. It
works out where the hand is from the model file's own keys at the animator's
clock (`Skeleton::arm`, layers included), so a carried prop is somewhere real in
a headless world, for a guest and in a replay. A dynamic prop is kinematic
while it is carried, can't push its holder, and leaves with the hand's own
speed times its Grabbable's `throw`. `ik3d::reach_out` then draws it exactly in
the drawn hand, and for a hold bends the arm (`limb::two_bone`, the elbow going
down and out) to put the palm on the grip and turns the hand to it. A hand
settles onto a new hold in about 0.4 s from wherever it was, and back into the
animation the same way. After that it stays within a centimetre of a grip that
moves while the body walks
(`ik3d::tests::a_hand_stays_on_a_moving_handle_while_the_body_walks`). An arm
that can't reach straightens toward the hold and `hand_gap` says how far short
it falls, so the blocks can let go or step closer. Fingers don't close, and a
hold doesn't pull on the thing held.

A web build is this same runtime, so it does all of the above. A Loom copy is
drawn from baked clips instead: a look turns only the head, the hand blocks are
refused by name on export, and a body part that a layer or a ragdoll names is
written out as the model's own bone.

A model with no clips can still move. `ik.tail` names a tail's bones, root
first, and `creature_motion::Tail` (blockloom-core, host-independent) sways
them: a wave that travels down the chain, `tail_sway` degrees at the tip at a
full wag, plus a swing against the body's turns and a lift when it falls.
Each joint follows its target on a damped spring stepped exactly for the
tick's length, so 30, 60 and 144 Hz and a 200 ms hitch all land within 10%
of each other. Like the planter it advances once per fixed tick. `tail_wag`
is how hard it wags until the `wag_tail` block sets `ik3d::TailWag` on the
tick; 0 lets it hang. Loom plays clips only, so a Loom copy refuses the
block and any `ik.tail`, `ik.gait`, `ik.flight`, `ik.lean` or wing bones rather than
dropping them, and the web player ignores the block. Each
frame the tail bones go back to the pose they had before the sway if nothing
animated them, so a clipless tail swings about its bind pose instead of
winding round, and a clip that does move the tail still gets the sway laid
over it. Gameplay sets the wag, never the joints.

`ik.gait` walks the legs `feet` names with no clip. `creature_motion::Gait`
takes the body's speed along its facing and its turn rate, measured from how
the actor moved between fixed ticks, and gives each foot where a clip would
put it: sweeping back under the body at the body's own speed while it is
down, so it doesn't skate, and arcing forward while it is up. Four feet walk
hind left, front left, hind right, front right, and blend into a trot (the
diagonals together, half the cycle down) between `walk_speed` and
`trot_speed`. Slower than `walk_speed` the step shortens and the cadence
slows, and turning in place still steps. Each foot's height is the ground
under it plus its step's lift above its rest, so slopes and steps need no
clip, and the feet then go through the same `FootPlanter` and `two_bone` as
clip-driven ones. With a gait, `Follow` holds a foot only while its step is
down. The rest pose is read from the bones the first time the gait runs.

The gait steps the way the body actually moves, sideways too, so a shove or
a sidestep moves the feet across under it instead of dragging them. When
the body comes to rest each foot takes one more small step, in the walk's
order, back to where it stands at rest, so feet left mid-stride stand square
again rather than sliding there. `ik.lean` (degrees, 0 by default) tips the
hips toward the way the body is being pushed or sped up, then lets them
rock back upright on a spring while the legs still reach their planted
feet. `creature_motion::Lean` drives the spring in proportion to the push,
never clamped, so the same shove kicks it the same at any tick rate; only
the tilt shown is held to the limit. A shove of 0.8 m/s over 0.4 s steps
the pet 0.32 m to the side, tips it under 15 degrees and leaves it upright
and square within four seconds. Push recovery stays pose only: nothing
here pushes back on physics, and a shove too big to step out of still
needs the ragdoll.

`ik.flight` flies a model with no clip. `left_wing` and `right_wing` each
name a wing's bones, root first; `creature_motion::Flight` swings the first
bone up and down about a slight glide by `flap` degrees at `frequency` flaps
a second, and the second trails it on a spring a little behind, as a
wingtip does. Climbing flaps hard and fast, level flight easy and slow, and
a dive glides. The hips bank into turns as a coordinated turn would (the
lean whose tangent is speed times turn rate over gravity) and pitch with
the climb. On the ground, the motor's `grounded` reading or, with no motor,
ground within `perch` metres under the body, the wings fold back and the
hips level. The flap counts in fixed ticks like the rest, so the tick rate
and hitches don't change how many flaps there are.

`cargo bench -p blockloom-core --bench creatures` times the generators per
creature-tick. On 2026-12-17 (a 4-core cloud machine, release) a walker
(four legs on foot plants and an eight-joint tail) took about 0.5 µs and a
flyer (two wings and a two-joint tail) about 0.3 µs, the same at 1, 10 and
100 creatures, against study 083's budget of 50 µs. That covers the pose
only: the runtime's ground rays, two-bone IK, skinning and drawing are not
in it.

Every bone the IK names goes back each frame to the pose it had before the
fixes when nothing animated it since, so the feet, hips, head, arms, tail and
wings of a model with no clip don't wind further every frame.

Who decides what is split three ways. A game system decides when a pet
appears and leaves (`create_clone` from a system's tick; the runtime's
`a_companion_system_brings_one_pet_when_the_game_wants_one` test is the
pattern), the pet's own blocks set its intent (where it walks through its
motor, how hard it wags with `wag_tail`), and the engine keeps every joint.

The `ragdoll` field lists the bones `go_limp` hands to physics
(`ragdoll::apply_ragdoll_verbs`, on the tick, 3D only). Each bone gets a
dynamic body at its world pose, shaped as a capsule to its first named child
or else a ball. Each body sits on a spherical joint to the nearest listed bone
above it, limited to `swing` on each axis, with contacts between the jointed
pair off. The bodies share out `mass` and start at the actor's `Velocity`. The
actor's own body and colliders get `RigidBodyDisabled`/`ColliderDisabled`,
remembered so `get_up` takes back only what it added. `follow_ragdolls` keeps
the actor over the hips, standing as high above the ground under them as it
stood when it fell. `pose_ragdolls` (PostUpdate, before IK, which skips limp
actors) lays each bone over its body. `get_up` despawns the bodies and blends
from the pose they lay in back to the animation over `get_up` seconds
(`GettingUp`). It needs the loaded model, so a headless world has nothing to
ragdoll. The bone poses it starts from are the last frame's, not the tick's, so
a ragdoll is the one part of a run a replay doesn't repeat exactly.

`figure::glb` writes a blocky rigged figure from code (17 bones, eyes and hands
among them; Idle, Walk, Run and Jump), which runtime tests load as a tiny
fixture. The `third-person` sample (3D only) uses `human::GLB` instead:
Quaternius's CC0 Animated Human, converted by `scripts/convert-human.py` into
`res/models/human.glb` (1.8 m tall around its origin, facing +Z like any glTF,
license in `res/models/README.md`). It ships as `assets/models/human.glb`
through `sample::files`, which `create-project` writes into the new folder. Its
player is the third-person preset scaled to the controller's height, with a
Locomotion blend over the motor, `step` markers counted by a block, IK, a
ragdoll, an upper-body layer, a head that watches a falling boulder, and `go
limp` for two seconds when the boulder hits.
`simulation::tests::the_third_person_template_walks_jumps_lands_and_runs` drives
it headless through blocks (forward, a jump, a sprint). It checks Locomotion,
then Jump, then Locomotion again, walk blending into run, and counted footsteps,
and that the VM and compiled logic agree on all of them.

A solid tilemap collides per tile, as the merged rects of
`Tilemap::solid_rects` (minus its `passable` tiles), and nav blocks the same
rects. Ray and overlap queries see them too, as a `ColliderShape::Parts`
that `tiles::publish_level` fills from the live map. Every query shape is in
its actor's frame and turned by its rotation (`physics_query::to_local`). Animated tiles cycle their frames on the wall clock;
`materials::animate_tiles` rewrites only the mesh's UVs when a frame turns.

A custom effect's `GraphEffect::starter_graph` is the uniform path spelled as
graph nodes, so `export_shader` writes it to a `.wesl` asset that draws the
same thing. An effect whose `source` names a `.wesl` file draws with that
file's `graph_main(uv, time)`: `material::surface_module` wraps it in the
dimension's head, `SURFACE_BINDINGS` and fragment tail, hoisting the file's
own imports up beside the head's (WESL wants every import before the first
declaration), and `materials::surface_shader` swaps that in through the
material's `specialize`. `check_surface_wesl` parses the same module, refuses
names the wrapper already has and imports the dimension hasn't loaded, and
runs naga's full type check when the file has no imports, so the editor and
the GPU agree on what compiles.

The built-in shaders (`src/shaders/*.wesl`) and that wrapper are WESL, since
Bevy 0.20 hands plain WGSL to wgpu untouched: imports are `import
bevy_pbr::render::...`, shader defs are `@if(DEF)`, and the bind group is
`constants::MATERIAL_BIND_GROUP`. A user's surface file is WESL too and may
import Blockloom's library (`blockloom::fbm`, ...) and Bevy's own modules
(`bevy_pbr` in 3D, `bevy_sprite_render` in 2D);
a project's other files aren't modules, so `package::`/`super::` are refused.

## Simulation graph outlet

The native desktop player with plugin compute enabled uses the renderer's
device and queue in PrepareBindGroups. One private ComputeEngine keeps
its generated names separate from plugins. The same Naga checker, buffer
allocation, staged writes, ordered dispatches and mapped reads serve both.
An immutable plan limits a step to 32 resources, 4 MiB of rounded storage,
1 MiB each of uploads and readback, four returned buffers, 1,048,576
padded invocations and 33,554,432 weighted work units. The weights limit
the permitted operations and make no promise about elapsed time.

A cancelled batch still owns the slot until the queue completion callback
and all map callbacks have landed and staging has been unmapped. Only then
does the engine clear scratch and allow a replacement. One waiting request
can replace a cancelled generation. GPU errors invalidate the whole step.
The display image is an independent Bevy asset with a maximum of 640 by
360 RGBA pixels. Rendering never holds a borrow into the compute buffers.
In 2D it draws at the origin behind actors at Z -1. In 3D it is an unlit
6.4 by 3.6 metre plane facing positive Z, with no shadows or collider.

## Offline creature authoring

[Creature kit](../../blockloom-core/examples/creature_kit/STUDIO.md)
writes ordinary assets and editable blocks. The example walkers use
`Gait::cruising` and `limb::two_bone` for their keys. Primitive tracks
use FromLook colliders. A surface book can replace looks with rigid GLB
parts, exposed lattice faces or drawn sprites. The GLB collider uses the
same file with the stock mesh basis. The planar collider uses an authored
outline. Stock model visibility still applies. A distant model can be
culled while its gameplay components continue running.

The editor checks obstacle sweeps, both sides of the grip and samples of
each moving seam. Several pins on one joint can protect a patch around
the pivot. These checks are specific to the submitted tracks and stage.
Recheck after editing dimensions, contacts, movement or obstacles.
Rendering and playback do not regenerate accepted surfaces or require a
voxel provider. [Measurements and limits](../../blockloom-core/examples/creature_kit/RESULTS.md)
include the separate provider test and the actual process identities.

## Direct color finishes

See [the finish gallery](../finish-gallery.md). When present, a surface
can opt into `finish::Coated`, an extended StandardMaterial. Ordinary
instancing keeps the same layout. Coated meshes are separate draws and
replace the instance table binding with a 64 byte uniform for three linear
RGB stops, controls and local axis. They share the surface state bindings.
For models, `model::on_ready` resolves a material name on the spawned
primitives, copies the loaded opaque base and leaves unrelated handles
alone. The actor's box never receives the model finish.

The forward specialization of instanced_pbr prepares a projected local XY
axis and estimates variation from shading normal, view and position
derivatives. The pbr_functions patch multiplies each point, spot and sun
contribution once, with its own visibility and before exposure. Half
direction means normalized V+L. A smooth fade removes the effect near
opposition and for large estimated variation. Squared projection needs
no normalized azimuth at a pole. This is a low frequency tint on the whole
direct RGB contribution. It neither changes the BRDF lobe nor adds light.
Ambient, environment, lightmaps, area lamps and emission pass through.
No per-pixel history, lookup allocation or asynchronous bake is involved.

The estimate cannot reconstruct mixed normals, texture coverage and
subpixel occlusion. Use broad palettes. Alpha blend, cutout and transmissive
model materials keep their original shaders. The authored scene uses base
appearance for SSR, ray tracing, automatic exposure, scripts, systems or
the SceneLuminance reporter. This check runs when creating the scene
document. Dynamic render mode changes and native plugin meter reads are
outside this contract. No change to the camera meter or simulation.

Actor patches check the scene eligibility again. A transition invalidates
the scene document, so the first finish appears in an existing viewport
and adding a meter reader also disables finishes on other actors.
An authored volume enabling SSR or auto exposure, or a ray tracing enable
block, reserves base PBR across the scene.

In idle Studio, finished model sources are checked for a changed file
modification time every half second. A reload goes through the asset
server and the same world instance observer as first load. An absent
name or multiple distinct loaded materials with that name sends an actor
error to the Run log. Primitive order is never a fallback identity.
Reusing the same unique name for a different material still needs manual
review. Source files are external to actor undo.
