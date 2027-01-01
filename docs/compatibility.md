# Compatibility policy

What Blockloom promises from 0.1 until 1.0, and what it doesn't yet.

## Projects open in later releases

From 1.0, a project saved by any Blockloom release opens in every later
one: loading migrates older documents forward (`project.rs`'s `migrate_*`
steps, and `physics/migrate.rs`), so a newer editor never refuses an older
project, and a change that can't be migrated is a bug, not a policy. Before
1.0 a format change may drop older saves instead: the scene's own interface
is saved only as a UI v2 tree, and a scene or interface asset in the flat
form from before v2 no longer opens (the error says so). Opening a project in a newer
editor can upgrade it: once saved there, an older editor may not open it
again, and the Dashboard says which editor a project was last saved with.
Going backwards is not promised.

A built game is a snapshot. It keeps running as built, whatever the editor
does later; rebuild it to pick up a newer engine.

Existing 2D and 3D doorways keep their physics and pack version. A project
with `doorway_3d.continuous` needs at least physics schema 2 and game pack 7.
A project with `DeformableSurface` needs schema 3 and at least pack 8, including
when both features are present. Older editors refuse the project. Removing
the last curtain or portal restores the lowest applicable version on save.
The portal's version 1 settings
take `rotation` and `to_rotation` in XYZ degrees. Use one two-way link per
opted-in 3D scene and a matching desktop player with multiplayer and VR off.
Rebuild export platforms and Android players with the editor so their pack
version checks agree.

A project with a [star system](star-systems.md) writes it beside its scripts
in `systems`, which no editor before it reads, and asks for physics schema 5.
Its game pack is 15 and its protocol 59, so older editors, players and hosts
refuse it before they change anything. A system that is turned off stays in
the project and the pack version goes back down. Take it out and save, and
the project is what it was before. A project that never had one is written
byte for byte as before. A save that holds a system's run keeps it under a
format number of its own: a player that doesn't know that number leaves the
run as it is and waits for **start over**.

Existing projects stay on server authority. Their saves omit
`multiplayer.cohort`. Choosing an [arena](multiplayer-arenas.md) writes
that optional field. Editors with the older strict multiplayer reader
refuse the new settings. Switch back to server authority and save in
the newer editor to remove the arena. Keep a separate copy if you want
to keep the map. Arena sessions require the same Linux x86-64 player
binary, project identity, rules and content for their entire lifetime.
They use a separate invite format and cannot be exported as game packs.

## Interfaces may change before 1.0, with a note

These are versioned and can break between 0.x releases:

- the script ABI (`ABI_VERSION`) and the compiled-logic ABI
  (`LOGIC_ABI_VERSION`), which scripts and compiled blocks are built against;
- the plugin ABI and plugin manifests (`blockloom-plugin-api`), including
  engine plugins;
- the editor/runtime protocol (`PROTOCOL_VERSION`) and the LAN schema, which
  only ever have to match their own release;
- the shell and MCP commands, and the `.blockui`, `.blockstyle` and other
  asset formats beyond what project migration covers.

When one of these breaks, the release notes say what changed and what to do
about it. A script or plugin built for another ABI is refused rather than
loaded wrong (the runtime and the plugin host both check the version):
rebuild it, or update the plugin. Since the check is exact, any ABI bump,
an addition included, means rebuilding what was built against the old one.

Compiled logic ABI 43 carries records and lists across variable and reporter
calls. Rebuild native compiled logic built against ABI 42 for a newer player.

Plugins declaring the `edit_scene_component` command, using the `guide`
mesh blend or sending the `preload_tiles` effect need an editor and player
that understand those variants.
Rebuild the desktop player alongside the editor. Existing plugin commands,
opaque and translucent meshes keep their encodings. These additions use
the plugin JSON interface and leave the native calling convention intact.

Compiled logic ABI 44 adds emitter controls and score intensity. Rebuild
compiled logic with the matching editor. Editor protocol 43 carries these
blocks and their soundscape settings in project loads. LAN schema 8 carries
the new sound effects. Update the editor, runtime and guests together.
Existing projects keep global fallback for a missing emitter, cut recorded
echoes at EOF and retain silent weather loops until explicitly changed.
New scenes and scenes missing a reverb route use the sound effects bus.
A saved empty route keeps the scene dry. An explicit **set reverb to**
block uses the sound effects bus when the route is empty.

Compiled logic ABI 44 still loads. New libraries also export
`blockloom_logic_scene_v2` to preserve generated actor identities across
scene changes. If the symbol is missing the player uses the VM at a
scene change. Generated actor IDs can change between runs. Store an
authored ID for a reference that needs to outlive Play.

Editor protocol 44 adds headset status and spatial screen selection and placement.
LAN schema 9 includes headset input, poses and held actors alongside the sound
effects. Rebuild both sides together before playing with a headset.

Editor protocol 45 carries the VR graphics mode, refresh preference and
Android room opt-in in project loads. Rebuild the editor, player and any
project runtime together. Older projects keep the headset's default rate
and leave room access off. Performance readings stay on the local player.

Script ABI 57 adds player join and leave events and multiplayer input
queries. Rebuild native and WebAssembly scripts, and handle new events in
exhaustive matches. Editor protocol 46 adds control over new joins and
private relay hosting. Direct invites keep the original
format. Relayed invites and host passes have their own versioned prefixes.
LAN schema 13 checks the exported game content and associates input,
effects and snapshots with the current scene. Rebuild the host, all guests and any
dedicated server from one copy of the project with the same editor.
Multiplayer stays off for existing single-player projects. Older Android
settings keep automatic orientation, the system screen timeout and backup.

Editor protocol 47 lets the editor ask which blocks run, wait and fail
(`WatchBlocks`, `Blocks`). Rebuild the editor and runtime together. Projects
and built games don't change.

Editor protocol 47 also carries what each character is up to while a game plays,
and project loads with Job spots, narrow passages, a Brain's memory and pick,
and a walker radius. Rebuild the editor, player and any project runtime
together. Older projects open with the defaults: a Brain remembers for 10
seconds, but its tree does nothing with that until it has a step that does.
Three things move differently: an actor with a Character controller now walks
its routes through it, triggers no longer block a route, and a top-down motor
brakes when its steering stops.

Editor protocol 48 carries a project's living world, what the Living world
panel looks at (`WatchLiving`, `RestartLiving`) and what it sees. Rebuild the
editor and runtime together. A built game with a living world is pack version
6, which older players refuse rather than run without it. Games without one
are packed as before. The world is saved beside the save file in a folder of
its own and has its own format version.

Editor protocol 49 admits the optional continuous doorway record and
authored curtains in a project load. Use a matching runtime with the editor.

Editor protocol 50 carries an optional decorative simulation graph. Rebuild
the editor and runtime together. A game with just a graph uses pack 9, which
older players refuse. Without a graph the project index and pack versions
stay as before. Folders and single-file exports with a graph store scripts
and the graph together under `systems`. Editors that expect a script list
there refuse to open these files. To use an older editor, remove the
graph in a separate copy first.

Protocol 51 combines these features. A game using a decorative graph
together with a continuous portal or curtain needs pack 10. This prevents
a reader for one of the two features from dropping the other. A graph on
its own still uses pack 9. The player checks versions before loading and
accepts packs 1 through 11, and 13 for creatures. Pack 12 is for checkpoint games.

Protocol 53 adds [finite material fields](architecture/materials.md).
A saved recipe, even with Living world disabled, needs project physics
schema 4. Removing it restores the previous guard. An enabled field needs
pack 11 on the ordinary desktop player. Living saves use format 2 for
the field alone, or format 3 for an explicit shared plugin checkpoint.
Earlier Living saves still open with their original recipe. Start a new
world to change the field or clock. Rebuild the editor and player together.
The optional VOXEL tank also needs the native mass installation capability
and a version 12 VOXEL checkpoint. A project without these features keeps
its prior save and pack versions.

Protocol 55 tells a run which seeds its [World generators](worldgen.md) grow
from, so a server grows its client's world. Rebuild the editor and player
together. The save and pack versions stay as they were. An editor or player from
before it can't read a project with a World generator in it; one without is
unchanged.

Protocol 57 carries [creatures](creatures.md) in a project's living world and
what the Creatures panel sees of them. Rebuild the editor and player together.
A game with creatures is pack 13. Older players refuse it, because they would
leave the bodies out. Its living world is saved in format 4, or 5 and 6 with
finite materials, and holds the recipe of everybody who was born, so editing a
family never changes who is alive. A project without creatures is saved, sent
and packed as before.

LAN schema 14 tells a guest the solid of every part besides its look. It covers games
without creatures too, because every actor's entry has the new field. Schema 13
and 14 refuse each other when they connect, so rebuild the host and every guest. A family
that wears a creature kit names the one edition inside its recipe, so a player from
before there were kits refuses a save of one, and would show the family plain in a
project. A family without a kit is named and saved as it was.

The graph has no required gameplay mode. A player without compute can run
the CPU visual or hide the effect, as selected on the graph. With a graph
attached, gameplay reads zero for scene luminance and the manual post
exposure for EV, even if the effect is hidden. Camera metering remains
available to rendering. This keeps pixels from changing game inputs.

Projects may now carry a Pathfinder, a Crossing, a Moving deck or a Deck stop on
an actor, which older editors and players don't know. Rebuild the editor,
player and any project runtime together. An actor without a Pathfinder walks
as it did. One thing moves differently for everyone with a Character motor:
stepping off a moving body onto still ground, it counts as standing on that
ground at once and is no longer carried.

## Blocks stay

Blocks a release shipped keep working in later 0.x releases. Where one
changes shape, project migration rewrites it on load, the same as any other
document change.

## After 1.0

Semantic versioning: no breaking change to the ABIs, the protocol between a
release's own parts aside, without a new major version.
