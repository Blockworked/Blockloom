# Plugins

The plugin platform: api, host, SDK, modules, blocks, scene tools, services, engine plugins and the voxel plugin. Split out of `CLAUDE.md`; the index there lists every page.

## Web ray tracing

Engine plugins can insert a `WebRayGrid` resource for packed terrain without
CPU mesh positions: a block volume near the camera, including color and
emission. Refresh it when the camera moves out of it or the world changes, and
remove it when tracing stops.

## Web asset declarations

A plugin may declare `"web_assets": {"shared": ["assets/textures"]}`
in its package manifest. The declaration promises that all other media it
reads are literal paths or resource IDs in the current scene's records.
List any cross-scene and computed paths as files or directory roots.
The directories may be absent in some projects. An empty list makes the
same promise with no extra shared paths. Omit the declaration when the
plugin cannot make that guarantee. Older or undeclared plugins keep all
media in the opening pack. Global records and shared documents always
count as startup dependencies. The declaration grants no file access.

## Plugins

Design: `docs/plugin-system-and-voxel-plan.md`; decisions, measurements and
deviations of the first implementation: `docs/plugin-adr-0001.md`.

- **`blockloom-plugin-api`** has no UI, Bevy or I/O: `manifest.rs`
  (`plugin.json`, tiers, capabilities, per-target runtime entries), `schema.rs`
  (component/resource/block/command/hook schemas, field validation,
  migrations), `record.rs` (`PluginRecord`), `abi.rs` (the C ABI v1) and `id.rs`.
  `blockloom-core` depends on this crate and never on the host, which has
  libloading and git and must not reach the wasm build. Bump
  `versions::PLUGIN_ABI` only when `abi.rs` changes.
- **`blockloom-plugin-host`** is everything that touches disk or code:
  `package` (verify, seal, zip), `source` (`path:`, `archive:`, `git:url#commit`,
  `registry:`), `registry` (folder registries), `cache` (immutable shared
  cache), `lock` (`plugins.json`, `plugins.lock`, `plugins.local.json`,
  `.blockloom/plugin-history`), `resolver`, `install` (plan/apply/rollback),
  `active` (what a project loads, record audit, migrations, ship plan),
  `hooks`, `lifecycle` and `native` (library loader, capability gate).
- **Data**: a plugin's data is an opaque `PluginRecord` in the document, either
  `ActorComponent::Plugin` on an actor or `Project.plugin_resources`. Core never
  reads a payload, so a missing, newer or broken plugin loses nothing on open
  and save. `ActivePlugins::audit` classifies each record, and
  `commands::plugins::preflight` refuses Play and Build while one that is not
  `editor_only` has no working plugin, naming the record and the fix. A
  migration (`plugin-migrate`) is all records or none and snapshots first.
- **Commands** live in `blockloom-app/src/commands/plugins.rs`: install, remove,
  update, pin, sync, rollback, registry, gc, seal, publish, migrate, check,
  list, catalog, plus `add_plugin_component`, `set_plugin_component`,
  `set_plugin_resource`, `plugin_inspect` (verify a folder and say what it is)
  and `plugin_call`. Package changes are transactions on
  `plugins.json` and `plugins.lock` only. A command a plugin declares is run as
  `plugin-id/name key=value` in the shell (`Action::Plugin`, forwarded as
  `plugin_call`) and through the MCP `plugin-call` tool. A command's action is
  `add_component`, `set_field`, `set_resource`, `set_resource_field` or
  `module`. `StateDto.plugins` is the snapshot slot.
- **Adapter checks**. A schema can opt in with `"preflight": ["world"]`,
  naming resource IDs. When one of those resources exists,
  `commands/adapter_check.rs` obtains the same trusted host player used
  by Play and asks the adapter to check its own project resources. The
  request includes the requested target triple. The child gets asset
  reads only with the declared project storage capability. Its
  `editor.check` must acknowledge `{"valid":true}` within 20 seconds.
  VOXEL uses the same `project_world` loader as world startup, without
  opening a checkpoint, ticking, generating meshes or installing bodies.
  A data-defined solid also makes bad edit lines fatal on a nonpersistent
  world. Other nonpersistent edit lists keep their legacy warnings.
- **Editor queries**. An adapter can declare `editor_queries`, a list of
  its module command names. The editor validates the arguments against
  the schema and resolves the operation from that command. It checks
  engine trust and selects the project player under the project lock.
  It releases the lock before asking the player for a result. Each
  invocation loads a fresh linked module. The adapter receives its own
  current resources in `$project` and can read assets if it declared
  project storage. No storage or player saves are mounted. This limits
  host services. Native engine plugins still run with full user access.
  The editor checks both the plugin and operation on the reply and limits
  it to 16 MiB. VOXEL uses this for world generation and stamp previews.
  A query with project storage can also call the host service
  `references.read` with a `path` under `references/` and `as` set to
  `text` or `pixels`. The host decodes the picture. A running game has no
  such service. A query may take 90 seconds, so GPUI asks for proposals
  off its command thread and the project stays editable.
  A panel can name a typed asset widget with
  `{"kind":"asset","resource":"world","field":"block_set"}`.
- **Applying a preview**. An editor query command can declare
  `editor_output`. The `create_text` kind names one asset folder and a
  block document extension. Its text argument `name` supplies the file
  stem. With `"private": true` the folder lies beside `assets`, where no
  build or project archive reads. A `record` with its own `folder` and
  `extension` is always private. The query returns it as `record`, and the
  host creates both files or neither. The `append_lines` kind names a resource and text list field
  belonging to the same plugin. Return `output` as a string or array of
  strings respectively. A null output gives a preview with no action.
  The host supplies a `review` object covering the destination, normalized
  request, package hash, plugin resources and complete response.
  `plugin_apply_output` takes the same command and arguments plus that
  review as `expected`. It reruns the query in a fresh player, checks
  the review, then rechecks the request under the project lock before
  using the new output. Create refuses an existing path or redirected
  folder. Append validates the resulting resource and uses one project
  undo step. Both require a stopped game.
- **Catalog and plugins panel**: every project can reach the Blockworked
  Community plugin catalog as the `blockworked` registry
  (`https://community.blockworked.com/api/catalog/v1/plugins`,
  `BLOCKLOOM_PLUGIN_CATALOG` overrides it). The Community Worker lists
  approved plugin releases, serves verified archives and a standard
  `index.json` registry view, so catalog installs use the same resolver,
  hashes, lock and cache as every other registry. `plugin_catalog` returns
  searchable entries with compatibility and installed/update state. The GPUI
  Plugins dialog opens on Browse, with Installed, Panels, Project data and
  Developer pages; raw folder/archive/git/registry sources and diagnostics
  live under Developer. Opening or importing a project runs `auto_sync` to
  fetch locked plugins into the cache without changing their pinned versions
  or hashes.
- **Project import and export**: the Dashboard's Import a game accepts a
  `.blockloom` export, a project folder, or a `.zip` of a project folder. Folder
  and zip imports copy assets, scenes and plugin files into a new project
  folder (fresh project id, transient runtime/lock state excluded) and sync
  declared or locked plugins. Export writes either the legacy single
  `.blockloom` document or a `.zip` of the project folder.
- **Builds**: a pack that carries plugins is `PACK_VERSION` 2 (without them it
  is still written as 1), each plugin's `plugin.json` and shipped files go to
  `game/plugins/<id>/`, and stock Android builds accept portable code. A web
  build ships portable ones (the page's mounted files hold `plugins/<id>/`,
  `Launch::Web` sends the same `Plugins` loadout for target
  `wasm32-unknown-unknown`, and `blockloom_plugin_host::files::set_reader` points
  package reads at `vfs`); a code plugin with no portable module is refused for
  web by the ship plan. The desktop player hosts that code: `Launch::Player` hands the world
  an `EditorMessage::Plugins` before `Start`, built by
  `plugins::shipped_loadout` from the pack's `PackedPlugin`s through
  `blockloom_plugin_host::shipped` (`Package::load_shipped` checks the manifest
  against the pack's content hash and each shipped file against its declared
  hash; a missing or altered file, or no artifact for the target, stops the
  game with the reasons, since it must not run without its plugin). A Build
  accepts plugin blocks the world can run itself (`block_runs_in_world`: a
  module-op statement or reporter, any hat) and refuses a statement whose
  command runs in the editor. Plugin blocks compile too (see below), so a
  build keeps native logic.
- **Native modules** load in the editor on a command's first use
  (`commands::plugins::Modules` on `OpenProject`, keyed by package hash, dropped
  when the package changes or the project closes): a `module` command action
  calls `NativeModule::call_json`, the module's logs go to the run log, and a
  panic is an error, not a crash. A module may be called from any thread but
  one at a time, hence the `Mutex`.
- **Portable modules** (`runtime.portable`, `blockloom-plugin-host/src/portable.rs`,
  contract in `blockloom-plugin-api/src/wasm.rs`) run a `.wasm` through wasmi
  with portable dispatch: one capped memory, only the `blockloom.log`/`call`
  imports, and `call_limit_ms * FUEL_PER_MS` fuel per call. A call that runs out
  or traps stops the module and `Modules::get` loads a fresh one next time.
  `Modules` holds a `Module::{Native, Portable}`; a plugin with a native library
  for the target uses it, else its portable module. Editor only so far.
- **Plugin statement blocks**: the document holds one generic
  `InstructionKind::PluginBlock { plugin, block, args }` (args in the block
  schema's slot order, `FieldId::PluginArg(i)`), compiled to
  `Action::PluginCall` and run by the VM as `Effect::PluginCall`, whole numbers
  as JSON integers. The world forwards it as `RuntimeMessage::PluginCall`, and
  the editor runs it (`commands::plugins::run_block`: slots named by the schema,
  an `actor` argument filled from the running actor, an actor slot's name
  resolved to an id, then the same `plugin_call` path). Codegen emits it as
  `Act::PluginCall` (slots read into `let`s in order, then one host act; over
  the logic ABI as `ACT_PLUGIN_CALL` with the slots as a JSON array in `c`,
  whole numbers as integers, which `logic.rs` turns back into the same
  `Effect::PluginCall`), and `preflight` stops Play on a
  block no installed plugin provides or whose slot count changed. A Build is
  refused for a statement whose command runs in the editor, since a built game
  has none (module-op blocks ship, see Builds). `plugin-run-block` runs one from the shell and MCP, and the snapshot's
  `plugins.blocks` lists every available block. The native GPUI editor
  (`blockloom-gpui/src/palette/plugins.rs`) builds event hats, statements and
  reporters from those schemas. The canvas hides reporter selectors and
  presents arguments in label order. Commands restore the selectors and
  translate nested edit and drag paths back to schema order.
- **Plugin code in the game world** (`blockloom-runtime/src/plugins.rs`,
  `blockloom-plugin-host/src/world.rs`, `blockloom-plugin-api/src/loadout.rs`).
  Play sends `EditorMessage::Plugins { loadout }` between `Load` and `Start`
  (`PROTOCOL_VERSION` 26): per plugin its code runtime, hooks and the blocks
  whose commands are module ops (`ActivePlugins::loadout`). `world::begin_run`
  opens each module (`WorldPlugins::load`) and calls `world.start` with the
  plugin's records and resources; `end_run` calls `world.stop` and drops them,
  so a module lives exactly as long as a run. Hooks are named by a `Stage`
  (`Input`, `PreSimulation`, `FixedSimulation`, `EffectApplication`,
  `PostPhysics` in the fixed step, `RenderExtraction` and `Presentation` per
  frame), ordered by their `before`/`after`, and called once per stage as op
  `hook.<name>` with `{stage, hook, tick, dt}`; a paused world skips the fixed
  stages. A module answers `{"effects": [...]}` of `say`, `broadcast` and
  `error`, which the world applies in order - a plugin never touches the
  world itself. An `Unsupported` answer means "nothing to do" (once, as an
  error, for a hook). A faulted portable module is dropped for the rest of the
  run. A plugin block whose command is a module op runs in the world
  (`plugins::run_block`); any other still goes to the editor as
  `RuntimeMessage::PluginCall`. The runtime's `plugins` feature (default) pulls
  in the host crate, which builds for wasm32 without `libloading` (a browser
  has no native libraries; the portable executor is wasmi running inside the
  player's wasm). The web player is built with `--features plugins`; Android
  builds without it and ignores the loadout.
  `plugins/examples/tally` answers `world.stop` with a final tally line.
  A plugin whose manifest says `editor.preview` is also hosted while nothing
  plays (`plugins::preview`, 3D only): the world opens it on `Load`, `Plugins`
  and the end of a run, starts it with `preview: true` and draws what it
  answers, but runs no hooks or blocks and drops `say`s. The module is kept
  while its loadout and records are unchanged and started over when they
  change; Play replaces it with the run's own. The editor resends the loadout
  with every idle sync, so installing or removing a plugin updates the view.
- **Plugin reporters and hats** are generic like the statement. A reporter is
  the value `Op::Ext("PluginRead")` (`value::PLUGIN_READ`) with args `[plugin,
  block, ...slots]`; its operator calls `sense::plugin_read`, which asks a
  thread-local reader that the world installs while a run has modules open
  (`plugins::begin`/`end`). The editor has none, so there a reporter errors
  with "only answers while the game is running". `plugins::read` turns the
  slots into JSON by the schema (an actor slot's name into its id), calls the
  block's module op as the asking actor (`sense::current_actor`) and takes the
  answer's `value` as the schema's `returns` type; a mismatch is an error.
  `WorldPlugins::read` remembers answers per module until the module is called
  for anything else or a frame starts (`forget_reads`, from the Input and
  Presentation stages). A read should only answer: one that acts is
  reported as an error, but its effects (redrawn tiles above all) still reach
  the world, since the module has already done them, and its answer is not
  remembered. `WorldPlugins::query` treats effects the same way. A hat is
  `InstructionKind::WhenPlugin { plugin, block, event, args }`, compiled to
  `Trigger::Plugin` and started by `Event::Plugin { plugin, event, args, actor
  }`, which a module raises with an `event` effect (`{name, actor?, args}`).
  Hat slots are literal text, blank for any, and match as text or as numbers.
  Both compile: a reporter is the generic sensing read (`sense(h, &me,
  "PluginRead", ..)`, answered by the host's `ext_operator`, so the world's
  installed reader answers it exactly as for the VM), and a hat is an
  `Entry` whose `detail` is `plugin_detail` (plugin, event and slots joined by
  U+001F), started by `fire("Plugin", actor, detail, "")` - with an actor only
  that actor's strand, without one every copy's - and matched as the VM does
  (`plugin_hat_matches`). `tests/codegen.rs` holds statement, reporter and hat
  against the VM line for line. A script
  reaches the same three through the script ABI:
  `Actor::plugin_call(plugin, block, &[PluginArg])` is `ACT_PLUGIN_CALL`
  (`c` = slots as JSON), run like the VM's `Effect::PluginCall` (scripts,
  systems and the VM all apply engine effects through
  `world::vm::apply_engine_effect`), `plugin_number`/`plugin_text` are `READ_PLUGIN`/
  `TEXT_PLUGIN` (`a` = plugin, `b` = block, U+001F, slots as JSON; answered by
  the thread's plugin reader, failures go to the run log), and `Event::Plugin`
  is `EVENT_PLUGIN` (subject the event, detail plugin then slot texts joined
  by U+001F), sent to every script or only the actor the event names.
  `Project::plugin_blocks` reports all three shapes (`PluginBlockShape`) so
  `preflight` checks each one (kind, slot count, and that a reporter's command
  is a module op), and a Build is refused only for a statement whose command
  runs in the editor. In the
  palette the operator `PluginRead` has a `layout` and `result` that are
  functions of the value, and the `WhenPlugin` header's `head` uses text pieces
  with an `index` (both blockstitch features). `plugins/examples/tally` has
  "tally of" and "when tally changes" blocks; its `add` raises `changed` once
  a run hosts it.
- **Plugin SDK** (`blockloom-plugin-sdk`): a plugin author implements `Plugin`
  (`start`, then `call` over bytes or `call_json` over `serde_json::Value`) and
  names it with `export_plugin!`. The macro expands to the C entry symbol on a
  desktop target and to the portable module's four exports on
  `wasm32-unknown-unknown`, so one source builds as a `cdylib` or a `.wasm`
  with no pointers in sight. `Host` gives `log` and `call` (host services); an
  `Error` carries the `Status` the host sees and is logged. A panic is caught
  on native and answers `Panicked`; on wasm a panic hook logs it before the
  module traps. `NativeModule::from_entry` starts a plugin's entry function
  in-process, which is how the SDK's tests (`blockloom-plugin-sdk/tests`) and
  `plugins/examples/tally` run the real ABI without a library on disk. The
  tally example's package source is `plugins/examples/tally/package`; `just
  example-plugin` stages and seals it with its wasm into `target/plugins/`.
  A change to `abi.rs` or `wasm.rs` goes through the SDK too.
- **Schema-generated inspectors**
  `plugin_list` and the state snapshot's `plugins.types` list every component
  and resource type (`name`, `displayName`, `kind`, `version`, `fields`,
  `defaults`), built by `types_json` from the installed schemas. Edits go through
  `set_plugin_component` and `set_plugin_resource` for validation and undo.
  Drawing hints are declarative and never touch a payload: a field's `ui`
  (`label`, `widget` of `slider` for a bounded int/number or `multiline` for
  text, `unit`, `step`, `visible_when` of `{field, equals | not_equals}` or
  truthy) and a component's `inspector.groups` (`label`, `fields`, `collapsed`).
  `check_ui` in `schema.rs` refuses a hint that names a missing field, suits the
  wrong type, or draws a field twice; the form draws ungrouped fields first,
  then each group under a foldable heading, and hides a row while its
  `visible_when` fails (the value stays in the record).
- **Plugin panels** (`Contributions::panels`): a
  package's `panels` list a name, title and items - `text`, `resource` (a
  form over one of its resources, written through
  `set_plugin_resource`) and `command` (a form over the command's arguments and
  a button that runs `plugin_call`) and `graph` (a node canvas over an opaque
  resource field holding a `GraphDef`, with the package's `nodes` as its
  catalogue; GPUI only, `blockloom-gpui/src/plugins/graphs.rs` over
  `blockloom-node-canvas`, saved like the resource form). `check_definition`
  refuses an unknown resource or command, and a graph over a field that is
  missing or not opaque, or in a package with no nodes. The snapshot's `plugins.panels` carries each panel with
  its owner, the commands its buttons run and, for a panel with a graph, the
  owner's nodes; each panel is a dock tab
  (bottom by default) like the built-in panels.
  In the GPUI editor (`blockloom-gpui/src/plugins/panels.rs`), a command whose
  answer carries a `picture` (`width`, `height`, each 1 to 1024, and `rgb`, six
  hex digits a pixel, rows top down) has it drawn under its Run button until
  the next answer. For diagrams and cell maps, set `picture.sampling` to
  `nearest`. GPUI repeats the samples up to the same 1024-pixel limit
  before fitting the form. Omit it for ordinary pictures.
  A `module` command run from the editor has no running
  world, so `plugin_call` also hands it the plugin's own resources as
  `$project.resources` and, when the open scene has any, its components as
  `$project.records`, both shaped as `world.start` takes them; no argument
  name can start with `$`. An answer with `nodes` (cards, each with an `id`, `type`,
  optional `label`, `family`, `fields` of `name`, `path` and `value`, and
  `inputs` of `port` and `from` or `missing`, plus an optional `problem`) is
  drawn as a node board (`blockloom-gpui/src/node_canvas.rs` places, culls and
  hit-tests; `plugins/board.rs` draws): drag to pan, Ctrl or Cmd and scroll to
  zoom, Zoom in, Zoom out and Fit buttons, and the selected card listed below
  with Go buttons to the cards wired into it. A new answer keeps the view and
  the selected card by id. An answer may add `edit` (`command`, `file`, and optionally `expose`): the
  selected card's values become boxes, and Set values calls that command once
  per changed box with `text` (the draft so far), `file`, `path` and `value`.
  Its answers carry the new `text`, which the board keeps as an unsaved draft
  with Undo, Discard draft and Save draft (`write_text_asset` over `file`),
  and unpaired items of the same plugin get a sibling draft as their empty
  `text` argument. With `expose`, each number on the selected card has an Expose
  button that calls that command with `path` and a fresh `name`; an answer's
  `parameters` (`name`, `path`, `value`, `unit`) are boxes above the card
  that Set parameters sets the same way. The voxel plugin's World generation panel uses
  these to draw a `.blockgen` preview and its graph.
  A command item with `preview_of` names another command on its panel.
  Each command must occur once, run a module and take a matching asset
  `file` and a `text` field. Both forms use explicit input. The board
  can also submit its draft to the preview while keeping the form intact.
  Both replies report `source` with `kind` set to `text` or to `file` with
  the resolved `file`. File outlines include the original `source_text`
  for guarded saves. Pictures include a `view`, an inclusive `bounds`
  label, a numeric `seed` and a `generator` string. The GPUI host checks
  the project, panel, latest request, form version and any draft revision
  before displaying a reply.
- **Plugin scene tools** (`ToolSchema`, `Contributions::tools`): a package's
  `tools` name a `cast` module op, a `reach`, a `command`, that command's `args`
  (`$hit.cell.0` reads the cast's answer, `$option.name` an option, anything
  else is text) and typed `options`. `check_definition` refuses an unknown
  command, argument or option. The snapshot's `plugins.tools` lists them and the
  scene view's toolbar gets a toggle per tool in 3D, with options per tool.
  A `choice` with a `source` takes its list from the plugin: when a preview
  starts, the world asks each module's `choices` op (`{source: [values]}`) and
  sends `RuntimeMessage::PluginChoices` (`PROTOCOL_VERSION` 40), kept as the
  snapshot's `plugins.choices`; `options` stay the fallback and any text
  validates (the voxel material fields list the project's blocks this way).
  `SceneTool::Plugin` plus `SceneView::plugin_tool` (`PluginToolView`: plugin,
  tool, cast op, reach, outline, drag, option values; `PROTOCOL_VERSION` 28) tell the world
  which tool is out. A left click casts the pointer ray through the hosted
  preview module (`plugins::tool_click`, `WorldPlugins::query`: `{x y z dx dy dz
  reach}` in, `{hit, ...}` out, read only) and a hit goes back as
  `RuntimeMessage::PluginTool`; the editor resolves the arguments
  (`ToolSchema::resolve_args`) and runs the command (`commands::plugins::run_tool`,
  `plugin-run-tool` in the shell and MCP), one undo step, which reloads the
  world and so redraws the preview. A tool with `drag` paints a stroke: the
  button down casts every pointer move (`plugins::tool_stroke`, a cell once per
  stroke) and the release sends all the hits as one `PluginTool`, which
  `run_tool` runs batched as a single undo step (Escape or losing focus drops
  it). A tool with `outline` (a `$`-less path into the cast's answer holding
  `[x0 y0 z0 x1 y1 z1]`, read by `schema::box_at`) gets a gizmo box under the
  pointer that follows the hover cast (`plugins::tool_outline`,
  `edit::follow_plugin_tool`). The voxel tools use both.
- **Mesh service** (`blockloom-plugin-api/src/mesh.rs`, `blockloom-runtime/src/
  plugin_meshes.rs`): a module answers with `{"effect": "mesh", name,
  positions, normals, colors, indices, origin, emission, roughness, collider}`
  (flat arrays, so any tier builds one) or `{"effect": "remove_mesh", name}`.
  The host checks the whole `MeshSubmission`, including matching attribute
  lengths, indices in range, finite values and at most `MAX_VERTICES`.
  `MeshSubmission` wraps the same flat payload with an optional
  `tile_texture` flag. This gives a single texture repeating UVs and nearest
  magnification while other uses of the same file keep their own sampler.
  At `world.start`, `preload_tiles` requests repeating images for surfaces
  that first appear later. See [plugin texture sampling](rendering.md#plugin-texture-sampling).
  `blend` (opaque, cutout as `AlphaMode::Mask(0.5)`, translucent or guide as `Blend`)
  picks the alpha mode, and `texture_layers` plus a `layers` index per vertex
  draw through `plugin_arrays.rs` (an `ArrayMaterial`: the layer rides
  `UV_1`, the array is filled once every source image settles, at the
  maximum width and height across sources, with missing layers white.
  In forward rendering, optional `lighting_texels` on a texture array
  sets lighting samples per UV tile along each axis. Zero or omitted keeps
  continuous lighting. The grid follows the surface as it moves and rotates.
  Stacks above 256 MiB scale down and log a warning. Filling touches every
  `ArrayMaterial` on that array so each is prepared again, since a material
  made while the array was white would keep drawing flat vertex colors; the
  shader has its own depth-only prepass entry for cutout holes and shadows;
  `opaque_and_cutout_faces_show_the_filled_array` renders both on lavapipe).
  Use `"blend":"guide"` for unlit depth-tested overlays without cast shadows.
  Send them as separate visual CPU meshes without bodies or texture arrays.
  `plugins::apply` queues a `MeshOp` on `engine.plugins.meshes` (a 2D game
  reports that only 3D can show one) and `plugin_meshes::sync` (Update, 3D)
  carries them out with one root per (plugin, name) with `Mesh3d`, a standard
  material shared by roughness and emission (vertex colors multiply the base),
  and a fixed trimesh collider when `collider` is set. A same-named mesh
  replaces the old entity. `mesh_visibility` changes drawing and retains the
  collider, including on replacement; `plugins::end` queues `Clear`. These are not
  actors: no batching, LOD or occlusion. A `body` with `kinematic: true` makes
  a moving mesh of any collider kind (a trimesh included) that only the
  plugin moves, with `{"effect": "mesh_pose", name, position, rotation,
  velocity, angular_velocity}` (`MeshPose::check`: finite, unit rotation); a
  pose for a mesh that is not kinematic is ignored. Poses land in the fixed
  step they were made in (`plugin_meshes::apply_poses`), before the motor, and
  only poses for meshes not spawned yet wait for `sync`. Such a mesh carries a
  `PluginBody` (`plugin:<plugin>/<name>`), which `queries.rs` reports as the
  collider's body, so a character standing on it takes it as its support and
  `motor.rs` carries it by the motion of the contact point, turning and all
  (`carry_through`). Dynamic bodies also carry `PluginBody`, and only
  kinematic bodies accept `mesh_pose`. Kinematic meshes share actor pose
  interpolation. Mesh readback uses the settled pose. Steps over five metres
  reset the blend. An engine plugin can deliver its actor effects after
  `FixedPluginStep` and before `apply_common` to move a rider in the same tick.
  `apply_common` there names every step that reads the tick's effects, so the
  interface, saves, verbs and spawns see them too.

  A moving CPU mesh can declare up to 128 `material_groups`. Each group
  consumes the next `vertices` vertices and `indices` triangle indices,
  with its own optional `emission`, `blend`, `texture`, `tile_texture`
  or `array: true` for the shared texture array. Indices are global and
  must stay inside their group's vertex range. The groups together cover
  both buffers exactly. UV and layer streams stay aligned across groups.
  The first group draws on the root. The rest inherit its transform and
  visibility. All groups share the body's one collider and lifetime.
  The native game, instances and LAN guest share the draw code in
  `plugin_meshes/draw.rs`. With no groups the whole mesh draws as before.

  A mesh with `member: {incarnation, shape_revision, grid_origin?, sockets?,
  center_of_mass?}` is a stable plugin member. A later mesh with the same name
  and incarnation keeps the solver entity, collider attachment and joints; a
  higher `shape_revision` replaces its collider in place, a lower revision is
  ignored, and a new incarnation replaces the body and drops old joints.
  An explicit `center_of_mass` is applied to the dynamic body's mass
  properties, shifting the principal inertia to that body-frame point.
  `collider_kind: "compound"` builds one body from `collider_boxes` (centres
  and positive half extents) and optional `MeshSubmission.collider_hulls`.
  Each hull is a list of 4 to 32 finite body-frame XYZ points spanning
  three dimensions. A mesh may supply up to 4096 hulls. The native runtime
  builds each convex piece separately and keeps the previous member if
  collider construction fails. This needs a player with hull support.
  `mesh_joint` installs or updates a fixed joint, hinge or slider between
  member sockets. Both ends carry `body`, `socket`, `incarnation` and
  `shape_revision`. Optional limits and motor targets use degrees for
  hinges and world units for sliders. Velocity uses those units per second.
  `remove_mesh_joint` drops the joint.
  `plugin_joints` applies joint effects at the fixed boundary, updates a
  joint in place for motor changes, preserves it across shape-only edits and
  after `PhysicsSet::Writeback` publishes `{position, speed, force, torque}`
  and endpoint revisions to `world.mesh_joint`. A missing member waits up to
  600 fixed ticks; a newer set, removal, replacement or expiry cancels the
  old job so a stale endpoint cannot bind a late or reused member identity.

  One continuous portal can link two whole members. Place the two sockets
  together in the opening and keep each member on its own side. On a
  prescribed moving opening, keep both socket paths clear of its rim.
  Hinge speed includes the motion of the frame at the bearing.
  Motor updates keep the route. The host checks each socket's swept path,
  measures both sockets in one frame, wraps hinge travel at 180 degrees
  and sums accepted solver impulses for the fixed tick. Mapped joints
  report `portal_revision` and a hinge's `motor_torque` or slider's
  `motor_force` separately from the locked-axis reactions. A stopped trial
  publishes no pose or load. Plugin bodies cannot cross or draw a clipped
  mesh through it. Detach a spanning joint in a separate tick before
  republishing, splitting, docking or replacing either member. A conflicting
  batch stops Play before the host changes either endpoint. Restart the
  scene because the plugin may already have changed its own state.

  `publish_fixed_poses`
  publishes `world.mesh_pose` with the fixed tick, incarnation, shape revision
  and collider generation before post-physics hooks run. Pilot seats use
  `PilotEffect` (`blockloom-plugin-api/src/pilot.rs`): the host runtime queues
  `PilotOp` effects and `PluginPilots` (`blockloom-runtime/src/pilot.rs`)
  applies mount, dismount and eject at the fixed control boundary before motors
  and the character controller. Mount requires a non-clone host actor with a
  CharacterController, reserves the single active pilot, suspends the
  controller and stops its motor, and follows the member pose in
  `FixedPostUpdate` after solver writeback. Dismount and eject sweep the actor
  capsule through the authoritative query layer (`PhysicsAccess`); a blocked
  voluntary dismount is refused, and a forced eject tries upward fallbacks
  before keeping the last valid pose with its controller restored.
  `world.actor` and `physics.cast` expose the sensed actor fields and
  capsule/box/ball sweeps those checks use.
  On a LAN host, `world.actor.guest_epoch` identifies the current guest
  assignment for a player motor or camera. Zero means vacant. Local
  actors omit it. A pilot lease binds that assignment at mount. The
  plugin checks it before input, dismount and each simulation tick.
  A lost assignment cuts drive power and requests an eject. Runtime
  checks both the lease and member incarnation even for forced exits.
- **Static mesh handoff**. When `world.mesh_display` reports `available`,
  send `mesh_handoff` effects with a plugin-local `group`, `phase` and
  `names` (up to 512 distinct names). Send `hold` before removing the old
  meshes. Optional `stage` calls hide partial replacements. Send `show`
  with the complete list to reveal them together after upload. An empty
  `show` cancels the hold. Repeating `hold` during upload keeps the first
  copy. Use a separate group for each independent set of static meshes.
  Physics changes take effect on their normal fixed steps. The service
  reports pending, shown, cancelled, bypassed and timed out counts.
- **Collider receipts**. `world.mesh_installation` with an empty request gives
  the scene epoch. Submit that epoch as each member's incarnation. With
  `{epoch, group, revision, count}` the service confirms all solid members under
  the exact name or its slash-delimited children. They must share the revision
  and match the requested count. Zero confirms removal. The post-physics
  readback checks the actual shape and generational Rapier handle, including
  an old handle still awaiting retirement. Only changed shapes need checking.
  For a moving body, send its own `incarnation` in addition to the scene
  epoch. A matching single body returns its fixed collider position and
  rotation. A pose update can invalidate a pick without replacing the shape.
  Desktop audio can attach an authored acoustic box to a moving member.
  `mesh_installation::acoustic_pose` reads the installed collider pose on
  the local simulation thread. The tick, entity, incarnation, shape revision
  and collider generation must agree, with no pending change. Rotation
  applies to both the box and its centre offset. A deck can turn a
  reflector into a blocker without a collider rebuild. Missing or
  remote members give no coverage. Audio never requests a mesh rebuild or
  uses the display mesh as evidence of acoustic clearance.
- **Display receipts**. Add `"display":{"count":2,"cover":"section/1"}`
  to a mesh installation request to check the draw independently.
  Count all mesh names, including non-colliders. The optional cover is a
  handoff group that must have retired. A draw must match the incarnation
  and revision. Hidden groups and unprepared material children block the
  receipt. The render cleanup checks vertex and index storage and material
  availability after extraction. Even an empty replacement needs a frame.
  Read `display.status`, `display.count` and `display.frame` separately
  from the fixed-step `ready` and `tick`. An off-camera object can pass
  this upload check. Poll while aiming. The runtime expires checks after
  16 updates and tracks at most 128 groups, 256 surfaces per group and
  2,048 surfaces total per update. An exhausted queue returns `busy`.
- **Voxel plugin** (`plugins/voxel`, `com.blockworked.voxel`, phase 3's first
  slice): a finite world of cubes, SDK-built. Since 0.4.0 it is engine-tier
  only (adapter, no portable module, so desktop builds only): the workspace
  crate keeps its tests, and `just voxel-plugin` stages `package/` with
  `src/` copied under `engine/`, whose standalone manifest builds the same
  sources with the `engine` feature, where `engine::VoxelModule` links the
  plugin's `export_plugin!` entry. Its `world`
  resource (preset `island|caves|flat|empty`, seed, size, voxel size, origin,
  solid, palette colors/emission) is read at `world.start`, its origin measured
  from a Voxel world anchor (`voxel_world`) actor's start when one exists; `grid.rs` holds
  32-cell sections of 16-bit block ids (`Block`, palette-compressed by `section.rs`
  at 0 to 16 bits a cell; `KEEP` 65535 marks an unchanged cell in checkpoints and
  `.blockworld`, older checkpoints say 256) with exact logical bounds and full-height
  32 by 32 columns (air sections unallocated, a boundary edit
  dirties the neighbour), `terrain.rs` generates from hashes of each cell's own
  coordinates (the same seed always gives the same cells, trees and ore
  included), `mesher.rs` is the greedy cube mesher (visible faces only, faces
  across chunk borders ask the grid, each glowing material its own group), and
  `lib.rs` answers every op with the meshes that changed (`chunk/x/y/z`, and
  `.../glow<id>` for emissive ones, whose mesh `emission` is color times the
  palette's intensity) plus `remove_mesh` for ones that went away. Ops `set`,
  `fill`, `sphere`, `generate` (blocks and commands), reporters `get`/`height`,
  and rays in world units (`ray.rs`, a cell-grid walk: `cast` reports the cell,
  the empty cell before it, the face normal and distance; `break` and `place`
  edit along one); edits last for the run. The package schema declares the
  resource, commands and blocks. Choose a material by name or ID.
  The default 64x32x64 island is drawn from the wasm module in
  under a second, inside its 10 s call budget. `surface=smooth` selects the
  CPU density mesher (`smooth.rs`): fixed tetrahedra, shared vertices and
  central-gradient normals across chunk halos. Signed density overrides in
  `grid.rs` are quantized to 1/256 cell; sphere brushes union or carve them,
  saved sphere lines replay them, and rays intersect the same triangles as
  collision (including actual shaped faces). Cube mode remains the default.
  Runtime edits can persist through `save_voxels` or `persistent: true`, using
  player storage and versioned compressed checkpoints. `streamed: true` uses
  bounded section residency around Voxel viewer components (`viewer`, formerly
  `invoker`) or `stream_voxels`, with
  horizontal column radius, vertical radius and a dense-cell byte budget; canonical
  queries and sparse edits survive eviction. A render distance change keeps
  all active viewers. `distances.rs` resolves `simulation_chunks` from the
  preset when it is -1. Otherwise the override sets the horizontal radius.
  Movement checks reserve space within the same page budget. A seam stays
  available for eight stream updates after the last check. An impossible
  sweep returns false and a reason. `voxel_stream_status` exposes it in
  `ranges.movement_limit`. Native streamed solids use `coverage.rs` to track
  submitted and installed revisions by 16-cell mesh tile. A swept region waits
  for every intersecting tile. If previously covered, it can still move
  outside outstanding edit bounds. `tile_status` takes cell coordinates and
  reports the independently checked revisions, tick and queued work. Older
  hosts without the service keep their two-frame section guard and report
  `fixed_readback: false`. `walk_step` checks the next standing cell and
  clearance against the same installed tiles. See `navigate/service.rs`.
  `route: false, blocked: true` stops traversal when a route is cut,
  the search only gets partway, a page is missing or a restored
  collider is still pending. Search
  reads resident cells. Each load or eviction invalidates affected
  walk clusters and lets previously blocked actors try again.
  `regions.rs` coalesces changed cells per tile and checks up to 32
  tiles per post-physics call. `voxel_regions` publishes their bounds
  and revisions after matching collider readback. Without readback,
  delivery follows mesh publication and `installed` is null. The
  `regions` query retains 16 batches. See [voxel edits](../voxel-edits.md).
  These updates leave the actor navigation mesh alone.
  Pending work prioritizes required collision, then
  distance to the nearest viewer. In streamed worlds `member_view.rs`
  changes draw visibility for assemblies and fragments as they cross
  the visual radius or projected diameter (`member_pixels`). Near or
  occupied members protect the connected machine. `hidden_bodies`
  counts suppressed draws. Hosts without a camera leave them visible.
  `gpu_meshing: true` adds GPU vertex
  generation with CPU collision and fallback meshes. `fracture_voxels` detaches
  unsupported six-connected regions into editable bodies, retaining cells
  when fragment budgets are exhausted. Cubic fragments preserve carved
  payloads, facing, paint, analytic shapes and local mass. A single plain
  cube and smooth fragments use a convex hull. Open water stays behind.
  Lift inventory as an assembly. Fracture refuses to discard it. `assembly.rs` (study 037) lifts a box of
  blocks (fluids stay) into a moving assembly, a local grid with its block
  entities and pending ticks, initially a kinematic mesh
  (`assembly/<id>`): `assemble`, `assembly_motion` (m/s and degrees/s about
  up, integrated in `hook.tick` with its `dt`, each step a `mesh_pose`),
  `assembly_place`, `assembly_set` (local cells, one just outside grows the
  grid), `assembly_cast`, `assemblies`, and `dock`, which snaps to the
  nearest quarter turn and writes every block, carved cell, part, fluid and
  block entity back or none (it refuses when any would land on a solid or
  carved cell or outside the world). Extraction, growth and docking keep
  carved masks, parts and settled fluid, turn subcell masks with the dock
  rotation, keep cosmetic tints and plain densities, and respect signed bounds
  and origin shifts. `edit/transfer.rs` runs terrain admission before moving
  owned cells, including capacity for scheduled updates. It publishes only
  affected pages alongside the body change. Unloaded cells, fluid, inventories
  and occupied destinations block docking. A member tilted more than 10
  degrees must be levelled first. Pass a member's `version` as `expected` on
  an edit, split or dock. Add `expected_pose` to reject a pose change too.
  `assembly_trip` moves a kinematic assembly by a world offset and yaw
  over a fixed time with an optional return. Checkpoint v7 saves both
  the initial pose and the trip clock and verifies the current pose and
  velocities on restore. A fresh motion, placement or authority change
  cancels the trip. Stop before splitting, docking or starting a second trip.
  Checkpoint admission verifies member and joint IDs, local grids, bearing
  cells, inventories, poses, deadlines and the resulting mesh before replacing
  any live members. Saved numeric block IDs still have to mean the same state,
  model and inventory. Changing a color alone remains compatible.
  When the live bodies or joints alone would let the next ID go backwards,
  checkpoint v9 records all three counters in `next_ids` (assembly, joint
  and fragment). Its `payload_version` keeps the v3 to v8 data checks.
  Startup, load and restore refuse missing, overlapping or out-of-range
  counters. Older saves can reserve only the IDs implied by live objects.
  After the first pilot mounts, v10 also records `next_lease`. It keeps
  v9's counters and the underlying payload version. Restore and load
  keep the larger lease counter. The saved copy switches every motor on
  the pilot's seat off and preserves tuning, other drives and body motion.
  An active pilot and lease are never serialized.
  A generator that uses selection stamps writes v11 with those counters
  and the original stamp texts under `stamps`. `checkpoint.rs` rebuilds
  the project recipe with the pinned choices and validates `worldgen`
  before restoring the signed pages. This also pins a stamped graph over
  Highlands. A world without stamps still saves in its earlier format.
  A world with a finite assembly tank uses v12. `carrier_version` retains
  the underlying checkpoint format. `carriers` checks the complete set of
  owners, stock, bearing cells and latest complete receipts against the members.
  Loading needs the same palette densities, blocks and a host supporting
  `world.mesh_installation({material:true}).mesh_mass == 1`. Older worlds
  keep their existing save formats. The host omits tank inventory and
  receipts from LAN member layouts.
  `assemble` moves only ticks in selected cells, leaving unselected ticks
  inside the box in place. Docking remaps any part ID that collides with an
  existing part in the world grid to a fresh world ID before the first
  write, so merging two grids keeps part IDs unique. Assemblies can be
  switched with `assembly_authority` between kinematic motion and a dynamic
  Rapier body (compound collider, stable incarnation and shape revision). `assembly_split` cuts an assembly along a local cell plane into
  a low piece that keeps the original id and a new high piece; cells, carved
  contents, parts, fluid, densities, entities, ticks and sockets follow their
  bearing cells, with socket anchors staying in the same body frame. Both
  pieces get fresh incarnations and bodies; every joint touching the split
  assembly is removed with `remove_mesh_joint`, so old anchors never rebind
  and the moved sockets can be reconnected explicitly. A dynamic piece
  inherits the old rigid velocity field at its own centre of mass.
  Rotate the local centre offset into world space before applying
  angular velocity.

  The optional `assemble_voxel_tank`, `transfer_voxel_tank` and
  `read_voxel_tank` blocks lift a dynamic box, transfer a signed number
  of units and report quantities by supply name. Use a nonstreamed solid
  3D cube world without linked rooms on the native host. Fill the box
  with one block type of uniform density. Leave out parts, pending ticks,
  seats, sockets and entities. The point tank starts empty. By default the supply starts
  with exactly `capacity` integer units. Its stock plus `stored` stays
  equal to capacity. Each unit weighs `grams_per_unit` grams, with a
  maximum supply mass of one million kilograms. No legacy water cells
  or separate material field are debited. Wait for `ready` to report 1.
  Use `sequence` for the next operation. Supply a world velocity in m/s
  for intake and zero inlet speeds to drain.

  For the same operation from an engine driver use
  `assembly::assemble_tank` and `assembly::material::transfer`. JSON
  `assemble` with `authority:"dynamic"` accepts
  `tank:{"owner":"cistern","cell":[3,1,1],"capacity":5000000,"grams_per_unit":1}`.
  Coordinates are local to the cropped box. In `assemblies`, read the
  row with that owner. Pass its `id`, `version` as `expected`, `pose` as
  `expected_pose`, owner, sequence starting at 1, signed nonzero `amount`
  and intake-only `velocity` to `assembly_transfer`. The scalar blocks
  bind to the latest host pose in the call itself. Each tank can have
  one pending transfer. Repeating the latest accepted or pending command is safe.
  Conflicting, older and skipped sequences fail. A split takes both guards
  and remaps the owner with its bearing cell. Leave at least one gram
  of dry mass in each piece. Other geometry edits, authority
  changes and docking are refused for tank carriers.

  Receipt publication waits for fixed Rapier readback. Wait for
  `tank.receipt.command.sequence` before spending received units. The
  receipt records the event pose `tick`, the later readback `accepted_tick`,
  member identity, world point, velocity, signed impulse, work and losses.
  It keeps cumulative intake, returns, net work and dissipated energy.
  Neither a relift nor a restore can reuse an earlier body's fixed pose.
  Persistent autosave waits for readback. Explicit VOXEL save, restore
  and `world.stop` requests refuse unsettled transfers. Wait for `ready`
  before switching scenes or ending Play. The host can still unload
  a module after a failed stop, leaving only the last settled checkpoint.
  A [shared save](materials.md#shared-saves) can include one linked
  provider. At start the host sends `material_checkpoint:1` with project
  records and requires version 1 from `material.checkpoint`. For a
  settled copy, `world.save` returns version 1, `fixed_tick` and `state`
  without effects. `world.restore` takes this state before the first solve.
  Keep the runtime's current installation session in every geometry guard.
  When a [carried cell](materials.md#carried-water) is configured,
  assemble the tank with matching units and capacity. This owner has no
  separate supply. The host uses `material.carry` and `material.readback`
  internally with the field tick and installation session. A save or
  restore checks the count against `carried_water` and the last transfer
  against `field_tick`. Keep direct transfer blocks for independent tanks.
  See [plugin member physics](physics.md) for mechanical limits.

  `assembly_socket` marks a colliding bearing cell
  with a point or a face centre. Adding or removing a socket advances
  the member revision. A shape or socket edit republishes the endpoints
  of attached joints so edits can share the first physics step with a join.
  Unchanged joint frames and settings retain their solver impulses.
  `assembly_join` creates a native hinge, slider or fixed joint.
  `assembly_joint_motor`/`assembly_joint_remove` drive or detach it. A bearing
  cell cannot be edited while its socket exists, and jointed assemblies cannot
  be docked. `assembly_seat` binds a named pilot seat to a solid bearing cell
  and a hinge or slider, carrying a body-frame anchor, exit offset, joint id and
  clamped speed. Growth shifts a seat with its bearing. Splitting carries
  the seat to the piece containing that cell. Detaching a joint, including
  during a split, unbinds every seat using that joint (`joint` zero). Rejoining
  never binds them automatically. Checkpoints validate names, cells,
  numbers and joint bindings.
  A guarded join takes `expected` with the member versions under `a`
  and `b`. Motor changes and removal take the joint's reported `version`,
  which includes its ID. Optional `expected_pose` checks both pose stamps.
  `assembly_joint_id` reports zero when no joint has that name.
  `assembly_joint_state` returns solved motion and load for a named joint.
  On a slider, choose end `a` or `b` to read its strongest upward contact.
  `ready` requires both current sockets and matching revisions and solver
  ticks. `support` is empty on a miss or stale collider. Its value combines
  the support body, incarnation, shape revision and collider generation.
  Keep the record to retain the local contact point across turns.
  `assembly_mount` seats one host-owned actor and issues a fresh lease tied to
  the member incarnation. Local blocks leave the sequence to the host.
  An explicit input sequence requires the current lease and must increase.
  `assembly_pilot_input` checks the actor, clamps velocity to the
  seat speed and position to joint limits, and drives the bound motor while the
  standing controller is suspended. A seat may also list up to seven more
  limited sliders in `links` by name. Each slider must connect one new
  member to the tree rooted at the seat. Mounting requires positive force
  on each enabled drive. Send `targets` in primary then link order as a
  JSON list. A bad target rejects the whole list and consumes no sequence.
  A single `off` stops all linked motors.
  Twelve ticks without input switch the drives
  off without changing body velocity, and a stalled driven motor reports
  `blocked` from the solver joint state even with input every tick.
  `assembly_dismount` refuses a blocked
  exit sweep, `assembly_split` and checkpoint restore eject a seated pilot, and
  direct motor changes, joint removal, authority changes, docking and seat
  removal are refused while a pilot owns them. `pilot_status` and
  `pilot_blocked` report the active lease, state and reason. `hook.poses` copies
  solver poses, fixed ticks and joint state back from
  `world.mesh_pose`/`world.mesh_joint`. Checkpoints keep assemblies and
  joints; at most 16 assemblies at once, 128 cells a side. See the voxel milestone in
  `docs/plugin-adr-0001.md` for settings, limits and validation. Render jobs stay
  in bounded 16-cell tiles; checkpoint v2 migrates v1 pages by cell coordinate.
  `lod.rs` caches derived samples at levels 1 through 4, bounded to 8192 records,
  with shape occupancy proxies, averaged smooth densities and edit invalidation
  along the ancestor chain. `voxel_lod_sample` inspects them in level lattice
  coordinates. `lod_mesh.rs` builds cube/smooth coarse CPU previews in 8-sample
  tiles, with two-sample halos, edit dependencies, a 65536-base-visit poll budget
  and four cached jobs. `voxel_lod_mesh` polls them until ready; these mesh data
  have no collision and do not replace full-detail renderer meshes yet.
  `voxel_lod_select` previews bounded perspective tile selection with frustum
  and distance checks and split/merge hysteresis. Camera inputs are explicit;
  selection does not publish meshes or change gameplay residency.
  Streamed cubes use `lod_far.rs` on presentation frames. Each edited section
  keeps its actual blocks, textures, shapes and openings through eviction.
  On CPU cube meshes, a local edit recomputes visibility only for the
  affected 16-cell tiles, including neighbors across a seam. Whole sections
  publish all eight masks once, even when meshing spans multiple frames.
  The trace reports this work in `near_cull_tiles` and `near_cull_ms`.
  Unedited terrain draws progressively at one, two or four cells per sample.
  Section borders stay exact. The near stream owns all terrain collision and
  replaces each distant mesh when its near tiles finish. The visual budget is
  4096 sections and 32 MiB of geometry arrays. See `docs/voxel-distant-terrain.md`.
  Smooth worlds and finite worlds with explicit `visual_lod` stage a complete visual cut
  before replacing the previous one. Fine meshes are hidden through
  `mesh_visibility`, retaining their colliders; distant visuals have no collider.
  Pending cuts have a 2 MiB geometry budget and advance one tile job per frame.
  Edits invalidate intersecting halos, retaining unrelated tiles and jobs;
  generation changes restart jobs. `lod_seam.rs` clips visual tiles and emits
  planar solid-difference joins for mixed cube/shape/smooth resolutions, keeping
  boundary caps within the cut budget. Seam clipping advances one tile per frame.
  Renderer GPU mesh copies wait for a visible entity or instance, retaining hidden
  fine buffers and colliders. Ready copies use FIFO order under 64-mesh/10-MiB
  per-frame limits; CPU fallback remains until a whole-mesh copy completes.
  GPU cubes and rectangular cube LOD seams draw persistent eight-byte records
  through `plugin_quads.rs` (PBR/depth/shadow/motion/deferred), retaining only four
  vertex IDs and six indices per quad. Byte coordinates cover 128-cell LOD tiles;
  fractional/nonrectangular geometry keeps the CPU path. Smooth GPU meshes retain
  prefix sums and packed triangle spans; interpolation stays on the GPU.
  Visual cuts use 150 ms complementary dither crossfades, retaining one old cut.
  `plugin_lod.rs` traverses at most 2048 GPU-backed instances against the depth
  pyramid, requesting up to 512 deduplicated triangle uploads with two asynchronous
  readbacks. Stale/unsupported/overflow feedback falls back to CPU visibility.
  This does not select voxel tiles or request missing mesh jobs. Interpolated density
  seam collars and GPU voxel job requests remain unfinished. Run GPU tests serially.
  See `docs/voxel-lod-research.md` for the LOD implementation stages.
  VOXEL requests project storage and GPU compute. Editor previews skip player saves. With
  `lighting` on, `light.rs` flood-fills block light (a definition's `light`,
  else 15 for a glowing palette entry) and sky light 0 to 15 over each chunk
  plus a 16-cell margin, so a face's shade is exact. The field reads its whole
  box at once (`Grid::gather`), so margin cells on unloaded pages are not
  generated again cell by cell, and a streamed chunk with nothing solid
  computes no field at all (`tests/lighting_cost.rs` times it). Each column
  records where direct sky stops. `light/sky.rs` compares adjacent columns
  and starts the flood at the first clear cells in shadow. Block emitters
  use a separate queue. Native mesh traces include the field setup, gather,
  initial levels, seed count and time, both floods, sun tint and meshing.
  `light/sun.rs` builds one ordered list of cell offsets at the first
  eligible ray per tint field. Crossings tied on distance visit each
  axis in order. Each face sample reads its own blockers and filters.
  A face takes the light of the cell it faces. `daylight` dims only
  the sky. `relight.rs` queues published tiles within reach of a changed
  source, column shadow or sun ray. Edits coalesce to the latest source
  revision and light sequence. Eviction or generation change drops old
  requests. `set_daylight` relights when the 0 to 15 step changes. The
  stream hook can spend a spare page slot on one color tile. Paint and
  lighting share this mesh path and reuse the installed collision.

  LAN hosts poll `sync.sections {generation, since}` for changed pages.
  Each record has a signed address, revision, material runs and the page's
  shapes, densities, carved contents, source IDs, paint and revisions.
  Streamed cells use `KEEP` to recover the procedural base. A load or
  regeneration starts a new generation. A restored host republishes
  backing edits including air in evicted pages. A finite checkpoint starts
  from empty space, so a completely cleared section stays empty.

  `sync.apply` checks the host identity, version counters, section keys,
  runs, geometry, part ownership and water before committing the batch.
  `grid/sync.rs` validates against one scratch page at a time and retains
  sparse metadata. A generation change builds a fresh baseline off to the
  side. The guest ignores duplicate and older revisions. It can query
  cells, stream and draw, with gameplay commands, ticks and saves disabled.

  VOXEL publishes two additional records once a body exists. `members`
  carries assembly and fragment grids, socket and seat definitions,
  joints and reserved IDs. Inventories, scheduled ticks, pilot leases
  and solver handles stay on the host. `poses` carries ordered member IDs,
  incarnations, shape revisions, transforms, velocities, solver ticks
  and trip clocks. `sync/members.rs` checks both stamps and prepares the
  replacement meshes before touching terrain. A later motion sample
  changes poses alone. The tick on each sample identifies the readback
  that produced it. Advancing the clock alone does not publish another
  copy of a resting pose. Every change to position, orientation, velocity
  or the trip still carries its current tick.
  Docking publishes a removal in the same batch
  as the restored terrain. Late joiners get the current pose even when
  the stored grid was published at an earlier point along the trip.

  Plugins that return `atomic: true` use the LAN transport in
  `lan/native/regions.rs`. It splits large JSON records at the region
  budget. A batch marker identifies the complete set of piece names and
  transport revisions. Guests wait for all pieces, pass the original
  logical revisions through and only advance their cursor after success.
  `GuestPlugins` in `lan/guest.rs` runs the local build's plugins in preview
  mode. It resolves tiles and arrays from that build with the same samplers
  as the host. A response with `preview_pending: true` requests another
  `world.preview` frame even when no actors or regions have changed.
  The cross-section fixtures are in `plugins/voxel/tests/sync.rs`.

  A playable LAN guest uses `plugins/replica.rs`. Both guest modes
  start their local plugins with `preview` and `replica` set. A VOXEL
  replica skips local gameplay drivers and autosaves. Playable guests
  keep the presentation hook for streaming. Their seat input goes to
  the host, where game scripts may request a placement or a removal.

  Before starting a dedicated game the player queries each module's
  `server.capabilities`. Version 1 requires `cpu: true` and
  `sections: "atomic"`. Within one scene the generation and revision
  pair must never go backwards. Return only sections newer than
  `since` in the same generation. If the identity repeats either
  counter, it must match the batch. The module receives `dedicated: true` on
  `world.start` and a `server.step` action with the tick and fixed dt
  for streaming. Gameplay hooks keep their usual order. VOXEL follows
  viewer actors and swept collision demand. It skips camera LOD,
  visibility masks and appearance feedback. GPU meshing, packed terrain
  and smooth worlds fail at start. Missing or malformed section
  publication closes the server.

  Cutout and translucent
  blocks let light and hidden faces through and mesh as their own groups with
  `MeshData.blend` (translucent vertex alpha is the definition's `opacity`,
  0.6 by default); GPU meshing stays opaque only. `texture_arrays` draws
  textured block faces, including shapes, cuts and embedded parts, from
  one array per block set (`Registry::texture_layers`, sorted paths). `ticks.rs` steps block ticks
  on the `tick` hook (fixed simulation, runs only, never preview): scheduled
  ticks for a definition's `fluid` (a `level` property 0 source to `spread`,
  falling before spreading, two sources over ground making a third) and
  `falls`, and `random_tick_speed` random picks per 16-cell cube for its
  `random` rules (`becomes`, `grow` a property, `spreads_to`, with `when`
  covered/open and `unless_near`), all hashed from seed, step and cell. Only
  edits schedule (`World::touch`), so generated water rests. The edit
  journal records only in-world cells. Scheduling expands the original
  brush by one cell before clipping it to playable bounds and applying
  the 1,048,576-cell scan limit. This includes neighbors just inside
  the edge even when the brush itself misses the world. A scheduled
  update that needs unloaded terrain waits for the first missing page.
  `ticks` reports `waiting` as part of `queued`. Deadlines survive the wait
  and the checkpoint. Each fixed step resumes at most `tick_budget` jobs
  in deadline and cell order, including those that waited. Random updates
  skip a trial when its required cells are missing. While water flows out
  of a pocket, checkpoint v8 stores the outlet cell, fluid family and last
  step it feeds. Checkpoints without active outlets use the earlier versions.
  Streamed updates queue
  mesh work for the presentation hook. A fluid has no
  collider, rays pass it (`Grid::set_passable`) and placing replaces it; see-
  through states of one type hide shared faces (`Registry::families`).
  `water.rs` answers where a fluid ends, once for everything: a level stands
  `(spread + 1 - level) / (spread + 2)` of its cell and fills it under the
  same fluid. The mesher draws that top and only the side strips that show
  (down to a lower neighbour's surface), a solid's face beside water is drawn,
  `ray::water` stops at the surface or a submerged side before any solid, and
  the `water_cast`, `water_at` and `submerged` ops (`water_distance`,
  `water_depth`, `submerged_fraction`) answer a ray, a point's depth and how
  much of a box is under. Streamed cube LODs draw fluid levels. The complete-cut path draws fluids as cubes.
  `entities.rs` keeps block entities (`entity: {kind, slots, stack}`).
  Writes and the legacy `block_entity`, `block_data` and `item_count` queries
  create a saved record on first use. Only recorded cells can report
  `entity_broken` when they lose their kind. For hover or targeting, use
  `inspect_block_entity` on the host. Its record holds `kind`, `data`,
  `contents` text and an `items` list of optional item/count records. An
  unused block has empty data and one null per declared slot even at the
  entity limit. Missing definitions and conflicting kinds return an error.
  Slots, data and pending ticks ride the checkpoint. Replacing a block
  with one of the same entity kind keeps the recorded slots, even on
  assemblies. Their width and stack counts must fit a definition of
  that kind in the saved palette. New additions also respect the active
  block's stack limit. Use distinct kinds for independent inventories.
  `graphgen.rs` is the `graph` preset: a `worldgen_file`
  (`.blockgen`, after Hytale's Worldgen V2, `docs/voxel-worldgen.md`) of
  biomes picked by `biome_map` ranges (or, in version 2, the nearest
  temperature by moisture rectangle) and blended over `transition`, each a
  terrain density tree (positive is solid; `exports` copied in by `import`),
  a material provider (`solidity`, `queue`, `depth`, `range`, ...) and props
  on the surface; y-independent nodes are cached per column, columns per
  graph, and `Grid::set_graph` samples it for streamed pages.
  `graphgen/positions.rs` holds the positions trees that densities, props and
  structures share. `graphgen/prefab.rs` reads `.blockworld` prefabs and
  `.blockstamp` choices. `edit/stamp/placement.rs` resolves both generated
  and manual stamp offsets and named states. Only structures reserve air.
  `graphgen/prefab/pins.rs` keeps the stable keys. `structures/budget.rs`
  checks work per cubic page before sampling. `structures/report.rs`
  collects claims only on the preview's own graph.
  Over Highlands land the graph fills the cells from `worldgen::LAND` up
  (`Grid::graph_from`), reseeded for the world being played, and
  `horizon/sky_mesh.rs` draws it far away from `graphgen/runs.rs` columns.
  Distant terrain generation and meshing use the browser compute pool or
  desktop tasks. Web workers restore the registered generator, graph and
  prefabs once per world. After welding they send two corners per rectangle
  plus each batch's bounds (`horizon/web.rs`, `horizon/wire.rs`). The page
  restores the other corners and triangle order, then budgets uploads by
  the expanded vertex and index sizes. Packed Web terrain keeps the first
  ring hidden under exact tiles, up to four tiles of 4 MiB each. Edits
  invalidate both versions. Browsers without workers build in slices
  (`horizon/slice.rs`).
  `graphgen/bounds.rs` proves which boxes stay air. When a smaller stretch
  still needs sampling, `graphgen/cubic.rs` skips domains already proven
  empty across the larger stretch.
  For synchronous collision checks, `Grid::generates_air` first reads any
  cached page. On a miss, a box within eight aligned columns on each
  horizontal axis can use `Graph::occupied_heights`. It generates those
  64 columns with structures and props, caching one bit per height in
  the section. A clear bit rules out every block at that height. Larger
  queries and possible hits use exact pages. Edits stay separate and
  changing the graph or seed clears both caches.
  `graphgen/cubic.rs` is the cubic evaluator: `Graph::page` builds
  one signed 32-cell cube from bounded reads (`Graph::reach`), props on
  every floor, and graph worlds fill from it, streamed or whole. The
  grid's cells are signed: a world runs from `min_cell` for `size` cells,
  below zero too, and LOD counts from that corner. `graphgen/caves.rs` carves version 2
  cave routes: authored point lists cut at 64-cell region faces and bent
  once per region, so every page carves its part alone.
  `graphgen/preview.rs` holds the generator id, request tokens and box and
  map sampling over cubic pages for a future editor preview.
  `plugins/voxel/samples/mini-survival` is the reference sample (a graph
  world, a survival block set, `setup.py` for a first-person project);
  `tests/sample.rs` plays it and holds its release budget. Saved edits are the `world` resource's
  `edits` lines (`set X Y Z material`, `fill X1 Y1 Z1 X2 Y2 Z2 material`,
  `sphere X Y Z radius material`), applied in order over the generated terrain
  at `world.start` (a bad line is reported by number and skipped), so the scene
  view and every run show them; `add_voxel_edit` appends one and
  `clear_voxel_edits` forgets them, both through the `set_resource_field`
  command action (sets one resource field, or with `append` pushes `value` onto
  its list; one undo step; a `template` builds the value from the command's
  arguments, `sphere {x} {y} {z} {radius} {material}`, so no `value` is
  needed). `paint_voxel`, `paint_voxel_box`, `paint_voxel_sphere` and
  `paint_voxel_shape` are those templates, and the package's four scene tools
  (paint, erase, ball, shape) click them into the world (see Plugin scene tools).
  A `world_file` names a `.blockworld` asset (`blockworld.rs`: a JSON header with
  preset, seed and size, then 32-cell sections as `(count, material)` runs where
  65535 keeps the generated cell, plus shapes and densities), read through
  `assets.read` and laid over the terrain before the `edits` lines. A file made
  over another preset, seed or bounds stops startup. `Grid::apply_regions`
  checks the section runs, coordinates, duplicates, shape names and final
  host materials before writing any cells. Persistent Play stops on a bad
  edit line or unreadable save. A failed reload of the active slot blocks
  autosaves, including on stop. Explicit save, clear or successful load of
  that slot resumes them. Legacy nonpersistent edit lists still report and
  skip bad lines.
  `blockloom-voxel-convert <project>`
  (`tools/convert.rs`, over `convert_edits`) moves a 0.3.x world's edit lines
  into one. The converter reads the block set, stops on any skipped line and
  creates a new file before replacing the project index. Infinite worlds
  keep their lines. A world using data solids or forced cubes writes format
  2 with a state dictionary in the header. Loading maps names and full
  property sets to current IDs and checks the resolved models and canonical
  recipes before writing. The ordinary numeric format stays at 1.
  Checkpoint 5 and section sync pin the solid recipes and numeric bindings
  together. A different layout or revision stops the load. Ordinary slots
  still use 3 or 4. A version 2 world cannot be used as a numeric prefab.
  Stock slabs, top slabs, posts, stairs and ramps use named recipes in
  `shape.rs`. Each facing compiles once from one to eight nonoverlapping
  boxes in eighths of a cell or one wedge. The result shares exposed faces,
  convex pieces, volume and an exact carving mask where possible. Boxes
  clip shared contacts within the cell. The greedy mesher still handles
  whole cubes separately. A custom mesh adds decoration over the cube.
  `rigid.rs` merges whole cells in three axes. It uses the exact boxes of
  a model, convex pieces for slopes and merged eighth boxes for carved
  cells. Dynamic members and kinematic ones with passable surfaces use
  this compound. Above 8192 pieces the edit fails before transferring any
  cells. Material moments include held water and parts at their own density.
  Decorative parts and water stay out of collision. The solver uses the
  requested balance point and a shifted uniform-density inertia tensor.
  A `.blockdef` model of kind `solid_v1` uses `solid_format.rs`,
  `solid_geometry.rs` and `solid.rs`. Each namespaced ID has a positive revision,
  normalized boxes, a wedge or one convex extrusion, and a fixed facing or
  facing property. The extrusion stores 3 to 8 XZ points and two heights
  in units of 1/4096. The compiler canonicalizes winding and the first point,
  checks every vertex against every edge, and integrates the polygon's
  first moments. Terrain uses two caps and a quad per side. A dynamic collider
  uses a single hull with the same vertices. Registry states
  share the four compiled orientations. The limit is 256 IDs per registry.
  The grid looks up the bound geometry for the material. Terrain,
  assemblies, cubic fragments, ray clipping and box carving use it directly.
  At dock the facing property selects the rotated state. Other properties
  stay fixed. A missing facing refuses the whole dock. The editor refuses
  to chip a wedge or extrusion into approximate eighths. Smooth terrain
  cannot use these solids. With `texture_projection` set to `surface`,
  `mesher.rs` measures a wedge's slope or a prism's oblique side along the
  face. Axis projection remains the default. Geometry and state identity
  are independent of the projection.
  The `solids` panel declares an asset item for `world.block_set`.
  When that field is empty the editor uses the world's inline blocks.
  With a selected set, a new block goes into its index as an object and
  existing references keep their own paths. The reader still includes
  inline blocks after set entries in the same material namespace.
  See `plugins/voxel/samples/signed-dock` for the corner, ramp and post.
  The `shape` op, `shape_voxel` block and `shape X Y Z name` edit line set
  a sparse override. Writing `cube` or `default` clears it and restores
  the block model. Writing `force_cube` forces the whole cell to be solid.
  Cubic actions still pick the whole cell for named shapes. Smooth rays
  intersect the surface. The separate Rust query `ray::cast_surface` clips
  rays against occupied cubic geometry and reports the geometric normal,
  an optional cell boundary offset, material, part and data revisions.
  The `voxel_surface` reporter returns the JSON text of `surface_pick`.
  `voxel_surface_info` reads a stored pick as a flat record. Commands run
  after the script yields. `voxel_edit_info` selects that actor's receipts
  from the latest 32 script attempts. IDs use decimal strings. These
  reporters leave collision and render readiness unchanged.
  A `SurfaceRay` walks in cell units around an integer origin. Residency is
  checked before reading a page, including the cell above a fluid. Terrain
  and local assembly grids compete by distance. The nearest unknown page
  occludes more distant subjects. Collision-qualified rays check the
  traversed cells against the same changed-cell masks as controller
  sweeps. Only one installation read is needed per crossed terrain tile.
  See [VOXEL picks](../voxel-picks.md).
  The `surface_edit`, `edit_batch`, `member_edit` and `edit_history` operations
  share admission and history across terrain and local cubic grids. A plan checks all cell payloads,
  scheduled work and mesh budgets before installation. A terrain commit wakes
  the union of its neighbours and queues dirty tiles. A member commit
  checks the incarnation and shape revision, preserves the moving frame
  and submits one body mesh. Either emits one event. `assembly_id`
  resolves an unambiguous label or returns zero.
  The native [terrain reaction](../voxel-edits.md#material-reactions)
  operations use the same terrain transfer path. A read set checks support,
  residency and fixed collider revisions. The host confirms the submitted
  groups on a later fixed tick before the caller can rely on the new support.
  The optional [surface rule](../voxel-edits.md#project-tools-and-costs)
  on `surface_edit` checks live terrain filters and compiles the hit,
  costs and outputs to one plan. The host game's script supplies this
  data. The internal consume step has no public stroke opcode.
  `last_edit` exposes the compact [receipt](../voxel-edits.md). Checkpoint
  version 6 adds water source IDs whenever a source ID has been allocated.
  Scene tools use `tool_place` and `tool_cell` for occupied surfaces.
  They keep the existing smooth ray and the single undo step per stroke.
  A solid cell can also be carved (`Shape::Carved`): its block keeps an
  8x8x8 mask of subcells (`subcell.rs`) and up to 8 parts, each a block with
  its own mask and an id the world never reuses (`grid::Contents`). `carve`
  and `uncarve` cut subcells out or give them back, `embed` sets a block into
  free room where that block's `embed` rule (`into` and `except`, block
  types or tags, `*` for any, a deny winning) lets it sit in the host,
  `remove_part` and `set_part` take one out or change its state (a lamp
  switched on), and `contents` answers the masks and parts with the cell's
  revision, which an edit passes back to be refused when the cell changed
  since it was picked. A cut cube keeps its mask even when it matches a
  slab or stair, so it can still be refilled. The `refill_cube` marker
  survives saves and sync. A full dry cube without parts folds back into
  a regular block. Writing over the cell drops its parts,
  each once, as a `part_dropped` event. The host and each part mesh from
  their subcell faces, hiding faces against each other where the materials
  hide each other. A neighbour's face against a carved cell's side is left
  out when that side is closed by subcells that hide it, and drawn when a
  hole or a see-through part leaves it showing. Checkpoints save the masks, parts and next part id, and
  multiplayer section records carry them, so a guest's copy holds the same
  parts under the same ids without dropping anything itself. Rays walk a
  carved cell subcell by subcell (smooth-world rays intersect its subcell
  faces), so they pass through holes, and `cast` answers the `subcell`, the
  `part` there and the cell's `revision`; `break` aimed at a part takes out
  just that part. A part's block light shines from its cell, so a lamp set
  into a wall lights the room. Collision follows the drawn faces. Carved
  cells are kept apart from the pages, so a streamed world can evict and
  reload a page without losing them. `world.restore` and `load` carry the
  grid's revision on past the one they replace, so a pick made before an
  undo is refused rather than landing on the restored cell by chance.
  A carved cell that breaks off in a fracture keeps its carving and parts
  in the fragment, under the same ids, and nothing drops; editing it away
  in the fragment drops each part once as a `fragment_part_dropped` event
  (block, fragment id, world position, part id).
  A carved cell's free room splits into pockets (pieces joined face to
  face), and it can hold fluid (`grid::Pool`) counted in whole subcells:
  `pour` fills the pocket around a subcell, refusing more than it holds or a
  second fluid, and `drain` empties it. Each pocket's water rests in its
  lowest subcells. Every edit that changes the room lays it out again with
  no subcell lost: water an edit fills over moves to the room left in the
  pocket it was in (lowest pocket first), pockets an edit joins pool their
  water, and an edit that leaves water nowhere to go, or cuts the whole
  block away from under it, is refused. `set`, `fill`, `sphere`, `break`
  and `place` over a cell holding water are refused until it is drained;
  anything else that writes over one reports a `water_spilled` event
  (fluid, cell, subcells). Pocket water saves, syncs and breaks off with
  the cell, draws from its subcell faces, and `water.rs`, `ray::water` and
  `submerged` count it like any other water. With ticks on, it flows
  between cells (`ticks/flow.rs`): pockets that meet through open subcells
  across a cell face form one body (up to 256 cells), whose water rests in
  its lowest subcells world-wide with none lost, whatever the tick budget.
  A source or falling column beside a body, or water pouring onto an open
  top, fills it to that water's surface. Water standing at an opening into
  air or flowing water runs out a subcell per face subcell a tick, down to
  the opening's lowest edge, and feeds a stream there that dries up once it
  stops; a full body overflows at its lowest open brim. Water that leaves
  for ordinary flow isn't counted, since flowing water carries no amount,
  and flowing water from the side doesn't fill a body. A body holding two
  fluids stays as it is. Water moving doesn't bump the pick revision.
  The `infinite` preset (0.3.x) streams edgeless terrain: editable `noise`
  layers shape the land, `biomes` lines carve temperature/humidity rectangles
  with their own surface and hills, and `features` lines spawn ponds, trees
  and rocks, all canonical per cell so paging never changes the world.
  `render_distance` (default 256 blocks, steps of 32) drives the default
  simulation radius. In ordinary streamed cubes `detail_chunks` adds a
  full resolution visual band without adding simulation pages. Zero
  keeps automatic selection. `set_voxel_ranges` changes simulation,
  detail and distant reach together. `voxel_stream_stat` reports the
  measurements separately. The visual search reaches the larger of
  `detail_chunks` and `distant_chunks` (default 128). `pregen_distant`
  warms far tiles in budgeted slices. `pages_per_tick` limits nearest-first
  page work per call; portable infinite cube worlds process at most one
  8-cell mesh tile, skipping empty tiles.
  `chunk_workers` does not launch concurrent workers yet. Terrain features are
  computed per column with a bounded 65536-column derived cache. Checkpoint
  loads reattach the generator configuration before sampling unloaded cells.
  The `blocks` list is the block registry: one JSON object per line, after the
  `.blockdef` files a `block_set` asset (`.blockset`, `{"blocks": [...]}`) lists,
  with id, color, textures, model (cube, shape, solid_v1 or inline mesh with optional uvs),
  tags and layer. A definition with `properties` is a block type: each state takes
  an id counted from `id` (last property fastest), `variants` (`{when, ...}`) lay
  looks and models over matching states, and `name[prop=value]` names a state
  wherever a material is named (the bare name is the default).
  Material names ignore ASCII case. The first matching property family in
  spelling order wins, followed by plain blocks in ascending ID order.
  `block_names.rs` shares the identity and state parsing with the Block
  shapes panel. Both the panel and `editor.check` warn on conflicting
  names after built-in overrides. The warning never rewrites the pack.
  A state whose model is a shape is shaped wherever the grid answers
  (`Grid::set_models`). The
  `blocks` op lists blocks and types. The cube mesher groups faces
  by material and per-face texture (`top`, `bottom`, `side`, `all`). Planar
  UVs repeat once per cell at every voxel size. Partial faces show their
  portion of the tile. For isotropic art on tiled cubic blocks, set
  `"texture_variation":{"turns":true,"tiles":["rock2.png","rock3.png"]}`
  in a block definition. The selector defaults to `"faces":["top"]`.
  Include `"side"` or `"bottom"` explicitly. Use quarter turns, up to
  three alternate paths in addition to the base, or both. The seed and
  signed cell address set a four-bit key shared by the full face, cuts
  and shaped pieces. An insert with the same rule gets the same choice.
  A moving grid uses its local addresses. Only matching choices merge.
  Keep directional art, connected edges, custom UVs, fluid, smooth terrain
  and terrain packs on their own paths. A state can clear a rule with
  `"texture_variation":null`. Custom model overlays keep their authored UVs and
  sampler. Registry names resolve everywhere a material does. Cubic assemblies
  and fracture debris batch the same per-face materials across sections.
  The lamp stays emissive and a wet pocket stays translucent. Decorative
  triangles never add collision to the moving host cube. Smooth terrain
  and the opaque GPU mesher use vertex colors.
- **Importers and build hooks** (`blockloom-plugin-api/src/assets.rs`,
  `blockloom-plugin-host/src/imports.rs`): a package's schema may list
  `importers` (name, extensions, `limit_ms`) and `build` hooks (name,
  `limit_ms`). Both are module ops over raw bytes, `importer.<name>` and
  `build.<name>`: a request is one JSON line (`Request`) then the source
  file's bytes, an answer one JSON line then each produced file's bytes in
  listed order (`Produced`, with `warnings`, `errors` and `dependencies`).
  The host does every read and write, so a module needs no capability: output
  paths are relative plain names (`check_output_path`), sizes are checked
  against the bytes, at most `MAX_FILES`/`MAX_OUTPUT_BYTES`, and a portable
  module gets the schema's `limit_ms` of fuel for the one call
  (`CodeModule::call_bytes`). An import of `assets/x.gpl` writes
  `assets/x.gpl.imported/...` (never imported again) and records source,
  output and dependency hashes in `.blockloom/imports.json`, so
  `imports::status` says `fresh`, `source_changed`, `dependency_changed`,
  `output_missing`, `output_edited` or `source_missing`; a re-import replaces
  exactly what the last one wrote, and deleting the source in the tray forgets
  it. `import_assets` runs the first importer that takes a file's extension
  (a failure is logged, the copy stays); `plugin-importers`, `plugin-imports`
  and `plugin-import path=... importer=...` are the shell/MCP side. Before a
  desktop or web build `plugins::run_build_hooks` runs every hook with the
  target and the asset list, stages the files under `.blockloom/cooked/`, and
  `BuildOptions::extras` (`ExtraFile`) copies them to
  `game/plugins/<id>/cooked/` (refusing an escape or an overwrite); an error
  from a hook stops the build, and Android builds ship them in the APK's assets
  like desktop ones. `plugin-reimport` imports again what a source, dependency or
  output change left stale (an output edited by hand only when named); Play and
  Build call it first (`plugins::refresh_imports`, owner only), and the asset
  tray marks imported files and offers it. A package
  that is only importers and hooks is an editor tool and is not shipped.
  An edited output takes priority over changed inputs in the status report.
  Batch refresh skips it even when the source changed too.
  `plugins/examples/palette` imports GIMP `.gpl` palettes as a one-row
  `palette.png` (stored-deflate PNG, no compressor) plus `palette.json`, and
  its `cook` hook fails a build that has an unimported palette.
- **HTTP registries** (`blockloom-plugin-host/src/registry.rs`): a `plugins.json`
  registry value that starts with `https://` (or `http://` for localhost,
  127.0.0.1 and ::1) is an `HttpRegistry`, which reads a published registry
  folder (`index.json`, `archives/`) from any static host through `ureq`
  (not on wasm32). The index is read once per value, size-capped, and every
  archive is checked against the hash in it before it is unpacked, so only the
  index has to arrive over a trusted channel; an index naming a path that is
  not plain-relative is refused. `open_registry(base, value)` is the one place
  a value becomes a registry. Publishing stays a folder (`plugin-publish`):
  upload the folder. After a package change the owner bumps the folder's
  revision (`plugins::reload(s, true)`), so an attached copy's live reload
  also reloads its active plugins.
- **Editor modules**: the package reader retains legacy module declarations for compatibility. GPUI does not execute those modules.
- **Plugin code on Android**. The stock player loads portable modules
  through wasmi. The host reads the shipped files from the APK's assets
  and never loads a plugin's standalone native library. Engine plugins
  compile into a [custom player](../android-play.md#build-a-custom-player).
  To test portable calls and events on a device, pass `--tally` and
  `--device` to `scripts/test-android-export.py`.
- **Host services** (`blockloom-plugin-host/src/services.rs`): a module's
  `host.call` reaches one `HostServices` hub, named `area.verb`: `host.version`,
  `rng.*` (hashes of `{seed, index}`, so a replay matches), `storage.*`,
  `save.*` and `assets.read` (need `project-storage`; the last reads a file under
  the project's or game's `assets/` as base64 `data`), `diag.*`, `jobs.*`, and whatever a
  `ServiceProvider` chained on adds (the world's `physics.*` and `nav.*`,
  `blockloom-runtime/src/plugin_services.rs`, answered from the published
  sensor snapshot and the nav bake). The editor and the world each build one
  hub; the capability gate stays in `native.rs`.
- **Storage** (`storage.rs`): two stores namespaced by plugin id, project
  blobs (`.blockloom/plugin-data`, read-only in a built game) and player saves
  (per project, written while a game plays). `BlobStore` is a flat key space
  with atomic multi-key `commit`; `DiskStore` writes through a temp file and a
  rename. Android flushes staged data before replacing a save and uses one
  rename for single writes. `MemoryStore` serves tests. Content blobs live under
  `blobs/<sha256>` (`put`/`get`) and every write is held to `StoreLimits`
  (16 MiB a blob, 256 MiB and 4096 keys a plugin). `KvStore<B: KvBackend>` keeps
  a plugin's saves in any key-value backend (base64 values under a per-project
  prefix, a failed commit puts back what it changed); the web player's backend
  is localStorage (`web::LocalKv`). `plugin-data-gc [dryRun=true]`
  (`storage::collect_blobs`, `commands::plugins::plugin_data_gc`) removes content
  blobs nothing names: a `blob:<sha256>` string in a record, another stored key
  or a reachable blob, over the project's data and its saves; refused while a
  game runs.
- **Jobs and generation** (`jobs.rs`, `generation.rs`): `jobs.start` runs
  `job.<name>` in slices under a per-frame budget (`WorldPlugins::run_jobs`),
  highest priority first. A slice answers `{progress, state}`, `{done,
  result}` or `{error}`; `state` comes back next slice, cancel calls the op
  once with `cancel: true`, and a job's `event` is raised when it ends. A
  package's `nodes` are typed graph nodes (`blockloom-plugin-api/src/
  generation.rs`, `GraphDef::plan` checks types, one source per input and
  cycles); the `graph.evaluate` job evaluates one node per slice through a
  tile cache (`GraphCache`) with per-node margins, so an edit recomputes only
  what it feeds.
- **Diagnostics** (`diagnostics.rs`): `diag.count|gauge|time|marker` plus the
  host's own call counts, timings, errors and faults per plugin.
  `plugins::report` sends them from the world about every fifth status report
  (`RuntimeMessage::PluginDiagnostics`, and `plugin/*` render metrics for the
  profiler); `StateDto.plugin_diagnostics`, `plugin-diagnostics` in the shell
  and the Plugin Manager's rows read them.
- **Editor surfaces** (`blockloom-plugin-api/src/surfaces.rs`): a package's
  `menus`, `shortcuts` and `overlays`. A menu item or shortcut runs one of
  the package's commands with fixed arguments (so it is that command's
  validated, undoable action): editor actions call `plugin_call`. An overlay is a scene-view
  toggle that asks the hosted preview module for `overlay.<name>` and draws
  the answered `Shape`s as gizmos (`SceneView::plugin_overlays`,
  `PROTOCOL_VERSION` 29); overlays only look. `surfaces_json` in
  `commands/plugins.rs` builds the snapshot. `conflicts` in a manifest, two
  packages providing one service and hook orders that cannot be met are
  `ActivePlugins::conflicts()`; a blocking one stops Play and Build and is
  listed by `plugin-check` and the manager.
- **Rendering service** (`blockloom-plugin-api/src/rendering.rs`): an
  `instances` effect draws many copies of one of the plugin's meshes (position,
  yaw, scale each) as entities sharing the mesh's buffers and material, which
  Bevy batches (`plugin_meshes.rs`, `PluginInstance`); a mesh may be a
  `convex_hull` or `aabb` collider as well as a trimesh. A package's `shaders`
  are `.wesl` files registered as `blockloom::plugin_<id>_<name>`
  (`rendering::module_name`): core's `shader_lib` keeps a global extra-module
  registry (`set_extra`, so the editor's surface check can link them and a
  plugin cannot replace a built-in module) and the runtime's
  `passes::sync_plugin_shaders` adds each as a Shader asset when the loadout's
  shaders change.
- **GPU compute** (`blockloom-plugin-api/src/compute.rs`, the `blockloom-plugin-gpu`
  crate, `blockloom-runtime/src/plugin_compute.rs`; ADR 0001's twenty-third
  batch): a plugin never holds the device. A package's `kernels` (`.wgsl`, an
  entry, a workgroup size, named group-0 bindings `read|read_write|uniform`)
  need the `gpu-compute` capability, and `check_kernel` (naga, no optional
  capabilities) refuses a kernel whose bindings differ from its schema or whose
  loops aren't `for`s over a constant-bounded counter (total iterations within
  `MAX_STATIC_COST`), at seal, install and load. A module answers `gpu_buffer`,
  `gpu_write`, `gpu_dispatch`, `gpu_read` and `gpu_free` effects
  (`Effect::gpu_command` -> `GpuCommand`; no capability is an error), a read
  comes back as the module's `gpu.result` op. `ComputeEngine` (feature `engine`,
  wgpu) owns the buffers and queues per plugin; each frame it runs commands in
  order in one encoder under `FRAME_INVOCATIONS`, round-robin, writes through a
  staging copy so they stay ordered, and reads back through mapped staging
  buffers. The engine checks workgroup dimensions, binding counts, buffer
  sizes and dispatch axes against the device's enabled limits. It keeps
  cancelled maps in the pending read count through callback and unmap.
  The SDK's `gpu` module builds the effects.

  `ComputeLink` extracts commands, kernels, the run epoch and visible mesh
  binding numbers together. `run` uses Bevy's device in
  `RenderSystems::PrepareBindGroups`. A one-shot mesh copy checks the
  original binding and layout and keeps the allocator and binding stable
  through submission. Its diagnostic counts submissions.
  Clearing a scene drops queued commands, bindings and waiting replies.
  A portable reload or change to `Loadout::kernels` invalidates only the
  affected owners. They must initialize their buffers again. A native
  module awaiting restart loses GPU access until the restart. An old
  submission may finish, but its read never goes to the new module.
  The host rechecks the recipient's capability before every callback.
  Run `cargo test -p blockloom-plugin-gpu --features engine --
  --include-ignored --test-threads=1` and `cargo test -p blockloom-runtime
  --lib plugin_compute::tests -- --include-ignored --test-threads=1`
  on a GPU or lavapipe. The portable reload test runs both render schedules.
  The VOXEL mesh kernel builds the four corners from two axis vectors.
  This keeps indexed component writes out of local arrays on DirectX FXC.
  Not offered: textures, push constants, indirect dispatch, WESL imports.
- **Reload and isolation**: a changed loadout reaches the running world as
  `WorldPlugins::reload`: a portable module answers `world.save`, is replaced
  and gets `world.restore`; a native change needs the run restarted
  (`ReloadReport::restart_needed`). With `BLOCKLOOM_PLUGIN_ISOLATION=process`
  a native library is loaded by the `blockloom-plugin-worker` binary beside
  the editor (`BLOCKLOOM_PLUGIN_WORKER` names another; `all` hosts portable
  modules there too): `isolated.rs` speaks length-prefixed JSON frames over its
  stdin/stdout, host services stay in the host and cross the pipe, and a call
  past its wall-clock limit or a worker that dies stops the module, not the
  game. The worker ships beside the editor (the Linux install, the CI editor
  archives and the Windows installer carry it); a built game does not.
- **Authoring kit**: `plugin-new path=... id=... template=declarative|portable|native`
  (`blockloom-app/src/scaffold.rs`) writes a starter package: a declarative
  one is sealed at once, a portable one is a crate (`src/lib.rs` is
  `blockloom-plugin-sdk/templates/lib.rs`, which the SDK's `tests/scaffold.rs`
  compiles and runs), schemas, `build.sh` (wasm build plus `plugin-seal`) and
  a CI workflow. A native one is the same crate plus a native library: its
  `build.sh` also builds this machine's `cdylib` and runs `plugin-add-native
  path=... target=... library=...` (`scaffold::add_native`: records the
  library under its target triple, makes the tier `native`, adds the
  `native-execution` capability and seals again), so each platform's library
  is one more run of it. The SDK's `testing` feature adds `Harness` and `harness!(T)`
  (`harness!(T, [Capability::ProjectStorage])`): the plugin runs in-process
  through the host's loader with memory stores. `docs/plugin-api.md` is the
  author guide. CI runs `cargo test -p blockloom-plugin-sdk --features testing`
  and the host with `test-fixtures` (the isolation test).
- **OpenXR in engine plugins**. Enable `blockloom-engine`'s `xr` feature and
  implement `BlockloomModule::openxr_extensions` on Windows, Linux and
  Android. The read-only world exposes launch choices such as
  `xr::RoomSurfacesEnabled` before any session exists. The player unions
  these requests before opening one instance
  and intersects them with the runtime's advertised extensions. In
  `build`, check for `xr::OxrEnabledExtensions`, then check the enabled
  functions on the current session. Register work and cleanup against the
  player's session and reference space. An extension request cannot assume
  support, a connected device, a granted permission or a running session.
  The [Meta room plugin](../../plugins/meta-room/README.md) shows this
  pattern and how linked blocks read the local result. Keep the OpenXR
  implementation behind platform guards so the package still builds on
  the web and other platforms.
  Run `just meta-room-plugin-archive` to seal the source and build a local
  ZIP. For a new release, bump the version in both `plugin.json` and
  `engine/Cargo.toml`. The [catalog workflow](../../.github/workflows/meta-room-plugin.yml)
  publishes changes under `plugins/meta-room/` on pushes to `master` or
  a manual run. It checks the returned ID, version and ZIP checksum.
- **Relativity plugin** (`plugins/relativity`, `com.blockworked.relativity`,
  study 528): an optional portable plugin for a clock gallery with an invented
  signal speed. An exhibit, lamps, observers and questions are components on
  ordinary actors. `model.rs` reads them into one checked `Model` with every
  flash, arrival and meeting worked out in exact fractions (`exact.rs`,
  `path.rs`); `run.rs` keeps the accepted history (`Run`) apart from who is
  looking (`View`), so a view switch can't reach it; `puzzle.rs` answers a
  question only from an observer's own log. Its beat is its own: it reads the
  hook's `dt` and never touches game time. A save holds the beat and the
  answers, and opening one works the history out again and compares it.
  `draw.rs` sends a mesh only when what it was drawn from changed. The editor
  preview draws the whole plan, and the Clock gallery panel checks a setup.
  Its other half, `src/space/`, flies a ship through flat space or round one
  fixed nonrotating hole. `river.rs`, `body.rs` and `light.rs` are the
  spacetime, motion and light; `setup.rs` reads the space, ship, place, sight
  and process components; `voyage.rs` holds the trip (`State`), which only
  steps and acts change, and `view.rs` packs what one camera sees for
  `kernels/space.wgsl`. Local processes are worked out from when they began on
  their own clock, never stepped, so a return settles them once. It moves
  actors with the `actor` effect and shows its sky with `backdrop`, and
  refuses an actor whose record has a `moved_by`.
  `just relativity-plugin` stages and seals it. See its
  [README](../../plugins/relativity/README.md).
- **Engine plugins** (tier `adapter`, Tier E in the review): a package whose
  `runtime.adapter` names a crate (`crate_dir`) implementing
  `BlockloomModule` against `blockloom-engine` (the facade: Bevy, core and
  `blockloom_runtime::api`), named with `export_module!`. The crate is
  standalone and asks for `blockloom-engine = "<version>"` plus `bevy` at the
  engine's exact version without default features (Bevy's derives look for
  `bevy` in the crate's own manifest). For a desktop project,
  `project_runtime::stock` first checks for an installed player beside
  the editor under `engine/stock/<set>/`. The directory key is the SHA-256
  of the sorted JSON map from plugin IDs to full package hashes. It includes
  every enabled engine adapter. The receipt must match that whole map,
  format, host triple, editor version, wire protocol and plugin ABI.
  The editor verifies the binary against the receipt before Play and export.
  A damaged match blocks that set. Other adapter sets follow the ordinary
  build path. Both paths require the same trust for nonlocal packages.
  A matching player needs no compiler, project-local executable or stamp.
  Build runtime verifies it in place and rechecks the open project.
  For other sets, `build-project-runtime`
  (`blockloom-app/src/project_runtime.rs`) writes `.blockloom/runtime/`, a
  crate whose `main` adds each module (`api::add_engine_module`) and calls
  `run_process`, carrying the engine's toolchain, lock, profiles and patches
  (which point `blockloom-engine` at the engine tree), and builds it with
  Cargo into the engine's own target directory, so only the plugin and the
  link are new; the binary lands in `.blockloom/runtime/bin/`. While the
  project has one, the editor starts that binary as a child instead of the
  embedded world (on Linux drawing into the Game view, see Game view), and refuses Play until it is built and whenever a package or the editor/engine changed since (`bin/plugins.json` stamps each plugin's content hash plus the engine source or kit identity). A package not installed from a `path:` folder must be in the `TrustLedger` at its hash before it builds (`project_runtime::needs_trust`, granted explicitly by the Plugins panel's Engine plugins section; the snapshot's `plugins.engine` also carries the selected kit kind, version, rustc or the missing/incompatible reason). One runtime build job runs at a time (`start_build_project_runtime`, `project_runtime_build_status`, `cancel_build_project_runtime`; `build_project_runtime` waits on it), reports the current step and compiler detail, keeps its first error, and only publishes if the same project, plugin set and engine identity are still current. A desktop build for this machine ships the
  built project runtime as its player (`BuildRequest::engine_player`; an
  adapter package ships only its manifest and schemas, its crate being linked
  in). For web and Android, `project_runtime::build_for` compiles the generated
  crate's `lib.rs` with `--no-default-features --features portable`. This
  enables `plugins`, `xr` and `embedder`. Android multiplayer adds
  `blockloom-engine/multiplayer`. The web page calls `register_engine_modules`
  before `start_game`. On Android, `android_main` adds the modules first.
  Both targets write the player and a build stamp to
  `.blockloom/runtime/bin/<triple>/`. The stamp includes the features,
  NDK environment and native linker options.
  Web builds with engine plugins require a source checkout. Android can
  also build from an installed kit. Cargo runs offline against the kit's
  vendor directory and caches build files in the user's data folder under
  `blockloom/engine-build/<version-hash>/android-target/`.
  A build for another desktop links the plugins against that
  [export platform's engine](shipping.md#building-for-another-desktop)
  (`project_runtime::build_for_desktop`), into the same `bin/<triple>/`.
  The engine is a source tree (`BLOCKLOOM_ENGINE_SOURCE`, else the one the editor
  was built from) or, in an install, the engine kit beside the editor
  (`engine/`, `BLOCKLOOM_ENGINE_KIT`), written by `engine-kit out=...`
  (`package-release.py` runs it; `engine_kit.rs`): tracked sources and
  `cargo vendor`ed crates for an author's own `cargo test`, plus the
  engine's compiled crates from one Cargo build of a runtime with no
  plugins and the rustc flags Cargo used for them (`kit.json`). When Cargo
  records a metadata path and also produces its matching `.rlib`, the kit
  records the library and drops the duplicate `.rmeta` file. Cargo's
  fingerprints hold absolute paths. For a desktop build from an installed
  kit, each plugin crate is one rustc run against the kit's
  rlibs (its `Cargo.toml` read for name, edition and dependencies, which
  must be crates the kit has or the project's other plugins, no build script)
  and the runtime one more, in `<data dir>/blockloom/engine-build/`, with the install's `tools/rust`
  rustc at exactly the kit's version. The kit is only read, so it may sit
  anywhere. `plugin-new template=engine` writes a sealed starter from
  `blockloom-engine/templates/lib.rs` (compiled by that crate's
  `tests/template.rs`); `docs/plugin-api.md` has the author's side.
  `plugins/examples/tally-engine` counts a run's ticks and says the total.
  An engine module reads its data the ECS way: every authored actor entity
  carries `PluginComponents` (its plugin records) beside `ActorId`, and
  `SceneDocument::plugin_resource` gives the project's resources. A module
  that hosts an SDK `Plugin` calls `link_plugin(id, entry)` with its
  `export_plugin!` entry: an adapter package's loadout entry is then
  `CodeRuntime::Linked`, which `blockloom_plugin_host::linked` starts through
  the same C ABI in-process, so its blocks, hooks, scene tools and preview
  work as a library's would (the editor has no such entry, so its `module`
  commands answer that they run only in the project runtime). Only one
  linked crate may use `export_plugin!` per runtime, since the symbol is
  fixed; the others use `linked_plugin!`. `blockloom_engine::room` is online
  play on Loom: `export_room!()` beside `export_module!` gives the web player
  the entry points Loom looks for, `room::seat` says which seat this is (0
  hosts), `events` drains rosters, other players' text, chat and save
  requests, and `send`, `say` and `checkpoint` answer. Loom carries the text
  without reading it, so a game checks every value it receives. `engine`
  re-exports the SDK and API as `sdk` and `plugin_api`.
  One engine plugin can build on another: its `plugin.json` lists the other
  under `dependencies` and its `Cargo.toml` names the other's crate by version.
  A source build patches every project plugin crate into the generated
  workspace (`with_sibling_patches`); a kit links them in dependency order
  (`in_build_order`). A dependency comes from the source `plugins.json` gives
  it, a registry otherwise.
- **World drivers**: an engine plugin can run a whole game on VOXEL's world.
  It implements `blockloom_voxel::driver::WorldDriver` and calls
  `driver::register(id, make)` from its module's `link`. `make` sees each world
  that starts and returns a driver or none; the first plugin by id wins. VOXEL
  calls `step` before its own fixed step, streams around `viewer`, publishes
  `effects`, leaves assemblies alone while `moves_assemblies`, and calls `stop`
  at the end of a run. A driver may read and edit the `World` directly, and
  `world.sync.journal` collects every edit while it is set. No game's rules
  or places live in VOXEL itself: a game lays out Highlands land with
  `landmarks` lines or registers its own terrain (`docs/voxel-landmarks.md`).
- **Not yet**: a faster browser host (the page's own WebAssembly instead of wasmi
  in wasm; it needs a fuel substitute, since a browser instance has no budget to
  stop a runaway call), a headless browser proof and native editor modules.
  `plugins/examples/com.example.health` is the sealed proof package;
  `plugins/examples/tally` is the SDK one, with code, and
  `plugins/examples/palette` the importer/build-hook one.

### Shared worldgen field

The VOXEL worldgen module re-exports the deterministic lattice functions
from `blockloom_plugin_api::generation::lattice`. Baked 2D layout sites
use the same rotated value field. The plugin still owns the biome, column,
graph and terrain implementations. No plugin is installed or started to
sample this field, and there is no change to the guest ABI.

## Editing a scene component

A command with `{"do":"edit_scene_component","component":"Space","op":"edit.box"}`
edits the one actor carrying that plugin component in the active scene.
The editor adds `$source` with project, scene and owner actor IDs, schema version,
payload and a fresh `next_generation` for edits that need distinct undo branches.
The `context` includes scene mode, authored placement and component names on
the owner. These are also checked before accepting the response.
The module returns a replacement `payload` or omits it for inspection.
The editor validates the replacement, checks that the stopped scene, owner,
source data and plugin package still match, then records one undo step.
The module must also answer `editor.validate` with `{"valid":true}` for each
scene using the component before Play and Build. It receives `type_id`,
`schema_version`, `mode`, `placement`, `components` and `payload`. Either operation may
return `{"error":"reason and fix"}` to refuse. Use ordinary module ops
for runtime statements and reporters. Older editors cannot read this command.

The editor can refresh a panel's argument-free `edit.inspect` command when
its source changes. This operation is read-only. Returning a replacement
from it fails before recording an edit.

The inspection result can include `sheet` with a `title`, `detail`, initial
form command `initial`, optional per-form notes in `details` and argument
`defaults` keyed by command, a `hide` list
of commands, `actions` and selectable `rows`. Buttons use `label`, `command`,
`args` and optional `active`. They must match the same panel's declared
commands. An optional `slider` names a numeric `field` on one such command
and carries its `min`, `max` and `value`. Studio coalesces pointer samples
while dragging, drops out-of-date responses and refreshes on undo and redo.
Consecutive scene edits from the same slider drag share one undo step.
The gesture ID stays outside the module's arguments.
See [Four space](../../plugins/four-space) for a running example.
