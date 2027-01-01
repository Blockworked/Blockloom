# Writing a Blockloom plugin

This is the author's guide. The design lives in
`docs/plugin-system-and-voxel-plan.md` and the decisions in
`docs/plugin-adr-0001.md`; this page is how to build one.

## Start

```sh
blockloom-shell --no-state --eval 'plugin-new path=./greeter id=com.example.greeter template=portable'
cd greeter
cargo test          # runs the plugin through the SDK harness
./build.sh          # builds portable/greeter.wasm and seals the package
```

`template=declarative` makes a package with schemas and no code. It is sealed
at once and installs with `plugin-install id=com.example.greeter source=path:./greeter`.
`template=native` writes a crate that builds a native `cdylib` (and still the
portable module, so web and Android work); `plugin-add-native path=./greeter
target=aarch64-apple-darwin library=native/libgreeter.dylib` adds a library for
another target to the manifest and seals again. `template=engine` writes an
engine plugin (see Engine plugins below).

## Tiers

| Tier | Has | Runs |
| --- | --- | --- |
| `declarative` | schemas only | everywhere, no code |
| `portable` | a `.wasm` module | sandboxed (wasmi) on every platform, web and Android included |
| `native` | a library per target | desktop only, needs the `native-execution` capability |
| `adapter` | a Rust crate against `blockloom-engine` | compiled into a custom player for this computer, Android or the web |

One SDK source builds as a native `cdylib` or a portable module. A package
with both uses the library where there is one for the target and the module
elsewhere.

## The manifest

`plugin.json` is a claim the host checks against the disk. The fields that
matter: `id` (reverse domain), `version`, `tier`, `abi`, `sdk`, `runtime`
(`portable` with `module`, `memory_limit_mib` and `call_limit_ms`, or
`native` per target), `contributions` (schema files), `capabilities`,
`provides` and `conflicts`. `plugin-seal` writes every file's sha256 into
`files`; an install refuses a package whose bytes differ.

`conflicts` lists plugin ids this one cannot be active beside. Two packages
that `provide` the same service conflict too. A conflict stops Play and
Build and is shown in the Plugin Manager.

## Schemas (contributions)

A schema file may hold any of: `components`, `resources`, `blocks`,
`commands`, `panels`, `tools`, `hooks`, `importers`, `build`, `nodes`,
`menus`, `shortcuts`, `overlays`, `shaders` and `kernels`. Everything is validated when
the package loads, so a mistake is an install error, not a run-time one.

- **Components and resources** are typed records (`bool`, `int`, `number`,
  `text`, `color`, `vec3`, `choice`, `asset`, `actor`, `list`) with bounds,
  `ui` hints and `migrations` between versions. The inspector draws them.
  A `choice` may name a `source`: your module's `choices` op answers
  `{"<source>": ["value", ...]}` when the scene view hosts its preview, and
  the editor offers that list (the static `options` are the fallback; any
  text is then accepted, so check it in your code).
- **Commands** are the one way a plugin changes a project: `add_component`,
  `set_field`, `set_resource`, `set_resource_field` or `module` (an op in
  your code). Every command is one undo step.
- **Blocks** are statements, reporters or hats. A block names a command (a
  statement or reporter) or an event (a hat). A reporter's command must be a
  module op and returns `{"value": ...}`.
- **Menus and shortcuts** run a command with fixed arguments from the top
  bar's plugin menu or a key sequence.
- **Overlays** are scene-view toggles. While one is on, the preview module is
  asked for op `overlay.<name>` and what it answers is drawn as gizmo shapes.
  Overlays only look.
- **Tools** are scene-view tools: a `cast` op on the preview module and a
  command to run on the hit.
- **Shaders** are `.wesl` files registered as `blockloom::plugin_<id>_<name>`
  (dots in the id become underscores), importable from a surface shader.
  A shader cannot replace a built-in module.
- **Kernels** are GPU compute (see below).

## Ops

Your plugin implements `Plugin`:

```rust
use blockloom_plugin_sdk::{Error, Host, Plugin, Value, export_plugin, json};

struct Counter(i64);

impl Plugin for Counter {
    fn start(_host: &Host) -> Result<Self, Error> { Ok(Counter(0)) }

    fn call_json(&mut self, _host: &Host, op: &str, args: Value) -> Result<Value, Error> {
        match op {
            "bump" => { self.0 += args["by"].as_i64().unwrap_or(1); Ok(json!({"count": self.0})) }
            _ => Err(Error::unsupported(op)),
        }
    }
}

export_plugin!(Counter);
```

A module answers ops the host raises:

| Op | When |
| --- | --- |
| a command's or block's `op` | the command or block runs |
| `world.preview` | an editor preview frame; optional, does not run game hooks |
| `world.start`, `world.stop` | a run begins and ends (also a preview's start); each record has its actor's `position` and `moved_by` (`physics`, `character`, `parent` or null), so a plugin can refuse an actor something else moves |
| `world.save`, `world.restore` | hot reload: save state before the module is replaced, restore it after |
| `hook.<name>` | once per stage a hook names (`input`, `pre_simulation`, `fixed_simulation`, `effect_application`, `post_physics`, `render_extraction`, `presentation`) |
| `job.<name>` | a slice of a job the plugin started |
| `gpu.result` | a GPU read finished: `{tag, buffer, offset, values}` |
| `node.<name>` | one node of a generation graph |
| `overlay.<name>` | an overlay is on |
| `importer.<name>`, `build.<name>` | an asset import or a build hook (raw bytes) |
| `sync.sections` | a LAN host asks what changed: `{generation, since}` in, `{generation, revision, identity, sections: [{key, revision, data}]}` out; a new generation replaces everything guests hold |
| `sync.apply` | a guest's copy takes `{identity, sections: [{key, data}]}` from the host |

An op answers JSON. `{"value": ...}` is a reporter's answer. `{"effects": [...]}`
asks the world to act, in order. A plugin never touches the world itself.

## Effects

| Effect | Fields |
| --- | --- |
| `say` | `text` (a run-log line) |
| `broadcast` | `message` (fires the message hats) |
| `error` | `message` (reported, the run carries on) |
| `event` | `name`, `actor?`, `args` (starts the plugin's hat blocks) |
| `mesh` | `name`, `positions`, `normals`, `colors`, `indices`, `origin`, `emission`, `roughness`, `collider`, `collider_kind`, `blend?` (`opaque`, `cutout`, `translucent`), `uvs?`, `texture?`, `texture_layers?` with `layers?` (one array index per vertex), `gpu?`, `body?`, `collider_boxes?`, `member?` |
| `mesh_uvs` | `name`, `uvs` (new texture coordinates for a drawn mesh with one surface, as many as it had; its geometry, material, collider and copies stay) |
| `mesh_joint` | `name`, `a`, `b` (`body`, `socket`, `incarnation`, `shape_revision`), `kind?` (`hinge`, `fixed`), `enabled?`, `limit?` (`enabled`, `min`, `max` degrees), `motor?` (`mode`, `target`, `max_force`, `stiffness`, `damping`), `break_force?`, `break_torque?`, `enable_collision?` |
| `remove_mesh_joint` | `name` |
| `pilot` | `action` (`mount`, `dismount`, `eject`), `body`, `incarnation?`, `seat`, `actor`, `lease?`, `anchor`, `exit` (body-frame metres) |
| `remove_mesh` | `name` |
| `instances` | `name`, `mesh`, `positions`, `yaw?`, `scales?` (many copies of one of your meshes, drawn in one batch) |
| `remove_instances` | `name` |
| `nav_dirty` | `min?`, `max?` (the ground changed: bake the navigation mesh again) |
| `actor` | `actor`, `position?`, `visible?` (moves, shows or hides one of the scene's actors within the same fixed step, as its own script would) |
| `backdrop` | `buffer`, `width`, `height`, `forward`, `up`, `fov_y`, `intensity?` (shows one of your GPU buffers where the sky would be, see below; needs `gpu-compute`) |
| `remove_backdrop` | none (the scene's sky is back) |
| `gpu_buffer`, `gpu_write`, `gpu_dispatch`, `gpu_read`, `gpu_free` | GPU compute, see below (needs `gpu-compute`) |

A mesh is checked (array lengths, indices in range, finite, at most
`MAX_VERTICES`). `collider: true` makes the mesh solid; `collider_kind` is `trimesh` (exact, for
fixed things), `terrain` (a trimesh whose inner seams are smoothed, for ground
built from many faces such as voxel sections), `convex_hull`, `aabb` or
`compound` (cheaper, for movers). A compound collider uses `collider_boxes:
[{center, half_extents}]` in the body frame, so hollow openings stay open.
`member: {incarnation, shape_revision, grid_origin?, sockets?, center_of_mass?}`
gives a mesh a stable solver identity: shape-only updates keep the same
incarnation and jointed body, and a new incarnation replaces the body. A socket
maps a name to `{anchor, rotation}` in the body frame, with X along the hinge
axis. For dynamic bodies, `center_of_mass` sets the body-frame balance point
used by the solver and shifts the inertia accordingly. A pending joint waits
for its endpoints for up to 600 fixed ticks; a newer set, member removal,
member replacement or expiry cancels the old wait.

`world.save` answers `{"state": ...}`; `world.restore` receives that same state
under `state`. This is module hot reload, separate from player save storage.

A `backdrop` is a picture your kernels draw and the world shows behind
everything else. Its buffer holds a word a pixel, rows from the top: nine bits
each of red, green and blue from the lowest up and a shared exponent in the top
five, so a color is its nine bits times `2^(exponent - 24)`, and 1.0 is
`intensity` nits (1000 unless you say). `forward`, `up` and `fov_y` say which
view it was made for; the world looks it up by direction, so a camera that
turned since still sees it in place. The last whole picture stays up while new
work is queued, and it goes when the run ends.

A mesh may name `gpu: {buffer, vertices}` with `gpu-compute`. The buffer contains
10 f32 words per vertex: position, normal, RGBA. The host copies those vertices
into its prepared render mesh without CPU readback. `vertices` must be a positive
multiple of three, cover the CPU index count and stay within `MAX_VERTICES`.
CPU arrays remain the collision geometry and renderer fallback. Queued compute
must finish before copying; a failed compute batch retains the CPU mesh.

`body: {mass, velocity, angular_velocity?, rotation?, kinematic?}` creates a
movable body. Mass is positive kilograms for dynamic bodies, velocity uses world
units per second, angular velocity uses radians per second, and rotation is an
XYZW unit quaternion. A body requires `collider: true` and `convex_hull`, `aabb`
or `compound` for a dynamic body (a kinematic body may keep a trimesh). Rotation
defaults to identity; angular velocity defaults to zero. Dynamic bodies are
solver-owned: `mesh_pose` only moves kinematic bodies, and `world.mesh_pose`
returns the fixed-tick pose and member identity.

A `pilot` effect seats, stands up or safely ejects a host-owned actor on a
member seat. `mount` needs a nonzero `incarnation` and `lease`; the host
suspends the actor's CharacterController and motor and snaps the actor to the
seat `anchor` in the member's body frame. The plugin owning the seat stops its
drive before mount, and the actor then follows the member's committed pose
after solver writeback. `dismount` and `eject` sweep the actor capsule from
`anchor` to `anchor + exit` through the authoritative physics query layer; a
voluntary `dismount` is refused when that sweep is blocked, while forced
`eject` tries upward fallbacks and, if every exit is blocked, keeps the actor's
last valid seated pose and restores its controller instead of clipping.
Plugins own seat rules, leases and sequenced input; this effect is only the
host half of the seat lifecycle.

## Host services

`host.call_json(name, input)` from the SDK. Services are named `area.verb`.
`storage.*`, `save.*` and `assets.read` need the `project-storage` capability; the rest are
always open.

| Service | What |
| --- | --- |
| `host.version` | `{engine, abi}` |
| `rng.unit`, `rng.range` | deterministic numbers from `{seed, index}` (`count` for a batch) |
| `storage.*` | project blobs: `read`, `exists`, `write`, `delete`, `list`, `commit` (atomic, several ops), `put`/`get` (content addressed) |
| `save.*` | the same verbs over player saves, kept per player, not in the project |
| `assets.read` | `{path, as?}` reads a file under `assets/` (read only): `{found, data}` base64, or `text` with `as: "text"`. A scene-view preview starts again when a file it read changes |
| `diag.count`, `gauge`, `time`, `marker` | your own metrics, shown in the Plugin Manager and the profiler |
| `jobs.start`, `status`, `cancel`, `take`, `list` | background work (below) |
| `physics.ray`, `physics.cast`, `overlap_point`, `overlap_sphere` | queries over the world's colliders (a run or a hosted preview); `physics.cast` sweeps a `ball`, `box` (`half`) or `capsule` (`radius`, `half_height`, and `up` or `rotation`) from `from` to `to`, skipping `skip`, with optional `mask` and `triggers` |
| `world.actor` | `{actor}` returns `{found, position?, rotation?, clone?, controller?}` from the sensed actor snapshot; `controller` has `enabled`, `radius`, `height`, `center` and `up` |
| `world.mesh_pose` | `{name}` returns your mesh body position, rotation, velocity, angular velocity, fixed tick and member identity, or null |
| `world.mesh_joint` | `{name}` returns a native plugin joint's fixed tick, angle, speed, force, torque, enabled state and endpoint revisions, or null |
| `nav.available`, `nav.path` | the navigation mesh |

Keys are per plugin, plain relative names; a write over the store's limits is
refused and the whole commit is atomic. Content blobs (`put`) are referenced
by the string `blob:<sha256>`; `plugin-data-gc` (try `dryRun=true` first)
removes the ones no record, other key or other blob names, so keep a hash in
that form if you want it to count. Player saves live in the browser's localStorage on
the web, atomically per commit like on disk.

## Jobs and generation

`jobs.start {name, args, event?, priority?}` runs `job.<name>` in slices,
each given `budget_ms`, highest priority first. A slice answers
`{progress?, state?}` to carry on, `{done: true, result}` to finish, or
`{error}`. `state` comes back on the next slice, so a slice never has to
finish what it began. `event` is raised when the job ends. `cancel` calls the
op once more with `cancel: true`.

A graph is data: `nodes` (typed ports, parameters, a `margin`) in the schema
and a `GraphDef` in a resource. A job named `graph.evaluate` with
`{graph, tile, seed?, extra?}` evaluates one node per slice with a tile cache,
so a changed parameter recomputes only what it feeds. A panel item
`{"kind": "graph", "resource": "...", "field": "..."}` edits that `GraphDef`
on a node canvas in the editor; the field must be `opaque`, and the canvas
keeps card positions under the graph's `layout` key.

## GPU compute

You never hold the GPU. You ship a kernel, and the world runs it on buffers
it owns, in order, under a budget. Needs `"capabilities": ["gpu-compute"]`.

A kernel is a `.wgsl` file and a schema entry:

```json
{"kernels": [{
  "name": "scale", "file": "kernels/scale.wgsl", "workgroup_size": [64, 1, 1],
  "bindings": [
    {"name": "input",  "binding": 0, "kind": "read"},
    {"name": "output", "binding": 1, "kind": "read_write"}
  ]
}]}
```

```wgsl
@group(0) @binding(0) var<storage, read> input: array<f32>;
@group(0) @binding(1) var<storage, read_write> output: array<f32>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < arrayLength(&input)) { output[id.x] = input[id.x] * 2.0; }
}
```

Then answer effects (the SDK's `gpu` module builds them):

```rust
use blockloom_plugin_sdk::gpu;
Ok(json!({"effects": [
    gpu::buffer("input", 1024),
    gpu::buffer("out", 1024),
    gpu::write_f32("input", 0, &values),
    gpu::dispatch("scale", &[("input", "input"), ("output", "out")], [16, 1, 1]),
    gpu::read("out", 0, 1024, "scaled", gpu::As::F32),
]}))
```

The read's words come back a few frames later as op `gpu.result` with
`{tag, buffer, offset, values}`; nothing waits on the GPU. Commands run in the
order you gave them, so a write after a dispatch is not seen by it.

The rules, all checked when the package is sealed, installed and loaded:

- Plain WGSL, no textures, samplers, push constants or optional features;
  only group 0 buffers, named, numbered and typed (`read`, `read_write`,
  `uniform`) exactly as the schema says; at most 8 bindings, 256 invocations
  a workgroup and 16 KiB of workgroup memory.
- Every loop is a `for` over a local counter that starts at a constant, is
  compared with a constant and steps by a constant (`for (var i = 0u; i < 16u;
  i++)`). A `while`, a `loop`, a limit read from a variable or `arrayLength`,
  or a counter changed in the body is refused. All loop iterations in one
  invocation, nesting and calls included, must be within 2^20. Out-of-range
  buffer indexing is clamped by the device, so a kernel cannot read or write
  outside its buffers.
- Buffers are 32-bit words: at most 64 buffers and 128 MiB a plugin, 64 MiB a
  buffer. A dispatch is at most 65535 workgroups an axis and 2^26 invocations,
  the world runs 2^27 invocations a frame across all plugins, and what does
  not fit waits for the next frame, in order. At most 4096 commands may wait
  and 16 reads be in flight, 4 Mi words each. A refused command is an error in
  the run log and the ones after it still run.
- The same buffer may not be both written and bound twice in one dispatch.
- A run's end drops your buffers; kernels are loaded again with the project.

## Engine plugins

An engine plugin adds its own Bevy resources and systems to the game world
rather than answering ops. It is a crate, not a library: a project that
installs one gets its own runtime, the stock one with the crate linked in.

```sh
blockloom-shell --no-state --eval 'plugin-new path=./ticker id=com.example.ticker template=engine'
cd ticker
./build.sh          # cargo test in engine/, then plugin-seal
```

The manifest's tier is `adapter` and `runtime.adapter` names the crate
(`crate_dir`, here `engine/`) and the engine build it was written for. The
crate asks for `blockloom-engine` at that version and `bevy` at the engine's
exact version without default features (Bevy's derives look for `bevy` in
your own manifest). Implement `BlockloomModule` and name it with
`export_module!`:

```rust
use blockloom_engine::prelude::*;
use blockloom_engine::SimulationSet;

struct Ticker;
impl BlockloomModule for Ticker {
    fn name(&self) -> &'static str { "ticker" }
    fn build(&self, app: &mut App) {
        app.init_resource::<Ticks>()
            .add_systems(FixedUpdate, count.in_set(SimulationSet));
    }
}
export_module!(Ticker);
```

The facade gives you the engine's Bevy, `blockloom_core`, `RunState` (is a
run live or paused), `SceneDocument` (the open scene's settings),
`WorldRebuilt` (drop run state when it arrives), `SimulationSet`,
`PendingEffects` and `say`. Keep run state in your own resources and reset it
on `WorldRebuilt`, as the built-in wind module does.

A module that hosts an SDK `Plugin` registers it with `link_plugin` from
`link`, and calls `self.link()` from `build`. Hosts that run plugins without a
world, such as the LAN guest view, call only `link`.

An engine plugin can build on another one. List it under `dependencies` in
`plugin.json`, and name its crate by version in `Cargo.toml`:

```json
"dependencies": {"com.blockworked.voxel": "^0.8"}
```

```toml
blockloom-voxel = "0.9.0"
```

The project's runtime links both. With VOXEL, implement `WorldDriver` and call
`blockloom_voxel::driver::register` from your module's `link` to run your own
game on its world. Only one plugin in a runtime may use `export_plugin!`, and
VOXEL does: define your entry with `linked_plugin!`.

A game can be played together on Loom. Turn on the project's multiplayer
setting, call `export_room!()` beside `export_module!`, and exchange text with
the other players through `blockloom_engine::room`:

```rust
use blockloom_engine::room::{self, Event};

if let Some(seat) = room::seat() {
    for event in room::events() {
        match event {
            Event::Roster(seats) => greet(seats),
            Event::Data { from, text } => read(from, &text),
            Event::Chat { from, text } => show(from, &text),
            Event::Save => room::checkpoint(progress()),
        }
    }
    // Seat 0 hosts: what it sends reaches everyone, and guests reach only it.
    if room::ready() {
        room::send(if seat == 0 { world() } else { inputs() });
    }
}
```

Everyone runs the whole game, so decide what the host is in charge of. Check
every value you read: a guest can send anything. `room::take_saved` has the
checkpoint this player last left with. Outside a room `seat` is `None`.

After `plugin-install`, the Plugin Manager's Engine plugins section (or
`build-project-runtime`) builds the project's runtime into
`.blockloom/runtime/bin/`; Play refuses until it is built and again whenever a
package changes. From an install this takes seconds: the engine is already
compiled. From a source checkout the first build compiles the engine and takes
minutes. A package installed from anywhere but a `path:` folder
must be trusted first, at its exact content: it runs with the editor's own
access. A game build for the computer you build on ships that runtime as its
player. A build for the other of Windows and Linux links your crate against
that desktop's engine, which the Build dialog downloads the first time. A
macOS build with engine plugins needs a Mac. The engine API can change between
builds, so use the same engine version for every player.

An [Android export](android-play.md#build-a-custom-player) compiles the
project's engine plugins for each selected ABI. The installed editor
runs its bundled Cargo offline using the kit's sources and dependencies.
Enable multiplayer in the project before exporting to include the network
transport. The stock dedicated server rejects engine plugins. A web build
with engine plugins requires a matching Blockloom source checkout and
`wasm-bindgen`.

For desktop builds the installed editor links plugins directly against
its engine kit (`engine/` beside the editor).
Each crate is compiled with rustc against the engine's own compiled crates, so
a plugin crate can depend only on the project's other engine plugins and on
crates the engine itself uses (Bevy, serde, glam and the rest of the engine's
`Cargo.lock`, at the engine's versions and features), and can't have a build
script. `plugin-new` writes
`engine/.cargo/config.toml` pointing your crate at this machine's engine, so
`cargo test` in `engine/` works; it is local and never packaged.

## Isolation, limits and reload

- A portable call is limited by fuel from `call_limit_ms`; a trap or an
  overrun stops the module, which loads fresh at the next call.
- A native library runs in the host's process. Set
  `BLOCKLOOM_PLUGIN_ISOLATION=process` to host native libraries in
  `blockloom-plugin-worker` instead (`all` hosts portable modules there as
  well). A call over its wall-clock limit or a worker that dies stops that
  module and the game carries on. The worker binary sits beside the editor
  (`BLOCKLOOM_PLUGIN_WORKER` names another).
- Reloading a changed package during a session: a portable module is saved
  (`world.save`), replaced and restored (`world.restore`); a native change
  needs a restart of the run.

## Test

Add `blockloom-plugin-sdk` with the `testing` feature as a dev-dependency:

```rust
use blockloom_plugin_sdk::{harness, json};

#[test]
fn bumps() {
    let plugin = harness!(Counter).unwrap();           // or harness!(Counter, [Capability::ProjectStorage])
    assert_eq!(plugin.call("bump", json!({"by": 2})).unwrap()["count"], 2);
    assert!(plugin.logs().is_empty());
}
```

The harness runs the plugin in-process through the host's own loader, with
memory stores and the default services, so errors, logs and statuses behave
as in a real run. It does not run a world: effects come back in the answer for
you to assert on.

For the package itself, `plugin-inspect` verifies a folder (hashes, schemas,
capabilities) and `plugin-check` audits a project's plugins. A project's
plugin commands are shell and MCP tools as `plugin-id/name`.

## Publish

`plugin-seal` then `plugin-publish path=<package> registry=<folder>` writes an
archive and an index entry into a registry folder; serve that folder over
HTTPS and add it with `plugin-registry`. Installs check each archive's hash
against the index.

For the Blockworked Community catalog, upload the sealed `.zip` on the
Community site (`/submit/plugin`); reviewed releases appear in the Plugins
dialog's Browse page and resolve through the default `blockworked` registry
at `https://community.blockworked.com/api/catalog/v1/plugins`. The Community
server checks the manifest and files, stores the archive by hash and serves
the same `index.json` registry view.

Pushing `plugins/voxel/**` to `master` runs the `Deploy voxel plugin`
workflow, which seals, packs and deploys the voxel plugin to that catalog
under the official Blockworked account. Bump the version in
`plugins/voxel/package/plugin.json` before pushing: the same version and
bytes is a no-op, different bytes under an existing version fail. The
workflow uses the repository secret `BLOCKWORKED_CATALOG_TOKEN`, matching
the Community Worker's `PLUGIN_DEPLOY_TOKEN` secret.
