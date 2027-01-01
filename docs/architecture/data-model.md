# Document and data model

The saved document: resources, prefabs, linked assets, game settings, components, the type registry and actors that come and go. Split out of `CLAUDE.md`; the index there lists every page.

## Saving

`project::save_project` writes every scene file, then the new index, each through
`files::write_atomic` (temp file, fsync, rename), so a crash leaves each file
whole; a document writer should use it rather than `std::fs::write`.
Bookkeeping that is rebuilt if lost (revision, owner lock) uses
`files::replace_file`, which skips the fsyncs. `tests/golden.rs` holds every
project under `blockloom-core/tests/fixtures/golden` to its saved bytes; a
deliberate format change is `BLOCKLOOM_BLESS=1 cargo test -p blockloom-core
--test golden`, and a new component kind goes in its generator. The edit
cost baseline is in `docs/performance.md`.

Commands edit `open.project` in place; nothing describes its own edit.
`blockloom-app/src/history.rs`'s `Tracker` keeps the last committed copy, and
`commit` (run by every save and every publish) diffs against it with
`blockloom_core::change::diff`: a `Change` is the parts an edit replaced
(the index fields, a scene's settings, single actors, the order of scenes
and actors), each before and after, so it is its own inverse. `push_undo`
marks the next commit undoable (a session joins one step), undo and redo
apply a change backwards or forwards, `save_open` writes only the scenes and
index the commits since the last save touched (`save_project_parts`; an
explicit Save writes everything), and `stream.rs` sends the window only what
changed: `{"full": state}` once, then `{"patch": ...}` with the top-level
fields whose JSON moved and, for the project, the changed fields and actors
of the active scene. The window's copy lists scenes without their actors
(`FrontendView`); the client folds each message in, and
`tests/stream.rs` replays the stream against whole snapshots. The shell,
MCP and the attach socket still read whole `state_dto` snapshots. Instruction
`==` ignores ids, so the diff hashes them as well (`same_actor`). A document
read off disk (live reload) is committed with nothing owed to the disk.

## Offline checkpoint forks

Ordinary save slots and Workbench variations keep their own variable files.
A failed native read disables writes to that slot, including script stops,
encounters and machines, until a successful reload. A missing file still
starts fresh. Living restart and scene reentry retain their own semantics.

`blockloom_core::checkpoint` owns stopped rooms under a separate profile.
Every branch has a non-reused number in one family. A checkpoint is a complete
saved turn. Forking one copies its value into a new head without changing the
source. Replacing one checksummed document commits the selection, independent
heads, saved turns and the latest retry receipt together. A deleted parent
loses its head but keeps its name, ancestry and referenced turns. Invalid
history blocks open and writes. Recovery never chooses a staging file.

A room is opt-in. The guarded systems object stores `scripts` and
`checkpoint` together. Old readers expecting a list or a simulation graph
must reject this shape. A project with both a simulation graph and a room
is invalid. Ordinary projects keep the old list and omission rules.

Branch birth, saved recording, payout, observation import and custody
transitions have distinct accepted revisions in one family. A marked cut
is located by its family, branch and local turn. Display names can repeat.
A recording seals the read and import grants at that event. An observation
retains its source recording and recipient turn. Validation checks all
live and retired ancestry and pinned recordings on read and again before
publication. A fresh ticket fences every change. Only the last exact
request can be retried for its old result, with current permission.

The opted-in 2D scene uses `blockloom/authored/1`. Each full copy owns
every actor's visible flag and color, the selected dialogue key and the
scene version. The project supplies fixed shapes and key rules. The
version covers the project and scene IDs, ordered actor IDs, components
and per-key actions. Editing a label, moving blocks on the canvas or
changing permissions keeps the same family. Changing the shape layout or
rules selects a separate version directory and leaves old families alone.
The selection of a reply never grants permission to read it.

## Checking a checkout

`blockloom_core::checkout::validate` reads the saved folder without calling
the normal project loader. It checks the split index and scene IDs before
the loader can substitute IDs, choose another startup scene or prune parent
links. The scan checks duplicate JSON keys, path case collisions, Git LFS
pointers, resource claims, prefab and terrain files, actor and block IDs,
parent and joint targets, file links and literal scene switches. It only
opens files discovered in the project inventory and skips symbolic links.
Dynamic block values and plugin-defined references still need a playtest.

The app's `validate_project` dispatch runs before the owner heartbeat and
live reload. It accepts a folder without opening it and adds plugin lock
checks and local cache warnings without installing dependencies. Development
packages must use a relative path inside the project. The validator verifies
the package files, ID, version and content hash against the selected checkout,
without consulting `plugins.local.json` or the machine's plugin cache. The command
does not run Git. Repository detection looks for a `.git` entry in the
project or an ancestor. The separate `init_project_git` command requires the
open owner's folder and creates a local repository and two policy files.
It passes the optional `objectFormat` (`sha1` or `sha256`) to Git at creation.
Omitting it respects Git's configured default. Reviews read the storage format
from Git even before the first commit and include it in the review digest.

`project_git` uses the system Git executable in the open project root.
Review records the branch, HEAD, status and a digest of saved changes.
Writes require the same review and session ownership. A temporary index
and checkout let the validator check just the selected commit, a target
branch, or the resolved merge. The final path-limited commit preserves
unrelated staging.

The log includes local and remote-tracking tips, or the history of a single
branch selected by full ref name. Parent IDs drive the graph. Inspection
checks the commit against the selected log and file paths against that
commit's changed files. It reads Git objects without rescanning the game.
Merge file lists and patches both compare against the first parent.

Git computes merges with `merge-tree --write-tree -z`. Stage entries
identify the base and side blobs even when a file moved. A rename to two
different paths requires reading each branch's original blob because Git
may put conflict text at both destinations. Resolution only accepts paths
derived from the preview. For manual edits, `merge-file --diff3` separates
editable hunks from fixed text. The backend recomputes the merge, splices
in the edited hunks and writes the resulting blob to the temporary index.
Unsupported tree conflicts stop the operation. The live checkout sees no
conflict markers. After validation the backend fast-forwards to the target
or a two-parent commit, reloads under the existing owner lock, bumps the
folder revision and publishes a full snapshot.

Fetch updates the selected remote's tracking refs. Pull uses a fetched tip
as the merge target and rechecks it on acceptance. Push uses the reviewed
commit ID and explicit same-name destination. Remote addresses and tips
participate in the review digest. Network transfers release the editor
state lock. Local branch deletion checks ancestry before asking Git for a
non-forced deletion.

## Resource database

`blockloom-core/src/resources.rs`. Every file under `assets/` (not scenes,
which carry their own ids, nor `*.imported` output) has a stable id in `assets.index` beside
`project.blockloom`, keyed by path so diffs stay small. The tray's rename,
move, delete, create and import keep it current, `open_project` reconciles
it with the folder (a file moved outside the editor keeps its id when its
name is unique among what vanished), and `ResourceRef { id, path }` repairs
its path only when the id has a single claimant. New projects get an index
before the first open, including projects with no resources. Authored roles
and exposure bias live on the entry too. `.blockloom/pipeline.json` keeps
import settings and fingerprints. The loader also reads roles from older
manifests for migration. `resources::uses` walks the whole
document's JSON for strings naming an indexed path or id, which is "used by"
(`asset-used-by`, `list_assets`'s `uses`, the tray's delete dialog), and
`Project::repoint_asset` follows a rename by the same walk. The plugin import
ledger (`.blockloom/imports.json`) is still its own file.

## Prefabs

`blockloom-core/src/prefab.rs`, commands in `blockloom-app/src/commands/
prefabs.rs`. A prefab is one actor saved as a `.blockprefab` resource. An
instance is a whole actor carrying a `Prefab` component (`PrefabLink`: the
source `ResourceRef` and the sorted property paths it overrides), so the
runtime and everything else see a plain actor. A path is one top-level
field (`Look.visual`, `Collider#1.collider`, a graph key like `strands`);
`Place`, `Parent`, `EncounterZone.zone_id` and the name are always the instance's own.
Prefab sync preserves per-instance `EncounterZone.zone_id` values, refreshes them on
instantiation/duplication/clone, drops orphaned `EncounterZone.*` overrides when a
prefab removes the component, and mints a fresh `zone_id` when a prefab gains one.
`EncounterZone` splits `bounds` and `zone` into sibling fields so resizing an instance
does not shadow rule updates from the prefab. `Project.workbench` holds opt-in
Workbench settings (default `Off`, omitted from plain files when default).
Save slots and plugin save stores support branch isolation (`saves/branches/<id>/<branch>/`)
via atomic writes while preserving legacy author save paths when no branch is active.
`prefabs::mark_overrides` runs before every commit and compares each touched
instance with the tracker's committed copy: a changed path that differs from
the prefab becomes an override, one set back to the prefab's value stops
being one. `prefab::rebuild` is the prefab plus the instance's overrides,
which `apply-prefab` (instance into file, then every instance), `revert-
prefab` and `open_project` (a file edited outside the editor) use. The
inspector draws the link as a card with Apply and per-override Revert, the
actor list has Make prefab and the tray Place in scene.

Reverting first rebuilds a detached copy so a broken link leaves overrides
and undo history intact. Apply can recreate a missing root file, but a
present file must load successfully before the editor replaces it.

A prefab carries the actors hanging off its root (`children` in the file,
format 2; a single-actor prefab is still written as format 1). Each scene
actor of an instance links to the file: the root with an empty `member`, the
others with their `member` id and the root's id as `instance`, and each keeps
its own overrides. A child that is itself an instance is nested by
reference: the file keeps its link and overrides, and `prefab::read_members`
expands it (members `nested/child`, at most 16 deep, a cycle refused).
`sync_instance` adds members a file gained and removes ones it lost; an
instance that deleted a member records `removed:<member>` on its root so a
sync leaves it out until reverted. Apply works from any actor of an
instance and also takes in actors hung off it since; Unpack unlinks the
whole instance. No prefab editing mode yet.

## Material and environment assets

`blockloom-core/src/linked.rs` is what prefabs, materials and environments
share: an `AssetLink` (source `ResourceRef`, sorted override paths), `mark`
(a changed path that differs from the file becomes an override, one put back
stops being one) and `merge` over JSON, paths at most two keys deep.
A `.blockmaterial` (`material_asset.rs`) is one `SurfaceMaterial`; an actor's
`Material` component carries `source` while it follows one, and keeps its own
copy so the runtime never reads the file. A `.blockenv`
(`environment_asset.rs`) is a scene's look, the `World` fields in `KEYS`; a
scene follows one through `World.environment`, saved as an `Environment`
scene component only while there is one. `commands/materials.rs` and
`commands/environments.rs` mirror `prefabs.rs`: create, assign, apply (file
then every follower), revert, unlink, `mark_overrides` before every commit
and `sync_*` on open, so a file edited outside the editor reaches its
followers. `.blocklighting` still links just a scene's lighting. The 2D look
(`Lighting2d`, `Post2d`, `Camera2d`) is a scene component too.

## Game settings

`MultiplayerSettings` omits `cohort` on all ordinary documents. The
existing strict decoder rejects unknown multiplayer keys, including
an arena in a reader that predates this feature. No conversion runs on
ordinary saves. A present `cohort` stores `profile` and `arena` and requires
multiplayer to be enabled. The map, star target, seed, cooperative flag
and gate interval are authoring data. The [match journal](arena-protocol.md)
lives outside the project. Build and game pack readers reject these
experimental rules until they have an explicitly compatible player.

Quality, input actions, the sound buses and the display output hold for the
whole game: `Project.settings` (`blockloom-core/src/settings.rs`,
`GameSettings`), saved in the index. Older documents kept them on every
scene's `World`; those load into `World::legacy_*` (never written) and
`Project::adopt_scene_settings` takes the default scene's values, so the next
save drops them from the scene files. A `set_scene_component` of one of the
four writes the project's settings. Project Settings draws them on its Game
page.

`settings.quality.vr_mode` defaults to `Default`. A nonzero
`vr_refresh_hz` overrides the [mode's target](vr.md#graphics-modes-and-frame-timing).
The active rate, frame counters and dynamic resolution changes live only
in the running player. `android.room_surfaces` is a separate opt-in for
project exports and is omitted when false.

## Components

An actor is a list of components, not a fixed set of fields
(`blockloom-core/src/components.rs`). `Place`, `Look`, `Render` and `Body`
each become the Bevy component they name when the runtime spawns the actor,
so removing `Body` really does leave it without a rigid body, and removing
`Look` leaves a positioned, scriptable actor with nothing to draw. Only
`Place` can't be removed: there is nowhere for an entity without a transform
to be. `actor.visual()` is therefore an `Option`, while `placement()`,
`physics()` and `visible()` fall back to a default.

Four components have no fixed-field ancestor. `Camera` attaches the world
camera to that actor - follow, first person or third person - and one project
has one of them, so adding it takes it off whoever had it. `Script` names a
Rust file (see Scripts in `blocks-and-scripts.md`). `Parent` names another actor this one hangs off (see
Actors below). `Custom` is a named bag of values the project invented
(`Health { hp, armour }`); the runtime carries it on the entity as
`CustomComponents`, publishes it through `sense::ActorSense`, and
`set <field> of <component> to` writes it back. Like a position and unlike a
variable, those writes last exactly as long as the run.

Components come and go mid-run, from a block (`attach`/`detach`) or from a
script. `engine.attached` is the one record of what an actor is carrying right
now - the document says what it *started* with - and
`world::apply_component_effects` is the only place that writes it. A `Body` or
a `Look` needs the dimension's own pipeline, so `dim2`/`dim3` pick those two
out of the same effect list and do the ECS half. Re-attaching brings back what
the editor authored, or that component's defaults if the project never had one.

Pre-component documents kept `visual`/`placement`/`physics`/`visible` flat on
the actor, and the world camera named the actor it followed. Both still load:
`Actor` deserializes through `ActorRepr`, and `Project::normalize` moves the
old `follow` onto its actor as a camera component.

## Type registry

Every built-in component and setting describes itself. `blockloom-schema-derive`
is a `#[derive(Schema)]` that reads the serde attributes (renames, tags,
`flatten`, `default`, `skip`) and emits a `blockloom_plugin_api::schema::Schema`
impl, so a type's schema is the shape serde writes. The field types are the
plugin ones plus `struct`, `map`, `optional`, `enum` (internally tagged or
external) and `opaque` (a type with no `Schema`, picked by autoref
specialization in `schema::__private`). `#[schema(...)]` adds drawing hints:
`label`, `unit`, `min`/`max`/`step`, `slider`, `multiline`, `color`, `asset`,
`actor`, `group`, `advanced`, `only_2d`/`only_3d` (the other dimension's
registry leaves the field out), `opaque`, `skip`, and `show_if`/`hide_if`
(`kind = Spot`, `kind != Rect`, `kind in [Point, Spot]`, joined with `&&`; a
field starting with `/` reads from the top of the component). A field's
default is the container's `Default` where it has one, else its serde
default.

`blockloom-core/src/registry.rs` lists them: `COMPONENTS` (name, label,
dimension, repeatable), `default_component(name, mode)`, the single-component
schema `component_type(name, mode)`, the world settings
(`world_fields`), the project's game settings (`settings_fields`), `to_json(mode)` (what `type-registry` returns, ids blanked so
it is stable) and checked writes (`set_component_property`,
`set_world_property`, `set_settings_property`, paths like `light.beam.motes.count`). The app's
`commands/registry.rs` adds the open project's plugin types (`plugins`) and
the generic commands: `type-registry`, `set-property
target=world|settings|actor:<id>/<Component> path=... value=...` (a built-in component
through `set_actor_component`, a plugin one through `set_plugin_component`, a
world setting through `write_world`, a game setting through `write_settings`, coalesced per path into one undo step)
and `add-component` (registry defaults; Script and Collider keep their own
commands). The typed `set_*` setters for a world or game setting
(`set_sky`, `set_fog`, `set_quality`, ...) stay as wrappers: each normalizes its
value and writes through `write_world` or `write_settings_with`, the same undo,
save and sync path `set-property` takes. MCP gets a `blockloom://types` resource, and `src/plugins.ts`'s
`typeSchema` turns any registry or plugin field into zod
(`integration.test.ts` checks every default fits).

`docs/reference/` (components, world, settings) is
generated from the registry by `blockloom-core/src/reference.rs`; rerun
`BLESS=1 cargo test -p blockloom-core --test reference_docs` after a schema change.

## Actors that come and go

An actor's id is what everything keys it by, and a run can mint ids the
document never had. `engine.spawned` holds those runtime-only actors and
`Engine::actor` looks there before the project, so one question finds any
actor at all - a clone answers about its shape, its physics and its components
exactly as the actor it was copied from does. The VM and generated program
issue `~1`, `~2` and so on in allocation order. The host has its own `~h1`,
`~h2` sequence for script requests while native logic runs. Both skip IDs
the project uses in any scene. Switching scenes or deleting an actor never
recycles a runtime ID. A new run resets the counters, so references across
runs need a separate session identity. Identical IDs depend on identical
allocation order.

`create a clone of` copies a running actor. The VM does the scheduling half:
`register_clone` gives the copy the template's compiled `Program` (an `Rc`
clone - one program, many actors), its name, its custom-block inputs, and its
own copy of the template's variables, lists and dictionaries as they stand.
A copy of a clone shares the original template's script identity even
after its immediate parent is gone. The VM then queues
`Event::Cloned`, which starts the copy's `when I start as a clone` strands at
the top of the next tick - by which time `apply_lifetimes` has built the
entity those blocks read through. The host does the world half: the clone is
the template as the editor authored it, standing where the template stands
now, carrying its live custom-component values and hanging off whatever it
hangs off. A clone shares its template's name, so `when I touch Ball`,
`broadcast` and `how many Ball there are` all reach every copy; `the actor I
made` reports an id, which is how a block means one clone in particular.
A compiled program does the same halves in the same order: its own `Actors`
table mints the id and queues the copy, and the host is handed the entity to
build (see Compiling the blocks in `docs/architecture/blocks-and-scripts.md`).

`create actor` makes something the document never had: a `Place`, a plain
`Look`, and no blocks at all. `delete` takes an actor out of the run - the
document is untouched, so Play puts an authored one back - and stops its
scripts. Deleting yourself ends the strand that asked where it stands, the
way `stop all` ends everything. Both blocks name an actor through a value
slot, so `the actor I made` can be dropped straight into one; `create a clone
of` names an authored actor, so it stays a dropdown.

The parent/child hierarchy is `engine.parents`, one entry per child, seeded
from every `Parent` component on a rebuild and moved after that by `set my
parent to` or a script. Rather than reparenting Bevy's transforms - which
would make every position in the engine relative to somebody and leave rapier
owning half of them - `world::apply_parenting` moves each child by exactly the
change its parent underwent this step: `child = (parent now / parent then) *
child`. A child that moved itself keeps that motion, a parent's turn swings
its children around it, and parents are walked roots-first so one pass carries
a move the whole way down a chain. It runs in `FixedPostUpdate` before
`record_poses`, so the parent's change includes what physics wrote and the
pose the renderer interpolates towards is where the child ended up. Loops are
refused where they would be made - `Project::prune_parents` on load,
`commands::check_parent` in the editor, `world::set_parent` at run time -
because a cycle has no root to start the pass at.

A `Parent` may also carry an `offset`, which is where the child stands in its
parent's frame. `Place` stays the one thing the world is built from, so the
offset is resolved into a world placement before anything is spawned -
`world::place_authored_children`, parents before their children so an offset
down a chain is measured against a parent that has already moved - and read
again whenever `set my parent to` hangs the actor off someone new, which
places it at the offset rather than leaving it where it stood. A `Parent`
without one - which is what a document written before offsets says - keeps
the world position its own `Place` gives it, at build and at run time both.
The local-position reporters (`my local x position`, `<actor>'s local x
position`, and the matching script reads) answer that frame live: the
parent's world transform inverted onto the child's world position, or the
world position itself for an actor hanging off nothing.

### Native portal fixtures

`RoomDoorway3.continuous` is an optional versioned extension of the
single source room's two-way link. Omission preserves the legacy document,
face fitting and crossing policy. The pilot stays out of the generic property
inspector. The native example generator writes separate game packs. Opening
the existing Doorways project never upgrades it.

The project index and embedded exports use physics schema 2 for continuous
portals and 3 for authored curtains. The highest requirement across all
scenes wins. `portal_base_schema` records the original 0 or 1 for loading.
Adding or removing either component marks the index for autosave. Before
writing a scene that requires a newer schema, the writer atomically raises
the guard on the old index. A failed save retains its scene references and
older editors refuse to load the new data. Removing both features restores
the ordinary schema, including an omitted default physics section.

`continuous.motion` is optional. Omission keeps both mouths stationary and
leaves existing portal documents unchanged. The two static room actors
define the rest poses. The mouth centres follow `velocity` and `to_velocity`
in world metres per second, each limited to 16 m/s. `period` defaults to
8 seconds and must be between 0.5 and 120 seconds. `angular_velocity`
and `to_angular_velocity` are world rotation vectors. The direction gives
the axis through the moving centre and the length gives the speed in
degrees per second, up to 180. All four vectors default to zero.

Both mouths start at rest position with the authored velocities. They
travel at constant speed for the first eighth of the period and reverse
smoothly around the quarter period. The maximum distance from rest is
the speed times three sixteenths of the period. The same formula gives
the maximum angle from the authored orientation. The second half mirrors
the first. Sampling always rotates the rest pose about the world axis.
The velocity correction includes the spin at each mapped contact point.

Admission checks separation over the full cycle. For rotating openings
it bounds the motion of each corner from the midpoint of an interval,
then subdivides uncertain intervals. If separation remains uncertain
after 2,048 intervals, Play and Build refuse the link. Move the mouths
farther apart or shorten the travel.

### Authored curtains

`ActorComponent::DeformableSurface` stores a version 1 rectangular rest
grid with 6 to 14 particles on each axis. Pins are column-major particle
indices. A nonempty target is a local actor ID. The empty string means
world anchors. Reset derives each socket in its target's rest frame.
The saved recipe contains the dimensions, mass per area, margin,
damping, wind acceleration, collision filter, colour and checker option.
The particle state, contact meshes and solver handles belong to Play.
See [authored fabric](physics.md#authored-fabric-studies-451-and-455).

## Finite materials

`Project.living.materials` holds an optional [field recipe](materials.md).
Actor bindings store IDs. Storage, controls, support relationships and link
priority travel with the recipe. Runtime quantities belong to the Living
save. The physics schema 4 guard covers both project folders and single-file
exports even if the switch is off. A new project omits the recipe.

## Optional simulation graph

A project can store one decorative simulation. In an index or a single-file
export, `systems` then holds `scripts` and `simulation` so a list-only reader
cannot open and strip the graph. Without a graph it stays a list or absent.
The editor and runtime exchange the two fields separately. The header diff carries the entire
graph through undo, partial save, the editor stream and runtime reload.
The graph travels with the project and uses no external shader files.
Game packs 9 and 10 carry the same typed source and its executable digest.
Version 10 also requires the continuous portal and cloth readers.
Build and pack opening compile it and compare the digest. Generated code
and live buffer contents are never deserialized as executable input.

Graph version 1 uses stable positive node IDs. Each node defines one
immutable version of a densely packed array of 32-bit words. The order
of IDs in an input list is the binding order. A Delay defines the previous
version from its initializer or the preceding accepted step. Its one input
specifies what to retain for the next step. Every other edge orders the
producer before its consumer. IDs break scheduling ties. The compiler
checks the entire graph, including connections to Delay, before building
initial data or generating one checked WGSL file per operation.

The revision digest covers the profile, output, policies, ordered
operations, inputs and generated kernels. Moving a node leaves the
executable unchanged. Positions still belong to the saved document.
The editor submits both the original and proposed graph. The backend
compiles the proposal and compares the original, project path and scene
under the edit lock before adding a single undo step.

## Baked room layouts

The native editor can build a detached 2D project from a
`layout::Spec`. Each slot names a persistent semantic role. The authoring
record maps room members and game roles to actual actor IDs and stores the
requested and realized plans separately. The scene contains ordinary Room
components, linked prefab members, static wall rectangles, player components,
an interface and editable blocks. No player reads the layout record.

A room occupies one 320 px cell. North and south walls own the corners.
Neighboring openings must face each other and span the center 112 px. The
analyzer reconstructs both sides from the actors, checks the actual motor,
triggers, masks and static bodies, then queries stock navigation before and
after removing gates in a detached copy. For each pair of passages that
meet at a right angle, it checks the mesh route between their outer centers
in both directions. Each segment must clear the measured obstacles by the
controller radius, skin and a quarter pixel for roundoff. The 20 px mesh
radius leaves extra space where the polygon cuts across a rounded corner.

The analyzer checks lowered game blocks and
searches the measured crossings with distinct flower bits. Recovery assumes
symmetric passage and permanent unlocks. The route skips all optional rooms
together. The pre-unlock closure excludes every protected room. Unknown
physics, behavior or dependencies stop the review.

Prefab paths identify the exact bytes generated by the stock prefab encoder.
The resource index supplies separate persistent identities. Changing style
rebuilds matching members through the normal override merger. Names, actor IDs,
positions and supported visual overrides survive. Deleted or replaced members,
source refreshes, pin conflicts and changes outside the checked domain require
review. The original project stays editable independently of these checks.

Opting into another arrangement keeps the mission graph and the position,
style and openings of previously pinned rooms. The search checks both
ends of a proposed passage against the pinned faces. The copy moves room
members, pickups, goal, spawn and attached artwork together. Gate rectangles
follow the new seams. Retained members keep their original actor IDs. Only
a pristine, unreferenced second wall piece may leave a closing side. A new
opening gets a new ID for its extra wall. Review compares the original and
candidate measurements and lists the position, source and membership
changes. An incompatible override or potential reference blocks adoption.

An explicit flower count change edits one original comparison in each
gate, the player objective strand and the bell trigger, plus the label
in the saved interface. The preview lists the original block IDs and both
objectives. The source and target must each pass their own lowered program
and reachability checks. No strand is regenerated.

Creator intent is optional. Hard limits cover actor count, route length,
the player target and control and text requirements. The native kit always
supplies both controls and cues. When required, the report includes the
sampled key vectors and initial text of the lowered interface labels.
A question with no accepted interpretation
returns Unknown. Preferences weight style matches and shorter routes.
The planner enumerates subsets of up to six suggested links. It checks the
resource graph for each, then embeds a promising graph with a bounded search
over neighboring cells, starting with the smallest domain. The two styles
have identical footprints. Placement and decoration use separate stable
room keys. A cutoff without a witness is Unknown. A checked incumbent at
cutoff has no claim of optimality. The independent scene check reconstructs
the accepted subset and tests the resulting geometry and behavior again.

An optional terrain limit uses the worldgen value field shared with VOXEL.
The seed, scale and minimum are part of the request. The field samples one
cell per room center on the X and negative Z axes. The checker recomputes
the levels at the accepted coordinates. With no pins the search has to try
valid starting cells as well, since moving the plan can change its levels.
This limit constrains the site of a flat room. It makes no claims about
walking on a 3D terrain surface.

Each review carries the normalized request digest, verifier version, scene
digest, measured solid bounds, the actual crossing graph, reserved player
radius and winning route. Reopening recomputes the evidence from the saved
project. Only a live preview reports whether its preference search finished.

## Creature authoring

`creature_kit::Rig` binds a family-scoped role path, socket and function
to an actor ID in a single saved scene. Its motion and behavior names
describe the baked strands. They never select runtime code. The offline
checker rejects duplicate bindings, missing sockets, cycles, dimension
mismatches and missing collision. The primitive cubic controls store
solid runs of eighth-metre cells. These runs do not specify subcells.
The other controls use native round shapes or a separate 2D chart.

An optional surface book in `surfaces.json` describes role-local
layers, material regions, stencils, pins and contact envelopes.
Layered cubic parts use a 3.125 cm lattice in each rigid part's
own frame. The baker writes its exposed faces into an ordinary mesh.
Only the optional occupancy trial groups those cells into 8 by 8 by 8
masks for the VOXEL provider. Smooth parts use textured single-scene
models. Planar parts use separate sprites and outlines.

`looks.json` pins an immutable index under `assets/creatures/editions`
by family, profile and digest. Its files are content-addressed.
[A part reference](../creature-references.md) resolves against a specific
edition. Physics, poses and actor IDs remain with the consuming project.
That project [asks by slot, side and size](../creature-wearing.md).
A part reference alone does not identify a live occurrence.

The [kit](../../blockloom-core/examples/creature_kit/README.md) keeps its
recipe, binding manifest and review ancestry beside the editable project.
Play reads only the normal saved actors. No optional authoring file changes
project loading, the pack schema or the runtime ABI.

The planar family editor uses the same kit. Its version 1 recipe gives the
family a UUID and parts monotonic numbers. Each plate has a named parent
face, a tangent offset and a fixed or sliding joint. An eye and telescoping
grip enable input and delivery. Inlays inherit their host's motion and
mirror in local coordinates. Size locks include pulse travel. Face locks
include ink and pattern. Selection only changes the chosen unlocked
parameters. It cannot add roles, wire actions or invent a new graph.

The compiler checks socket cycles, travel, overlap throughout the stroke,
the three coordinates used by DistanceTo and the carried item's swept
envelope. Its output is an ordinary two-scene project. The contact,
parent, save slot, input and scene blocks in the resulting project own
the encounter. Loading a project never invokes the compiler. A new
family revision is a separate project with its own save namespace.

### Surface finishes

An absent `SurfaceMaterial.finishes` is the legacy surface. A nonempty
list is one linked override, saved inside the resolved material and the
format 1 asset. Each entry targets a glTF material name or the whole
surface (empty name). Exact names take priority even at strength zero.
This is optional decoration. A reader ignoring it displays base PBR and
can drop the recipe on save. Use a current editor for editing.
