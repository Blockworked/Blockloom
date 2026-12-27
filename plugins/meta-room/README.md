# Meta room surfaces

Point a controller, hand or head at the physical room to position a game
object. This is an optional Blockloom engine plugin for standalone Quest
games. Graphics modes and passthrough work without installing it.

## Set up a game

1. Run `just meta-room-plugin` from the Blockloom source tree. Install
   `target/plugins/com.blockworked.meta-room` as a folder in Plugins.
   The plugin includes native code that runs in the game's process.
2. In Project settings, Android, enable **VR headset** and **Allow room
   surface requests in VR**. Enable **real room** on the VR player.
3. Add a **point at real surfaces** block to a player action such as
   pressing a button. Choose the source, the reach in metres and the
   kind of surface. Use **live depth** for the current environment on
   supported devices or **room layout** for planes already saved in
   Space Setup. The plugin never starts a room scan.
4. Build the Android game from the matching Blockloom source tree with
   the Android tools installed. The export builds the plugin into the
   game's own player. Use the same code and tools to rebuild after
   changing the plugin.

## Read a hit

Wait for **room surface status** to say `ready`. Test **pointing at a real
surface?** on every frame before using the hit. A hit gives game coordinates
X, Y and Z, a unit surface normal and the distance from the pointer. **Name of
real surface hit** gives the headset's label for a saved plane when available.
It gives empty text for live depth. Move a local preview to the hit, then
confirm its placement with a separate action. A moving head or hand can lose
the surface at any time. Use **stop pointing at real surfaces** when done.

| Status | What the game can do |
| --- | --- |
| `off`, `paused` | Wait for a request or resume. |
| `permission requested`, `starting`, `finding surfaces` | Wait and keep the preview hidden. |
| `disabled`, `passthrough off` | Check the Android setting and the player's real room option. |
| `tracking lost` | Wait for tracking or choose another source. |
| `no layout`, `layout unavailable`, `depth unavailable`, `timed out` | Offer another source or let the player place objects in the virtual world. |
| `denied`, `unsupported`, `unavailable` | Keep the game playable without the room. |

The headset decides what it supports and whether to grant spatial data
access. The plugin asks only for a started pointer in a focused game with
passthrough. It holds room geometry in memory and releases it on stop,
loss of focus or session end. It never reads camera images. Game scripts
can read hit coordinates and labels, so keep them local and out of logs,
saves and multiplayer messages. These readings can be incomplete or stale.
Do not use them for physical safety or boundary detection.
