# Measured performance

`just perf` runs, newest first. Frame and GPU columns are milliseconds,
release build, 1920x1440 window, vsync off. Raw summaries are in
`tests/perf/<label>/` when a run is checked in.

## 2026-12-23, branch engine-performance over 3c5e6c83 (repeated work)

RTX 5080 Laptop (Vulkan), 1920x1080, release, vsync off, load 3 to 6 on 24
cores. Both builds run in turn, two runs each unless noted. Main CPU is the mean
in ms.

| game | fps before | fps after | main CPU before | main CPU after |
|---|---|---|---|---|
| 400 enemies chasing through 1,000 props, 3D | 11, 10 | 622, 610 | 87.3, 95.1 | 1.21, 1.23 |
| 3,000 movers, 3D | 238, 247 | 260, 256 | 3.16, 3.22 | 3.06, 3.08 |
| 3,000 movers, 2D | 499, 418 | 535, 443 | 1.46, 1.71 | 1.30, 1.61 |
| 6,000 still props, 3D | 346, 391 | 466, 470 | 2.41, 2.14 | 1.76, 1.74 |
| 1,500 dynamic crates, 3D | 631, 615 | 692, 690 | 1.21, 1.24 | 1.08, 1.08 |
| 1,200 dynamic crates, 2D | 828, 868 | 888, 912 | 0.78, 0.75 | 0.73, 0.71 |
| 100 point lights over 1,500 props, five runs | 554 to 625 | 558 to 612 | 1.30 to 1.46 | 1.32 to 1.45 |
| 2,000 listeners to a message a step, 2D | 642, 646 | 649, 681 | 1.07, 1.06 | 1.05, 1.01 |
| 10 guns cloning a bullet a step, 2D | 900, 880 | 927, 936 | 0.70, 0.71 | 0.69, 0.69 |
| playground-3d | 685, 680 | 728, 742 | 0.74, 0.76 | 0.72, 0.71 |
| third-person | 655, 650 | 700, 708 | 0.85, 0.85 | 0.83, 0.82 |
| platformer | 1194, 1196 | 1253, 1202 | 0.52, 0.52 | 0.50, 0.52 |
| Cairnlight, 4 chunks, 1440p | 351, 346 | 358, 354 | 1.02, 1.13 | 1.00, 1.03 |
| Cairnlight, 200 chunks, 1440p | 191, 194 | 193, 196 | 1.96, 1.84 | 1.87, 1.76 |

### What it showed

- Enemies cost the most by far: each one copied and searched the whole world's
  positions, on the client and the server.
- Small 3D scenes gained about 8%, though their main CPU barely moved: the time
  was light clustering on the render thread.
- The frame rate hides the server thread. With 2,000 listeners its `step_vm` went
  from 5.0 to 1.6 ms a step, traced.
- Four of the five lit runs gained 2 to 8% and one lost 11%: call it no change.
- Cairnlight gained 1 to 2%, which is within noise. It waits for the GPU.
- `batch_meshes` first rested in its test but never in a game: `quality` wrote the
  same numbers to its policy every frame. Trace a shortcut in a real game.
- The lit scene's screenshot is identical, and no pixel of the still props or the
  crates differs visibly. The templates differ by as little as two runs of the
  old build do.

## 2026-12-22, branch engine-performance over 141a0eac (crowds)

RTX 5080 Laptop (Vulkan), 1920x1080, release, vsync off, load 3 to 6 on 24
cores. Both builds run in turn, two runs each. The crowds are generated games:
plain shapes from the starter scene, and a mover turns and moves in a `forever`
block.

| game | fps before | fps after | main CPU before | main CPU after |
|---|---|---|---|---|
| 6,000 still props, 3D | 9, 9 | 443, 450 | 104.9, 106.5 | 1.90, 1.87 |
| 3,000 movers, 3D | 21, 22 | 299, 322 | 44.3, 42.1 | 2.71, 2.53 |
| 3,000 movers, 2D | 33, 33 | 505, 506 | 28.1, 28.3 | 1.40, 1.45 |
| 1,500 dynamic crates, 3D | 162, 174 | 690, 692 | 5.07, 4.70 | 1.13, 1.12 |
| 1,200 dynamic crates, 2D | 359, 363 | 889, 935 | 2.03, 2.00 | 0.71, 0.70 |
| playground-3d | 639, 648 | 736, 740 | 1.28, 1.27 | 0.67, 0.68 |
| third-person | 625, 629 | 695, 711 | 1.32, 1.31 | 0.76, 0.78 |
| platformer | 1255, 1274 | 1200, 1282 | 0.50, 0.50 | 0.49, 0.49 |
| Cairnlight, 200 chunks, 1440p | 204, 203 | 205, 203 | 1.46, 1.55 | 1.52, 1.52 |

"Before" is the build the pass below ended on.

### What it showed

- Cairnlight didn't move: it has two actors and waits for the GPU.
- Movers still have a p99 of 7 to 9 ms, the frames a fixed step lands on.
- Check the picture as well as the frame rate. A reordered schedule once left
  Cairnlight on an empty title screen, which read as twice the frame rate.

## 2026-12-22, branch engine-performance over 7cba93b0 (Cairnlight and the frame's fixed cost)

RTX 5080 Laptop (Vulkan), 2560x1440, release, MSAA 4, vsync off, pass timers on.
Cairnlight, world 3, camera 117 m up over Foxglove at 09:30. Both builds run in
turn with the same VOXEL source, except for the changes themselves.

| view | fps before | fps after | GPU ms before | GPU ms after | main CPU before | main CPU after |
|---|---|---|---|---|---|---|
| 4 chunks | 119, 116 | 369, 366 | 6.31, 6.46 | 2.18, 2.20 | 4.22, 3.62 | 0.85, 0.89 |
| 200 chunks | 80, 79 | 204, 203 | 10.44, 10.57 | 4.32, 4.35 | 4.80, 5.43 | 1.46, 1.48 |
| 200 chunks, flying and turning | 73 | 184 | 11.43 | 4.80 | 7.39 | 2.34 |

The slowest frame of the flight went from 32.6 to 9.8 ms. The 4-chunk view used
to cost 60% of the 200-chunk one on the GPU and now costs half.

### GPU passes over 0.1 ms, after

| pass | 4 chunks | 200 chunks |
|---|---|---|
| main opaque | 0.42 | 1.32 |
| depth prepass | 0.15 | 0.91 |
| cloud march | 0.42 | 0.43 |
| sun shadows | 0.28 | 0.26 |
| depth pyramid | - | 0.24 |

### What it showed

- The engine's share is listed under "Where a frame's fixed cost went" in
  `docs/performance.md`. VOXEL's share: quads that share an edge are joined
  (19.0M to 18.1M vertices at 200 chunks), sides facing away from the camera
  aren't drawn, blocks without holes skip the cutout shader, near tiles come in
  32 and 64 block columns (shadow passes halved), and the ship limits only
  collide near a ship.
- Splitting every distance into 64 block columns only saved 3.5% of the
  vertices for more draws and CPU time, so distant tiles stay whole.
- Same-hour screenshots match at day and midnight: mean difference 0.13 and
  0.01 of 255. At dusk the sky itself moves 4.9 of 255 in a second, and the two
  builds sit 2.9 apart.
- At 200 chunks the GPU is now bound by triangles, about 8.8M a pass. Going
  further means fewer triangles, not cheaper pixels.

## 2026-11-28, master ef38250, sirstrokes (round 4: integrated server)

RTX 5080 (Vulkan), 1920x1440, release, default quality, vsync off, MSAA 4.
Every template within budget with `--check`. The integrated server against
`BLOCKLOOM_SERVER=direct` averages +0.04 ms a frame across the seven
templates; single-run noise is about 0.2-0.3 ms (playground-3d +0.29,
third-person -0.19). GPU time is unchanged and the fixed step equal or a
little lower with the server. Captures now name the mode (`server`).

| entry | fps integrated | fps direct | frame mean integrated | frame mean direct | main CPU integrated | main CPU direct |
|---|---|---|---|---|---|---|
| playground-3d | 308 | 339 | 3.24 | 2.95 | 2.66 | 2.41 |
| playground-2d | 582 | 580 | 1.72 | 1.72 | 1.24 | 1.25 |
| platformer | 601 | 606 | 1.66 | 1.65 | 1.21 | 1.20 |
| top-down | 583 | 592 | 1.72 | 1.69 | 1.25 | 1.23 |
| first-person | 333 | 342 | 3.01 | 2.93 | 2.44 | 2.39 |
| ui-puzzle | 597 | 609 | 1.67 | 1.64 | 1.21 | 1.18 |
| third-person | 341 | 320 | 2.93 | 3.12 | 2.40 | 2.56 |

## 2026-11-27, master 039b5df, sirstrokes (round 3)

MSAA now capped per preset. A first pass ran under heavy background load
(another app using ~10 cores) and was thrown away; this is the rerun, 1-min
load 3.6-5.2 on 24 cores. Every row is within budget.

### NVIDIA GeForce RTX 5080 Laptop GPU, default quality

| entry | fps | frame mean | p95 | GPU mean | main CPU |
|---|---|---|---|---|---|
| playground-3d | 271 | 3.69 | 7.44 | 0.68 | 3.00 |
| playground-2d | 515 | 1.94 | 3.94 | 0.20 | 1.42 |
| platformer | 512 | 1.95 | 3.95 | 0.20 | 1.44 |
| top-down | 505 | 1.98 | 4.09 | 0.22 | 1.46 |
| first-person | 249 | 4.02 | 7.16 | 0.67 | 3.26 |
| ui-puzzle | 512 | 1.95 | 3.79 | 0.22 | 1.43 |
| third-person | 259 | 3.86 | 7.24 | 0.71 | 3.15 |

### Intel Graphics (ARL), fps (frame mean ms, GPU mean ms) by preset

| entry | default (High) | Medium | Low |
|---|---|---|---|
| playground-3d | 99 (10.08, 7.98) | 111 (8.98, 6.88) | 139 (7.20, 5.12) |
| playground-2d | 245 (4.08, 1.75) | 262 (3.82, 1.71) | 353 (2.83, 0.96) |
| platformer | 270 (3.70, 1.76) | 265 (3.77, 1.72) | 361 (2.77, 0.94) |
| top-down | 246 (4.06, 2.15) | 258 (3.88, 2.09) | 79 (12.64, 2.16) |
| first-person | 100 (10.05, 7.96) | 109 (9.14, 7.04) | 101 (9.93, 5.42) |
| ui-puzzle | 266 (3.77, 1.89) | 256 (3.91, 1.83) | 378 (2.65, 0.97) |
| third-person | 91 (10.95, 8.90) | 101 (9.94, 7.87) | 125 (8.00, 5.85) |

### What it showed

- The iGPU now holds 90-100 fps in 3D at default quality and 245+ in 2D;
  the RTX holds 250+ and 500+.
- Low cuts iGPU GPU time by about a third, but not in `main_opaque_pass_3d`,
  which stays 3.0-3.2 ms at every preset. The templates may already run with
  MSAA off (SSAO or SSR forces it), in which case the opaque pass is shading
  cost. The summary now records the world camera's `msaa` to settle it.
- top-down at Low (79 fps, 4.55 ms main CPU, GPU unchanged) and first-person
  at Low look like CPU hiccups, not preset costs; rerun before reading them.
- No window held 60 fps with the windows left alone, so round 2's cap came
  from moving a window between screens.

## 2026-11-27, master d94e38d, sirstrokes (round 2)

Same machine. GPU occlusion now waits for 2000 meshes, and the capture adds
main-world CPU. Rounded from the run's summaries.

| GPU | quality | 3D fps | 3D GPU ms | 3D main CPU ms | 2D fps |
|---|---|---|---|---|---|
| RTX 5080 Laptop | default (High) | ~270 | 0.67 | - | ~500 |
| Intel Graphics (ARL) | default (High) | 89-96 | 7.1-9.1 | 5.6-6.2 | 190-230 |
| Intel Graphics (ARL) | Medium, Low | about the same | about the same | - | - |

### What it showed

- Dropping occlusion halved iGPU 3D frame times (16 ms to 7-9 ms of GPU).
- The round-1 third-person result (78 fps on the RTX) was noise: it ran at
  ~270 like the other 3D templates.
- Medium and Low barely moved 3D GPU time, since `main_opaque_pass_3d` stayed
  at 2.7-3.3 ms at every tier: presets didn't touch MSAA. They now cap it
  (Low off, Medium 2x, High and Ultra 4x).
- The largest main-world span in 3D is PostUpdate at 1.6-2.4 ms.
- Whichever window was moved between screens held exactly 60 fps. Both
  displays hang off the NVIDIA card, so an iGPU frame crosses GPUs, and
  this looks like the compositor's path rather than Blockloom's.
- Tonemapping (~0.45 ms) and upscaling (~0.4 ms) still lead 2D on the iGPU.

### Budgets

`scripts/perf.py` checks each entry against its GPU class (`--check` makes
it exit 1): integrated mean 16.7 ms and p95 25 ms (60 fps), discrete mean
6.9 ms and p95 16.7 ms (144 fps). Round 2 holds both on this machine.

## 2026-11-27, master f9bc965, sirstrokes

Intel Core Ultra 9 275HX, 30 GiB, KDE Wayland, Mesa 27.0.0-devel /
NVIDIA 620.73.04, Vulkan. Quality preset: the template default (High).

### NVIDIA GeForce RTX 5080 Laptop GPU

| entry | fps | frame mean | p95 | p99 | GPU mean | GPU p95 | fixed mean |
|---|---|---|---|---|---|---|---|
| playground-3d | 227 | 4.40 | 8.67 | 11.21 | 1.66 | 3.49 | 0.41 |
| playground-2d | 515 | 1.94 | 3.64 | 6.16 | 0.19 | 0.21 | 0.12 |
| platformer | 471 | 2.12 | 4.26 | 6.47 | 0.20 | 0.22 | 0.14 |
| top-down | 530 | 1.89 | 3.43 | 5.45 | 0.21 | 0.23 | 0.11 |
| first-person | 244 | 4.09 | 7.97 | 10.18 | 1.63 | 3.35 | 0.36 |
| ui-puzzle | 521 | 1.92 | 3.47 | 5.41 | 0.22 | 0.24 | 0.11 |
| third-person | 78 | 12.79 | 20.92 | 23.19 | 1.75 | 3.38 | 1.49 |

### Intel Graphics (ARL), integrated

| entry | fps | frame mean | p95 | p99 | GPU mean | GPU p95 | fixed mean |
|---|---|---|---|---|---|---|---|
| playground-3d | 54 | 18.56 | 26.25 | 35.20 | 16.40 | 16.97 | 2.39 |
| playground-2d | 86 | 11.62 | 22.62 | 28.41 | 2.49 | 3.45 | 1.44 |
| platformer | 171 | 5.84 | 17.71 | 20.35 | 2.04 | 3.65 | 0.52 |
| top-down | 60 | 16.68 | 21.13 | 24.12 | 4.41 | 4.89 | 1.83 |
| first-person | 56 | 17.91 | 24.25 | 29.34 | 15.81 | 16.02 | 2.04 |
| ui-puzzle | 60 | 16.67 | 20.13 | 22.61 | 3.61 | 4.35 | 1.52 |
| third-person | 52 | 19.22 | 25.18 | 31.78 | 17.10 | 17.50 | 2.24 |

### What it showed

- With vsync on (the first pass) every template sat at the 160 Hz display's
  6.27 ms, so `profile.rs` now turns vsync off while it measures.
- The 3D templates are GPU-bound on the iGPU at about 16 ms. Bevy's GPU
  occlusion depth pyramid (`mip_generation::early_downsample_depth`) was 3.4 ms
  of it against 0.15 ms on the RTX, for scenes of a few dozen meshes. GPU
  occlusion now waits for 2000 meshes. The opaque pass is 2.9-3.5 ms. The timed
  passes sum to about 7 ms, so about 9 ms goes to passes without timestamps.
- Third-person is CPU-bound on the RTX (12.8 ms frames against 1.75 ms of GPU)
  but was under 6.27 ms with vsync on. The capture now records main-world CPU
  and its `Update` spans to find out where.
- top-down and ui-puzzle held exactly 60 fps on the iGPU with 3.6-4.4 ms of
  GPU and vsync off, while platformer ran at 171. Not explained yet.
- 2D on the iGPU spends 0.5-1.2 ms in tonemapping and 0.4-0.6 ms in upscaling,
  more than drawing the sprites.
