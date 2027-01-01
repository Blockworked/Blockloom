# Native multiplayer

Desktop and Android games can play together over QUIC. The host simulates
the game. Each guest runs a matching local build, controls a player, and
receives updates from the host. You can host from a game, the editor, or a
dedicated server. A diagnostic viewer can follow snapshots alone.
For separate networks use a reachable server or a [private relay](#private-relay).

This guide covers the **Server authoritative** profile. For the optional
integer rules, map editor and two-window demo, see [Two-player arenas](multiplayer-arenas.md).

## Try the co-op game

1. Create a 2D or 3D **LAN co-op** project. Keep one copy of the project and
   export it for both devices. Two separately created projects have different
   IDs, even if they came from the same template.
2. Use **Play** on desktop or install an [Android build](android-play.md).
   Put both devices on a network where they can reach each other over UDP.
3. On desktop press H to host. On a touch device, open **Multiplayer** and
   choose **Host for anyone on this LAN**. The example announces the game
   to everyone on the network. Only try this on a trusted network.
4. Press J on another desktop or select the matching game on a touch device.
   Use the direction keys or touch stick to walk. Players share the gems.
5. Open **Playing** to leave, or **Hosting** to remove a guest or stop
   hosting. Leaving returns the guest to a fresh local run. The host keeps
   playing when a guest leaves. Switching away from an active game on Android
   closes its network session and releases the guest's seat.

## Configure a game

Turn on **LAN multiplayer** in **Project settings > Multiplayer**. Set the
guest limit (1 to 16, default 8) and a UDP port (default 7777, or 0 for a
free port). Changes apply to the next run. Older projects default to off.
An ordinary single-player Android build uses the offline player, has no
multiplayer menu and requests no INTERNET permission. The web player does
not support native LAN games.

Stop the run, then open **Project > Multiplayer** to check each player in
the active scene. If one actor has an enabled Player 1 motor and controller,
choose **Add player** for the next guest. The new actor gets its own motor,
controller, color, input actions and blocks to show and enable it when that
guest connects. Move it to a safe spawn point. Player 1 keeps its original
scripts and camera. Repeat in each playable scene.

For an existing cast, **Add missing actions** fills in each player's action
copies and preserves your existing bindings. Assign each guest motor to
the corresponding player and add join and leave blocks as needed. Both
commands are undoable. Multiplayer supports up to 64 base actions, each
with a name of 1 to 64 bytes. Reserve names ending in a space, P and a
number for player copies.

On a phone, automatic controls follow the assigned player. For example,
give Player 2 an `Interact P2` action and use it in a block. The guest
sees the local `Interact` button and the host receives `Interact P2`.
Keep host tools on Player 1 without guest copies. Raw key events stay
local. Use named actions for anything guests need to do. Changing seats
releases held controls and rebuilds the buttons for the new player.

**Announce on LAN** defaults to off. Leave it off for private sessions.
Anyone who receives an invite can try to join for the life of the session.
The invite contains a certificate fingerprint, a 256-bit admission secret,
a content hash and the host address. Share it through a private channel.
A recipient can share it again. Removing a guest frees that seat. To revoke
an invite, stop hosting and start a new session.

On Android or desktop the built-in menu can copy a private invite or read one with
**Paste invite or host pass**. Check the host address before tapping **Join**. Use
**Next game** or **Next guest** to cycle through multiple entries. Choose
**Hide built-in multiplayer menu** for a game with its own lobby. In a
desktop export, F8 opens or closes the menu even when the camera owns the
pointer. Click a button or use Up, Down and Enter. Escape closes the menu. On Android, use Back to close it.

On Android, copy the invite **before anyone joins** to send it through another
app. The copy button counts down the 60 seconds you have to return.
While the game is in the background the host pauses joins
and LAN announcements. This works once per copy and only for
an empty room with joins enabled. If the phone stops the game, the network
changes or you run out of time, host again and send the new invite.

For nearby players choose **Show private QR code** on the host. On the
joining phone, use its camera or a trusted QR reader to copy the text.
Open the game and choose **Paste invite or host pass**. This keeps the Android host
in the foreground so its session stays open. Hide the code after scanning.
Anyone with a picture of the code has the invite. Keep it out of recordings
and store screenshots. The game needs no camera permission.

Choose **Pause joins** to keep a session running with the current players
only. Discovery stops and existing announcements expire within a few seconds.
**Allow joins** restores the original invite and configured discovery mode.
For a private group leave announcements off from the start.

In the desktop editor press Play, then **Project > Multiplayer**. Enter the
numeric address of the intended network interface and port, for example
`192.168.1.5:7777`. Choose **Host game**. The panel can copy the private
invite, show guest IDs, disconnect a guest or stop hosting. To connect to
another game choose **Paste invite or host pass**, check its address and choose **Join
game**. Joining replaces the current run. Use **Leave game** to return.
Closing the panel keeps the session running. Stop hosting before applying
edited content to the runtime.

The attached shell exposes the same controls. Treat `session-status` output
as private while hosting.

```text
set-multiplayer settings={"enabled":true,"max_guests":4}
# While stopped, prepare a scene with one Player 1 motor.
add-guest-player player=2
add-guest-actions
# Start a new run after changing the capability.
open-lan bind="192.168.1.5:7777" max_guests=4
session-status
lock-lan locked=true
kick-guest id=1
lock-lan locked=false
close-lan
# On a guest running the same game
join-lan file="join.txt"
leave-lan
```

Opening takes effect at the next settled simulation tick. Read
`session-status` for the result. Wildcard and multicast addresses are refused.
Blockloom does not change firewall or router settings.

## Dedicated server

In **Project > Build a standalone game**, select this computer's desktop
target. Check **Build a dedicated server**. This creates a separate ZIP
with the headless executable, the sealed game and a README. Build on the
OS and architecture of the machine that will run the server. Build each
player separately from the same project with Workbench turned off.

For an open project in `blockloom-shell` run
`build-game path="/builds" dedicated=true`. When working from source,
build the server beside your shell with `just server` for a release shell
or `cargo build -p blockloom-runtime --bin blockloom-server` for debug.

Unpack the server ZIP. From that directory on Linux or macOS try this.
On Windows run `.\blockloom-server.exe` with the same arguments.

```bash
./blockloom-server --game . --data ../pond-test --bind 127.0.0.1:7777
```

Use a private writable save folder per server, outside the game build.
You can also point the installed `blockloom-server` at an ordinary sealed
desktop export with `--game`. It runs the same simulation without a display.
Review the [engine license](../LICENSE) and plugin licenses before
distributing a build or running a public service.

In another terminal in the same folder, join with a matching player build.
The invite file keeps the secret out of process listings and shell history.

```bash
"/games/Pond Game (Linux x64)/Pond Game" --join-file ../pond-test/join.txt
```

For other machines, bind to the intended interface and privately transfer
the contents of `join.txt`. A phone can paste the invite. If the server is
behind an existing UDP port mapping, use `--advertise <IP:port>` for the
address in the private invite. The destination must already be reachable.
For an outbound-only connection, use a host pass instead. For LAN
discovery, enable announcing in the project and add `--announce` on startup.
The server owns its socket even when the game's blocks request a new host.

Use `--max-guests` to reduce the project's limit. All connected players count
toward it on a dedicated host. The first gets Player 1. Use `lock` and
`unlock` to control new joins. Use `status` on
standard input to see the server tick, guest IDs, player numbers, last
input ticks, transport statistics and how far a
[living world](living-world.md) has got (`livingWorld`) in JSON. Use `kick <id>` with the
connection ID, and `stop` for a clean shutdown. The server locks the save
folder and creates the invite exclusively (owner-only on Unix). It removes
the invite on clean exit. A service manager can send SIGTERM on Unix.
Use `--invite-file` to choose a different private
path. After a crash, check that the server has exited before removing a
stale invite. Never put saves or an invite inside a build you distribute.

Use sealed games and portable plugins on this server. An engine adapter
needs a player with that module linked and is rejected by the stock host.

## Private relay

Use this when both phones can reach the internet but neither can accept
incoming connections. One computer must be reachable over UDP. It can
serve multiple private rooms and does not need the game. Players still
need matching builds with multiplayer enabled. Blockloom provides no
public matchmaking service or automatic port forwarding.

On the relay machine run the server from an export with `--relay`.
Choose a private working directory and a **new** folder for host passes.
For a local test try this.

```bash
./blockloom-server --relay --bind 127.0.0.1:7780 --passes ../passes --rooms 2
```

Alternatively, build `just relay` from source and use
`target/release/blockloom-relay` with the same flags, omitting `--relay`.
For a deployed relay, bind a specific network interface. When the public
address differs, add `--advertise <public-IP:port>`. Confirm both devices
can reach that endpoint over UDP. Limit who can reach the service, monitor
resource use and budget for traffic in both directions. Use `status` and
`stop` on standard input. Ctrl+C or SIGTERM on Unix also stops the relay
and removes its unchanged pass files. The default is one room, with a limit of 32.

1. Send one `host-N.txt` privately to each **host**. A pass authorizes
   one active room at a time for the life of this relay process. Keep
   the originals private. The relay writes owner-only files on Unix.
   Use a folder restricted to your own account on Windows.
2. Copy the contents of the pass. In the game menu or editor Multiplayer
   panel choose **Paste invite or host pass**. Check the endpoint and select
   **Host via**. No call is made until you confirm. On a dedicated server,
   replace `--bind` with `--host-pass ../passes/host-1.txt`. Omit
   `--announce` and `--advertise` on the game server.
   The editor shell accepts `open-relay file="../passes/host-1.txt" max_guests=4`.
3. Once connected, share the new **game invite** with guests.
   Guests use **Paste invite or host pass** and **Join**, or launch a
   desktop player using `--join-file`. Even if the project announces on
   LAN, a relayed room always stays private.
4. Stop hosting to invalidate this invite. Use the same host pass again
   to start a fresh room. After a dropped connection allow time for the
   relay to release the previous session. Restart the relay to revoke
   all passes. A restart requires sending new passes to the hosts.

The relay can see endpoints, timing, packet sizes and room membership.
The game connection remains encrypted between players and host with its
own pinned certificate and admission check. The relay receives no game
admission secret. A relay outage ends the connection. There is no fallback
that opens a listener or announces the game on LAN.

## Diagnostic viewer

On another desktop, launch the primitive spectator view (see Playing as a
guest below for the game itself):

```bash
target/release/blockloom-runtime --join-file ./join.txt --trusted-build "$CONTENT_HASH" --spectate
```

Supply the content hash through a trusted channel. It is the invite's final
hex field. This viewer does not execute game code from the network or load
remotely supplied assets. It draws rectangles/circles in 2D and
cuboids/spheres/capsules/planes in 3D using a fixed spectator camera; an actor
with any other look is left out (logged once). It is a diagnostic spectator
view, without the host's camera, UI, lighting, material graphs, animation or
other presentation effects.

To see plugin worlds (voxels), give the guest a local build of the same game:
pass `--game <build folder>` with `--spectate`, a trusted hash and an invite.
The view then opens that build's shipped plugins (an engine-tier plugin such as
voxel is linked into the build's player), starts them as a preview with the
pack's records, hands them the host's synced regions through `sync.apply` and
draws the meshes they answer, framing the camera on the first world. Plugin
code only ever comes from the local build; the host sends data, which the
plugin checks (voxel refuses a world whose settings differ from its own).

```bash
"Pond Game (Linux x64)/Pond Game" --join-file ./join.txt --trusted-build "$CONTENT_HASH" --spectate
```

The text inspector accepts all look types and reports replicated actor poses:

```bash
target/release/blockloom-lan "$LAN_INVITE" "$CONTENT_HASH"
```

Stop/Start/Load and runtime shutdown close the listener. Close LAN disconnects
guests while the host continues; the endpoint drains close packets for up to a
second. Reopening makes a new identity and admission token.

## Replication contract

The LAN schema version (15) is independent of the editor protocol. A guest first passes
pinned TLS, then schema/content-hash and constant-time admission-token checks.
Guests can send seat input, acknowledgements and heartbeats. They cannot
submit administrative commands.

At a settled fixed-step boundary the host captures scene epoch, logical step,
game time in nanoseconds, pause state, dimension and live actors. Actors carry
stable ids, clone template ids, settled translation/rotation/scale, linear and
angular velocity, last reset tick, visibility, authored name/look and live
parent id. A color set during play travels as four RGBA bytes, so a late
joiner or spectator sees the current color without replaying earlier changes.
Presentation metadata also records the runtime creation flag,
speech, controller availability and a bit set for supported components. It
travels as inert JSON inside a bounded binary frame.
The host never sends script graphs, private variables, save data, plugin
state or executable libraries through these actor records.
The component list covers Render, Look, Material, Light, Animation, Sprite,
Emitter, Trail, Camera, Parent, Body and Joint. Custom component values,
visual-effect history, terrain edits and animation playback times
are outside the actor snapshot.

Once a game edits a tilemap the host shares its final cells in pages of
512, including any autotiled edges. A second edit sends only the pages
that changed. Guests use the resolved map ID and actual cells, even on a
rotated or moving map. This also refreshes the local map collider.

When a player joins, the host replays the scene's public interface changes
to that player. This covers showing, hiding, deleting and editing elements,
screen visibility, theme and pause. Repeated writes to one property keep
only the latest value. Limit this to 4096 entries or 512 KiB per scene.
Local key presses, form input and focus are outside this replay. Treat
everything your scripts explicitly show on a shared HUD as public.

A reliable stream sends one baseline/update at a time. The next delta compares
to the state the guest acknowledged applying, with explicit creation/update and
removal records. Each guest finishes one multi-frame snapshot before picking up
the newest one. A rapidly changing first region cannot starve the last one.
An oversized delta of removals restarts from a bounded baseline.
A scene epoch change forces a full baseline. Clients validate and
apply whole frames atomically, then acknowledge. The native transport repairs
loss and reordering. Per-tick motion travels separately over datagrams.

Plugins can replicate their own state as regions (schema 2). Every six fixed
ticks the host asks each hosted module `sync.sections` with the generation and
revision it last answered; a module without the op is skipped for the run.
Each answer's identity and sections become regions keyed `plugin/identity` and
`plugin/<key>`, and a new generation drops the plugin's old ones. A guest gets
a region again only when its revision or bytes change, and removals are sent
explicitly. Regions that don't fit one frame beside the actors are staged:
each frame carries as many as fit, the guest acknowledges that partial state,
and the next frame continues from it.

Plugins can opt into atomic snapshots. The host divides their JSON into
pieces and sends a tagged batch marker over the same stream. The marker
identifies every piece by name and transport revision. Each guest
reassembles complete records and calls `sync.apply` only for a matching
set. It retains the last accepted snapshot until application succeeds.
VOXEL sends edited sections with cell revisions, part IDs, paint and water.
The guest generates unedited land from the same settings. It can continue
meshing while the host is idle. Guests load textures from the local
build, and `blockloom-lan` reports physical region counts.

Limits: 16 guests, 1024 actors, 16384 regions of at most 384 KiB each
and 128 MiB in total, 1 MiB per complete frame, 256-byte identifiers,
32 KiB per actor's appearance, finite pose/velocity fields. The transport also
bounds queued reliable bytes. Admission or acknowledgement stalls time out;
heartbeats cannot prolong an unacknowledged state transfer. Exceeding replication
limits closes LAN and reports the error, leaving the authoritative game running.
These are implementation bounds, not measured capacity claims.

The content hash covers the engine version, LAN schema and a canonical
project document without Android packaging settings or the editor's active
scene selection. The comparison includes every scene and the boot scene ID.
Multiplayer exports
carry a digest of source assets (including scripts), terrain and locked plugin
identities, computed before platform-specific baking. Scene data comes from
the loaded project. This catches accidental mismatches across platforms. It
does not prove that a peer is running an unmodified executable. The server
retains gameplay authority. Use `--trusted-build` to add a separately supplied
expected hash. A playable join always checks the local game.

## Seats and input

An integrated host reserves seat 0 for its own player. Guests get the lowest
free seat starting at 1. A dedicated host has no local player and allocates
from seat 0. Every guest receives its seat before its first state. It sends its
own actions by base name (`Jump`, `Move`) and its view (camera yaw, and the
body yaw a first-person camera turns, each optional) once a fixed tick,
numbered by its own tick counter from 1 (`server::sample_tick`,
`LanClient::send_input`). A quick tap between ticks produces one predicted
sample. The host sees the tap if that sample arrives. Taps of the same
action within one tick count once.

Each input frame includes up to 8 ticks including the newest, with identical
samples grouped together. It travels in a datagram or, if too large, on the
stream. This history covers short gaps in delivery. A sample allows at most
64 actions, names up to 64 bytes and finite values within 10000. History
starts at tick 1. Invalid samples drop the guest. The host ignores duplicate
ticks and input from an earlier scene. The seat assignment and every input
frame include the scene epoch. A new epoch clears queued input, held
actions, view angles and the guest's retransmission history.

The host accepts up to 120 ticks ahead of the last guest tick it applied.
`LanHost::step_input` takes the oldest pending sample and a second if more than
four remain. A gap too long for the eight samples to cover can lose a
tap. When two guest ticks land on one host tick, the motor gets each in
order and a block can see a press and a release together. A snapshot's
`SeatState::input_tick` identifies the last guest sample the host processed.
It cannot tell you which earlier samples reached the host or which
gameplay actions succeeded.

During a short gap the last levels hold. After 30 consecutive host steps
with no sample (half a second at 60 Hz), controls, view and headset clear
without firing button edges. A late duplicate cannot renew the hold. The
next frame with a newer tick supplies a fresh baseline even if its entire
history lies beyond the 120-tick window. The host keeps only the newest
level available at that step. Buttons down at this baseline and their
values stay neutral until released. Each action rearms independently.
`LanHost::input_continuity` reports whether the seat has expired, is
waiting for releases, or is live. The guest follows host poses until
all blocked actions clear and it gets a fresh motor state. This recovery
uses the existing schema 13 frames. The timeout counts host steps with no
new sample. It cannot tell how old a sample was when it arrived.

The host feeds a seat's actions in as that player's action copies (`Jump P2`
for seat 1), in place of the local pad, so a character motor or player
camera set to that player follows the guest. A motor set to that player
moves relative to the guest's camera and turns with the guest's first-person
view (`server::SeatViews`), not the host's. An action the guest hasn't sent
reads as released. `when player joins`/`when player leaves` fire on the host
with the player number (seat plus one), and `player count`/`player connected?`
read the seats. [Scripts](script-api.md#multiplayer-abi-57) get the same
player events and can read player numbers, movement, jump and host status.
When a guest exits normally it sends a close packet so a returning player can take the
vacant seat. An abrupt disconnect or lost close uses the idle timeout.

## Host an exported game without a window

Use a native export with multiplayer enabled. Set `BLOCKLOOM_DATA_DIR`
to a separate writable directory for this world. Start the exported
player in a terminal. For example, on Linux with a game called Harbor,

```sh
BLOCKLOOM_DATA_DIR="$HOME/Games/Harbor-server" ./Harbor --dedicated
```

The default listener uses an available port on 127.0.0.1. For a second
machine, add `--bind` with the host's numeric LAN interface and port.
The host skips discovery and ignores in-game attempts to change the
listener. With a compatible local player, `--game` selects another
export folder. The server takes an exclusive lock in the data directory.
Give each test client its own directory.

The first JSON line with event `ready` includes the private invite,
project build hash and address. Keep that line private. Use the same
game export on the other machine and the join instructions below.
Guest player numbers begin at 2. No one supplies input for player 1,
so provide guest controls for actions the game needs.

| Console command | Result |
| --- | --- |
| `status` | Read guest IDs and player assignments, simulation tick, pause state, scene, region count and plugin revisions. |
| `kick 3` | Disconnect guest ID 3. Read the ID from `seats` in the status line. |
| `stop` | End the game and let plugins finish saving. Ctrl+C also requests an orderly exit. |

This mode needs CPU simulation and atomic section sync from each plugin.
For VOXEL use a 3D cubic world, CPU meshes and unpacked terrain. Guests
render their local copies. A server has no display receipt. Use a
collision-qualified surface pick in host code. Enable persistence in
the project to retain the VOXEL checkpoint. A restart starts scripts
again and requires a new invitation.

Players in VR (since schema 9) also send their headset: the newest input frame carries
its head, hands, grips and sticks (at most 160 bytes, not repeated for older
ticks). The host sends everyone's back as a datagram each tick (frame 9) with
where each player's room stands, and what every hand holds in the reliable
snapshot (`Snapshot::held`). A seat in a headset gets no motor state, so its
client doesn't predict. See Other players in
[architecture/vr.md](architecture/vr.md).

## Playing as a guest

A guest with a local build of the same game runs that game as a client of the
host (`lan/remote.rs`, a `ServerLink` like the integrated server): its own
world builds the document, sends its seat's input, applies each tick's effects
the host publishes (frame 7 carries the scene epoch, tick and JSON effects)
and takes the host's poses. Saves and plugin calls stay on the host.
Effects wait for a matching scene baseline, so an opening message reaches
the new interface even if the connection is slow. Its camera follows the
rig's settings on its own seat's actor: the first actor, by id, whose
player-driven motor or player camera names that seat. Without a build beside
the runtime (or `--game`), or with `--spectate`, `--join` opens the diagnostic
viewer above instead.

A playable guest also consumes complete plugin regions. The link opens
the participating modules from the local loadout, with preview records,
read-only project data and an empty read-only save store. Only presentation
hooks run. The host simulates fluid, joints, pilots and moving bodies.
The guest rebuilds geometry, follows the supplied poses and streams pages
around the project's viewers. Body geometry and poses arrive at the region
cadence, separate from per-tick actor motion. The cursor is per connection
and scene epoch. A rejected snapshot ends the link with a diagnostic.

Use game actions to request changes. The guest sends an input sample,
the host fires its player-specific action and a host block decides which
cells and materials to edit. No guest command can submit a grid replacement.
The [Signed dock](../plugins/voxel/samples/signed-dock/README.md) sample
has two seats competing for the same empty cell.

```bash
"Pond Game (Linux x64)/Pond Game" --join-file ./join.txt
```

A guest that joins late catches up from the snapshot's roster
(`server::catch_up`): clones the host made earlier are cloned from their
template, and authored actors the host already deleted go. A roster from a
different scene is skipped. If newer effects arrived first, the guest keeps
the affected actors' changes while catching up on everyone else. The guest recreates
actors made by `create actor`, repairs parent links as entities appear, and
updates speech, controller availability and supported attachments. It
predicts its own player and smooths other actors' motion.

## Hosting and joining from a game

Blocks in the Players section (verbs, `blockloom-core/src/verbs.rs`) run a
LAN game without the editor. `open game to LAN` binds this machine's LAN
address (`announce::lan_address`, loopback with no network) on the project's
port, up to its guest limit; `close LAN game` closes it. `join LAN game`
takes a number from the games found (1 is the first), a game's name, or an
invite: the blocks' world turns it into an invite (`lan_verbs`) and the
playing world joins with its own content hash as the trusted build
(`server::switch_link`), so only the same build gets in. Joining leaves the
world's own run, stops its own server and LAN game, and starts the run over
as a client; when the host closes LAN or drops, the guest goes back to its
own game with the reason in the log. These verbs never reach LAN guests.
`LAN games found`, `name of LAN game` and `hosting LAN game?` read the
snapshot (`Sensors::lan_games`, `lan_hosting`).

**Announce on LAN** (Project settings, off by default) has an open game
broadcast its name ("Pond Game on 192.168.1.5") and invite to UDP port
47777 once a second (`announce::Announcer`). Every run with multiplayer on
listens there (`announce::Listener`, address reuse so several games on one
machine share it) and lists games of its own build heard in the last four
seconds. The invite carries the admission secret, so announcing means anyone
on the network may join. The **LAN co-op** template (`physics::genres::lan_co_op`) puts it together:
a top-down arena in 2D or a courtyard in 3D, each with four players.
The guest actors appear when their player joins and hide when they leave.
On a dedicated host Player 1 also waits for a connection. H opens the game
and J joins the first game found. This sample announces by default.
**VR co-op** (`physics::vr_starter::vr_co_op`) does the same for the VR starter in 3D.

## Verification

`just smoke lan` tests the editor runtime and an exported 2D guest over
loopback. `just smoke server` extracts a dedicated 3D server archive, starts
it without a display, joins with a separate player export and checks that
input keeps advancing while joins are paused. It checks guest removal,
unlocking and private invite cleanup. `just smoke relay` also starts a
relay from the extracted ZIP and checks the same game through a private
room, including cleanup of the host pass. All flows need a display for
the player. A private Xvfb session works on Linux.

Runtime tests cover a guest driving its
own motor through the host (`the_co_op_template_gives_a_guest_player_two`),
joining mid-run and coming back when the host closes, late join, and per-seat
views.

Loopback UDP tests cover baseline/delta reconstruction, spawn/delete, dimension
and scene epochs, wrong admission/build, failed binds, slow-reader coalescing,
and graceful close under 5% loss with delay/jitter. Codec tests reject oversized,
truncated, non-finite and mismatched-base frames. Runtime integration runs both
dimensions privately, attaches a guest, and closes LAN while checking that the
run clock, script cadence and host movement continue. GPU rendering and a second
physical LAN machine require manual qualification.

### Input gaps (study 467)

Native Linux x86-64 tests exercised schema 13 over private QUIC loopback.
In a build of `blockloom-net` from `14f2d7c9`, the guest held Jump at tick 1.
After 127 empty host steps it sent released samples 122 through 136.
Extra actions forced stream delivery. Even after an acknowledgment sent
later on that stream, the host still held Jump at tick 1. Switching
scenes cleared the window and the host took tick 137.

With the fix, the host clears the levels on step 30.
`silent_input_rebases_once_after_a_stream_backlog` checks that the host
takes only tick 136 from the backlog. The other `silent_input` tests cover
recovery at 129 over datagrams, independent button releases and a
replacement client starting with its own tick 1.

The codec and host queue tests resume at each tick from 115 to 135 and
check 500 samples per case. A separate test repeats a 21-tick sequence
with each of the 1,024 ways to drop frames 3 through 12. Four cases lost
the one-tick tap at 3. Each lost all eight frames carrying it. No case
repeated the tap.

`catch_up_edges_and_input_expiry_on_a_live_host` runs the 2D LAN co-op
template on a headless host. One host step takes Jump down, then Jump up
and Move down. The motor receives both samples in order. The block input
reports both Jump edges. After 127 empty steps, the guest's snapshot
still names input 7 but carries no motor state. The buttons stay down
on input 135, so that snapshot also omits the motor. Neutral input 136
restores it. Press 137 fires once. `expired_grips_wait_for_tracked_neutral`
uses synthetic hand poses to check rearming after lost tracking.

```sh
cargo test --locked -p blockloom-net --lib --test lan
cargo test --locked -p blockloom-runtime --no-default-features --features dedicated --lib -- \
    catch_up_edges_and_input_expiry_on_a_live_host expired_grips_wait_for_tracked_neutral
```

### Key press to movement (study 092, step 0)

`lan::remote::tests::key_to_motion` (ignored: real time and loopback) holds
`Move` in the LAN co-op template and counts 60 Hz frames from the press to the
first frame the drawing world moves the player, then how often a held walk
redraws. The guest's whole round trip is put on its send path with the
transport's seeded impairment. Measured 2026-12-17 on the build container,
7 presses each:

| Way of playing | Frames to move (median, range) | Redraws a second |
|---|---|---|
| `BLOCKLOOM_SERVER=direct` | 1 (1 to 1) | 59 |
| Integrated solo | 3 (3 to 3) | 59 |
| Guest, 0 ms | 6 (6 to 7) | 20 |
| Guest, 50 ms | 11 (8 to 15) | 8 |
| Guest, 100 ms | 18 (17 to 19) | 5 |
| Guest, 100 ms, 1% loss | 19 (15 to 19) | 5 |

In this baseline, solo play paid two frames for its server thread. A guest
waited for the round trip plus host and client ticks, and saw a new pose
once an acknowledgement came back. The quick test
`a_direct_world_moves_on_the_frame_of_the_press` holds the direct row.

### Guest prediction (study 092)

A guest moves its own player itself. Each snapshot carries, per seat, the last
guest tick the host applied, the actor id and the motor state after it
(`SeatState.motor`, `MotorState::encode`, at most 4 KB). The guest keeps the
input it sent (`predict::Prediction`, 120 ticks), runs its seat's first
player motor with it every fixed tick, and when a snapshot comes puts the
player where the host has it, restores that motor state and replays the newer
ticks. A difference between the replay and where the player was drawn fades
over about a tenth of a second. Errors of two metres or more snap into place.
The host runs a seat's motor once per guest tick it receives and waits while the
next is missing, so the two run the same ticks and agree exactly unless the
level differs (a moving platform's carry, another player's push, a block
changed by a script). Only the motor is predicted: the player's turn, scale
and visibility, its hits and motor events, and every other actor still come
from the host. A host that sends no motor for the seat (none, or too big)
turns prediction off.

With prediction, measured the same way on 2026-12-17:

| Way of playing | Frames to move (median, range) | Redraws a second |
|---|---|---|
| Guest, 0 ms | 1 (1 to 1) | 59 |
| Guest, 50 ms | 1 (1 to 1) | 60 |
| Guest, 100 ms | 1 (1 to 1) | 59 |
| Guest, 100 ms, 1% loss | 1 (1 to 1) | 59 |

`a_guest_moves_its_own_player_at_once_and_ends_where_the_host_has_it` holds
the 50 ms row and checks that a guest's player stops where the host has it.

### Remote motion (study 092, slice 4)

Each fixed tick the host sends admitted guests the settled pose and linear
and angular velocities of moving actors. Stops go out immediately. Idle
poses repeat every six ticks, staggered across actors. New motion replaces
unsent packets so congestion cannot build a backlog of old poses.
For motors and blocks that move without setting velocity, the host measures
motion between settled poses. Frame 8
carries the scene epoch, tick and whole actor records in independent
datagrams up to 1150 bytes. A missing packet costs only its samples. The
snapshot acknowledgement still covers the reliable stream alone.

A playing guest keeps up to 12 samples per actor in its current roster.
Older or duplicate samples cannot rewind a track. Snapshots seed new tracks
and fill in when datagrams are lost. Removing an actor drops its track.
A new scene epoch clears the buffer. Jumps over two metres (200 pixels in
2D) start a fresh track so teleports do not sweep through the level.

Playback targets three ticks behind the latest received tick (50 ms at
60 Hz). It uses the velocity at each end of a Hermite curve to interpolate
position, slerp for rotation and a linear blend for scale. When a sample is
late, position and rotation continue at the last velocities for at most six
ticks (100 ms at 60 Hz), then hold. The guest's predicted player bypasses
this delay. Visibility, actor lifetimes and motor corrections stay on the
reliable stream.

Run the headless loopback oracle with
`cargo test --locked -p blockloom-runtime --lib remote_motion_oracle_matrix -- --ignored --nocapture`.
It compares a walk, stop and reversal in the LAN co-op template with direct
play at the guest's playback tick. It checks host agreement, movement
cadence, position error, largest step and final rest across 0, 50 and 100 ms
RTT with 0, 1 and 5 percent loss. Each direction adds up to 20 ms of jitter
on delayed links and duplicates packets at half the loss rate.

On 2026-12-20 all nine cases passed twice on Linux loopback. Across both
runs, the largest horizontal error at the playback tick was 0.584 pixels
and the largest step was 4.205 pixels (direct peak 4 pixels). These are
guest link transforms in the 2D co-op template, before rendering.

### Guest movement oracle (study 092, slice 5)

Run the headless loopback test with
`CARGO_INCREMENTAL=0 cargo test --locked -p blockloom-runtime --lib guest_prediction_oracle_matrix -- --ignored --nocapture`.
It uses the same nine network conditions as the remote motion test in each
of 2D and 3D. A direct run locates the ledge and first landing in each mode.
The 20-second recording at 60 Hz includes a reversal, a stop, a jump pressed
three ticks after leaving the ledge, another pressed four ticks before landing
and a crouch released under a low beam.

The test replays the recording through a seated guest. It compares positions,
ground contact, jump events and stance on the same input tick. With no loss
every host tick must match direct play, including both ticks in a catch-up
update. On the guest, every tick without a correction must match. The test
reports the largest step between drawn transforms, corrections before visual
smoothing and QUIC bytes per simulated second in each direction. It excludes
connection setup and runs without a renderer.

At 100 ms RTT and 1 percent loss the player must move on the first frame and
jump on both reference ticks. During the first four seconds of walking the
guest may correct at most twice, by at most 0.1 world units each time.

On Linux loopback on 2026-12-20, all 18 cases moved on the first frame,
matched both jumps and had zero corrections. The largest step between drawn
frames was 12.019 pixels in 2D and 0.122 metres in 3D. At 100 ms RTT and
1 percent loss the host received about 5.4 kB/s from the guest and sent
14.2 kB/s in 2D or 14.4 kB/s in 3D. These figures cover one seated guest
on the static course. Moving platforms and other players can still cause
corrections.

### Prediction resets (study 092, slice 6)

A spawn, `go to` or kill-tile respawn starts a fresh motion track, even if
the destination is close. Every later pose for that actor includes the host
tick of the reset, so a lost datagram or a coalesced snapshot cannot hide it.
The host skips velocity estimates across the jump and omits `go to` from the
separate effects stream.

A seated guest waits for the matching reliable pose and motor state. On that
snapshot it discards earlier inputs and any fading correction. Display
interpolation starts at the new pose and covers only the current input.
Changing scene epoch, seat or controlled actor also drops the old prediction.
A held jump stays held across a teleport.

Run the headless test with
`CARGO_INCREMENTAL=0 cargo test --locked -p blockloom-runtime --lib prediction_reset_oracle_matrix -- --ignored --nocapture`.
It checks a short teleport and a kill-tile respawn in both dimensions under
the same nine network conditions as slice 5. The first drawn position must
agree with the snapshot, the player must move and settle with the host
afterward, and one jump must produce one message from the host's blocks.

On Linux loopback on 2026-12-20, all 18 reset cases passed twice. Each run
saw 14 to 60 reconciliations in the three seconds after respawn and one
jump message. A separate 3D scene switch at 50 ms RTT and 1 percent loss
checked that the guest moved the new runner on the next input. Seat changes
are covered by a unit test. These checks run without a renderer.

With schema 7 the static course still took one frame to move and needed
zero corrections in all 18 cases. At 100 ms RTT and 1 percent loss, the
host received about 5.4 kB/s and sent 14.9 kB/s in 2D or 15.0 kB/s in 3D.

Project capability tests cover legacy defaults, folder/wire/pack persistence,
invalid limits and undo/redo. The runtime fixes the capability and maximum guest
count at run start; opening LAN cannot exceed that limit.

### Moving platforms (study 092, slice 7)

The guest uses the platform it draws to carry its own player. Each input
keeps the deck poses at the start and end of the tick. A rewind restores
the rider relative to the deck before replay. Jumping inherits the deck's
point velocity. The host carries the rider through gaps in input and moves
the deck only once when two inputs arrive together.

Run the real-time test with
`CARGO_INCREMENTAL=0 cargo test --locked -p blockloom-runtime --lib moving_platform_oracle_matrix -- --ignored --nocapture`.
It compares a four-metre glide, jump and landing against direct play.
In both dimensions across the nine network conditions the player must
jump on frame 90, land on the reference tick, stay within 8 cm of the
reference position relative to the deck during steady riding and settle
within 1 mm of the host. All 18 cases passed on Linux loopback. The test
uses a translating actor. It does not cover plugin platforms or rewind
the collision world.

### Integrated solo latency (study 092, slice 8)

The native drawing world previews the latest input for its first
player-owned motor when the integrated server has yet to consume that
frame. The preview starts from the last server pose and motor state and
advances at most one tick, even if the server stalls. Jump uses the held
state the server consumed. Blocks, scripts, sounds and hits still run
through the authority. The web worker and LAN input format are unchanged.

Run the headless measurements with
`CARGO_INCREMENTAL=0 cargo test --locked -p blockloom-runtime --lib -- --ignored --nocapture integrated_solo_latency key_to_motion`.
The first test alternates 200 presses on the flat part of the 2D course,
waiting for six still frames between presses and shifting the client clock
by 1 ms during each rest. The p95 limit is one extra frame over direct
play. The second test repeats the original seven longer walks in the
co-op template. Both count the first changed transform at 60 Hz. Neither
measures GPU presentation or physical input latency.

On Linux on 2026-12-21, the 200 presses measured one frame for direct
play and two for integrated solo at both median and p95. Held movement
updated 60.0 and 58.6 times per simulated second respectively. In the
seven-walk test, solo went from three frames before the change to two
after it. Direct play and every LAN case stayed at one frame.

### First motion by phase (study 092, slice 9)

Native solo previews the input collected on this redraw before the camera
follows. The first movement step blends in over one fixed interval. The
server still receives the frame in `Last`. Previewing another redraw from
the same reply cannot advance the motor a second tick.

Run `CARGO_INCREMENTAL=0 cargo test --locked -p blockloom-runtime --lib first_motion_phases -- --ignored --nocapture`.
Set `BLOCKLOOM_TRACE_PULSES=1` to print each press. The test alternates
200 presses per route on the flat 2D course. It records the input id,
authority input and movement ticks, snapshot sequence and base, receipt
after decoding and queueing the ACK, and first changed drawing transform.
All timestamps use one process's monotonic clock. The drawing measurement
ends after the headless update, before GPU presentation.

The guest publishes fresh input after the fixed step, as in the player.
The next tick samples it and sends it to the host. In native solo the
test carries an unchanged position across partial server replies.

On Linux on 2026-12-28, direct movement began on the input tick for all
400 presses. At half a tick of interpolation the change appeared on
frame one. Exactly at a fixed boundary the renderer showed the preceding
pose and the change appeared on frame two. Native solo and all three LAN
runs showed movement on frame one at both median and p95. Nominal delay
excludes jitter and the wait for the next transport poll.

| Nominal RTT | Measured RTT p50/p95 | Input to authority pose p50/p95 | Input to snapshot receipt p50/p95 | Distinct pose ticks/s | Blocked p50/p95 |
|---|---|---|---|---|---|
| 0 ms | 17/17 ms | 71/72 ms | 134/135 ms | 49.8 | 34/35 ms |
| 50 ms | 99/104 ms | 122/122 ms | 251/318 ms | 45.1 | 118/135 ms |
| 100 ms | 152/156 ms | 155/156 ms | 335/419 ms | 44.5 | 168/186 ms |

Blocked time starts when a newer pose waits behind an outstanding reliable
snapshot and ends on the next send. Pose counts include datagrams and
snapshots, deduplicated by authority tick, including the rests between
presses. LAN corrections were zero on this course. The test does not
measure a physical key press, a compositor or a second machine.

### Moving supports and collisions (study 092, slice 10)

Run the headless loopback tests with
`CARGO_INCREMENTAL=0 cargo test --locked -p blockloom-runtime --lib stress_matrix -- --ignored --nocapture --test-threads=1`.
Both tests run in 2D and 3D across the nine delay, jitter and loss settings.

- `support_stress_matrix` rides a lift up and down 60 cm, accelerates and
  brakes over one metre, then teleports the deck 65 cm. In 3D the deck
  also turns 0.18 radians under a rider ten metres from its centre.
  Guest updates cycle through 30, 60 and 120 Hz against a 60 Hz host.
  The test counts changed transforms at each rate, checks the rider stays
  within 8 cm of the expected point on the deck and allows less than 1 cm
  of rider movement after the teleport.
- `collision_stress_matrix` walks into a wall that then moves away one
  metre and into another player approaching head-on. It checks contact
  distance, the largest visible step and the settled pose. In 3D the
  players can slide past each other, so contact uses horizontal distance.

Both tests require the guest to settle within 1 mm of the host. The course
drives actor transforms on the host. It does not simulate a plugin deck or
rewind the other actors during replay.

In the Linux loopback run, all 18 support cases and 36 collision cases
passed. The largest guest rider error was 5.5 mm. Each one-second 120 Hz
window during travel recorded 120 changed transforms. The closest drawn
player centres were 70.3 cm apart with a combined radius of 70 cm.

### Desktop presentation (study 092, slice 11)

On Linux, use an optimized runtime library test binary. The observer needs
Sway with Xwayland, a hardware Vulkan adapter, dbus-run-session, grim,
xdotool and Python with Pillow. The command below uses jq to find the
test binary. The script starts a headless compositor with its own X11
display. No existing desktop receives the keystrokes.

```sh
probe=$(CARGO_INCREMENTAL=0 cargo test --locked --release -p blockloom-runtime --lib \
    --no-run --message-format=json-render-diagnostics | \
    jq -r 'select(.target.name == "blockloom_runtime" and .profile.test and .executable) | .executable')
python3 scripts/presentation.py "$probe" --out /tmp/loom-presentation
python3 -B scripts/test-presentation.py
just prune-target
```

For a quick run add `--routes direct solo shaped --presses 5 --walks 1 --jumps 2`.
The default is 200 short presses, seven held walks and seven jumps on the
flat course per route, plus seven jumps from a platform gliding back and
forth. The runner is magenta against a neutral background. Movement uses
the same controller and motor as the headless course. The deck moves
through a repeating Glide block on the authority.

All times use the machine's monotonic clock. The observer varies the delay
before each key request from 0 to 16 ms. It waits for six settled frames
and checks the captured baseline before each press. On a moving deck only
the vertical position needs to settle. Each press lasts at least 100 ms
and continues until the first pixel change. Timing starts at the xdotool
request. The probe records when Bevy sees the key, when the transform
first changes and when render submission for that frame returns. The
observer records the first compositor read showing at least one pixel of
movement in the requested direction.
Jump detection uses the runner's feet and ignores vertical transform noise
up to half a pixel. Captures before the matching frame submission fail the
run. Keyboard-to-transform frame counts include the update
that saw the key. The JSON files keep the samples and p50/p95 results.
Visible time includes capture and process overhead and is an upper bound
on compositor visibility. Physical keyboard latency, monitor scanout,
the editor's embedded Game view and other platforms are outside this run.

On 2026-12-21 the Linux release probe used Vulkan on an NVIDIA GeForce
RTX 5080 Laptop GPU. Sway ran at 960 by 540 and 60 Hz with the Intel render node selected.
The flat runs averaged 59.4 to 59.8 updates per second. Other builds were
active on the machine. These are single runs on a virtual display.

The table gives p50/p95 in milliseconds for 200 movement presses per route.
Times start at the key request, except for the independently measured RTT.
The last two routes use the existing 50 and 100 ms nominal RTT settings
with jitter. The last adds 5% loss.

| Route | RTT | Keyboard | Transform | Submission returned | Captured motion |
|---|---|---|---|---|---|
| Direct | n/a | 14.9/25.1 | 39.0/53.9 | 63.7/74.7 | 116.9/129.2 |
| Integrated solo | n/a | 14.5/23.9 | 19.6/32.8 | 46.5/55.1 | 108.9/123.1 |
| Loopback | 16.7/18.3 | 13.8/22.6 | 35.4/46.9 | 62.9/71.2 | 116.1/136.8 |
| Delayed | 99.6/104.8 | 14.5/23.5 | 37.6/53.2 | 63.3/71.9 | 116.4/134.8 |
| Delayed with loss | 151.9/156.6 | 14.7/22.8 | 36.2/47.0 | 64.1/71.7 | 117.4/136.9 |

The median and p95 transform appeared on update one for solo and update
two for direct and LAN. The median GPU frame took 0.08 ms. Captures were
about 17 ms apart. The time between render submission and observation
includes presentation queues, compositing and the capture itself. This
probe cannot assign a share to each one.

During the seven held walks the probe counts changes per second after
the first 100 ms of movement. Observed changes depend on the capture
rate. Jump times below are medians in milliseconds across seven jumps
on each surface. The moving course requires actual horizontal travel
as well as upward motion.

| Route | Transform changes/s | Observed changes/s | Flat jump | Moving deck jump |
|---|---|---|---|---|
| Direct | 58.0 | 54.5 | 121.4 | 113.1 |
| Integrated solo | 56.0 | 55.8 | 97.0 | 96.5 |
| Loopback | 60.0 | 58.0 | 117.4 | 113.6 |
| Delayed | 59.1 | 57.8 | 115.7 | 113.0 |
| Delayed with loss | 60.0 | 59.7 | 114.3 | 113.7 |

### Desktop presentation sweep (study 092, slice 12)

Use the release probe and private display from slice 11. The observer
reads the presentation timestamp for each image from grim's Wayland
client trace. This requires ext-image-copy-capture or wlr-screencopy
with a monotonic clock. `presented_ms` measures time from the key request
to the first captured compositor frame with motion. `visible_ms` includes
delivery of that image to the observer. `capture_ms` measures the interval
between those timestamps for each press. Missed frames still affect both
observations. Neither measurement includes physical scanout.

```sh
python3 scripts/presentation.py "$probe" --out /tmp/loom-sweep \
    --sweep --routes shaped --presses 30 --walks 2 --jumps 0
```

`--sweep` tries FIFO, Mailbox and Immediate with both requested queue
depths and both Bevy pipeline settings. Each combination has its own
directory. For a single configuration use `--mode fifo --latency 2
--pipeline on` (the Bevy defaults) or change those arguments. The
driver can clamp the desired maximum latency. Check the logs for skipped
presentation modes. `frame_gap_ms` measures the interval between main
world updates, including updates where the player was at rest.

On the slice 11 machine, each supported configuration ran 30 movement
presses and two held walks over the delayed route. Bevy reported that
Mailbox fell back to Immediate, so those four runs are excluded. Some
Immediate runs overlapped compilation. The table shows p50/p95 in ms
from key request to compositor presentation, and changes per second
observed during steady walking.

| Mode | Depth requested | Pipeline | Updates/s | Presentation | Observed changes/s |
|---|---|---|---|---|---|
| FIFO | 2 | On | 60.2 | 107.5/129.3 | 55.5 |
| FIFO | 2 | Off | 60.5 | 93.9/113.1 | 59.4 |
| FIFO | 1 | On | 60.6 | 109.4/128.3 | 59.1 |
| FIFO | 1 | Off | 60.3 | 93.5/113.4 | 52.9 |
| Immediate | 2 | On | 278.0 | 37.5/57.9 | 56.5 |
| Immediate | 2 | Off | 159.1 | 46.7/84.0 | 59.6 |
| Immediate | 1 | On | 268.6 | 36.8/64.7 | 57.6 |
| Immediate | 1 | Off | 187.4 | 36.2/65.3 | 51.0 |

The FIFO follow-up held the desired depth at two and ran 200 presses
and seven walks per setting. Turning off pipelining reduced p95 from
131.7 to 114.7 ms at the compositor and from 137.4 to 120.5 ms at the
observer. Median draw to submission fell from 26.8 to 11.4 ms. Submission
to presentation stayed near 46.7 ms and capture delivery took another
6.0 to 6.3 ms. The two runs averaged 59.5 and 60.0 updates/s with 57.0
and 56.5 observed position changes/s. Other builds and tests were active.

Keep the player defaults. The FIFO saving was just under a full 60 Hz
frame in the short run and just over in the longer run. Disabling
pipelining also reduced uncapped throughput in both Immediate comparisons.
Immediate itself can tear and rendered several times per refresh here.
This small 2D course cannot establish the cost of serial rendering in
heavier scenes.

### LAN input on the first redraw (study 092, slice 13)

A guest previews a new Move from rest or a Jump press after input
publication and before the camera follows. It compares the new motor
plan with continuing the last sampled input and sweeps the difference
against the level. The drawn fraction grows to at most three quarters
of the first step. This leaves room for the next fixed update. Faster
redraws reuse the same motor state and the first sampled step blends
from the fraction already shown.

The fixed tick sends and records each held action once. If a tap starts
and ends between ticks, the guest saves the press for the next input tick.
The preview changes only the drawn transform and clears on a prediction
reset. The motor and the host both consume the saved press once.

When a delayed snapshot arrives, the guest replays unacknowledged inputs
before applying the new step. Interpolation starts at that replayed
position, even when the display and fixed tick both run at 60 Hz.
`guest_interpolates_from_its_last_step_across_delayed_snapshots`
checks every frame while walking in both 2D and 3D.

In the release tests, `guest_redraws_preview_only_one_step_without_advancing_the_motor`
checks three redraws before the next tick. `guest_press_into_a_wall_cannot_preview_through_it`
checks blocking, changing direction and releasing before the tick. Both
run in 2D and 3D. The real-time `prediction_reset_oracle_matrix` also
publishes Move and Jump during Update. All 18 cases showed the preview
with the fixed player still grounded, then made one jump and delivered
one jump message. The movement, moving support, collision and phase
oracles passed across their network conditions.

The Linux desktop run used FIFO with pipelining and desired latency two
on the same virtual 60 Hz display. Each row covers 200 movement presses
with p50/p95 timings in ms. Updates count from the update that saw the
key. Transform, presentation and capture times start at the key request.
The final column counts changes per second across seven steady walks.

| Route | RTT | Updates | Transform | Presentation | Capture | Changes/s observed |
|---|---|---|---|---|---|---|
| Direct | n/a | 2/2 | 33.3/45.4 | 107.6/114.9 | 112.3/119.8 | 59.3 |
| Integrated solo | n/a | 1/1 | 17.0/26.7 | 99.8/114.0 | 104.7/118.7 | 58.3 |
| Loopback | 16.7/17.8 | 1/1 | 17.9/28.6 | 92.0/99.0 | 96.8/103.7 | 59.2 |
| Delayed | 99.2/104.8 | 1/1 | 18.1/30.9 | 91.5/99.6 | 97.3/105.7 | 59.3 |
| Delayed with loss | 152.6/157.0 | 1/1 | 16.9/25.9 | 91.3/98.7 | 96.2/103.8 | 58.7 |

Across the three LAN routes, 597 of 600 presses and all 42 flat and
moving-deck jumps crossed the transform threshold on the first update.
Each LAN run had one press at (-13.333335, 92.99823) that took two or
three updates. The first sweep moved less than 0.001 pixel there. The
same small movement occurred with the pre-preview binary and in solo
play. The threshold remains 0.01 pixel for lateral movement.

A final 200-press control on the delayed route used the slice 12 binary
with the same FIFO settings after compilation finished. At 99.4 ms
median RTT it took two updates at p50 and p95. Compositor time was
109.6/130.4 ms, compared with 91.5/99.6 ms with the preview. These are
separate runs on one virtual display. The difference in p95 includes
how the input and capture phases lined up with presentation.

### Embedded Game view (study 092, slice 14)

Use the Linux tools from slice 11, plus `swaymsg` and an Xwayland display
with EGL dma-buf import. Build the editor and the runtime test executable
from the same checkout. Set `probe` as in slice 11.

```sh
CARGO_INCREMENTAL=0 cargo build --locked --release -p blockloom
python3 scripts/presentation.py "$probe" --editor target/release/blockloom \
    --view native --out /tmp/loom-native
python3 scripts/presentation.py "$probe" --editor target/release/blockloom \
    --view mjpeg --out /tmp/loom-mjpeg
```

The driver opens a temporary project in a copy of the GPUI editor on
a private 1280 by 900 display at 60 Hz. F5 starts Play. The child beside
that editor runs the ignored `editor_presentation` test with the editor's
stdin, stdout and frame socket. It uses the usual windowless world and
the same course as the desktop probe. On LAN routes the test connects
the child to a local host with the selected impairment. This exercises
guest play inside the editor without testing invite entry or discovery.

`pipe_ms` starts at the synthetic key request and ends when the runtime
reads the editor's forwarded key. `keyboard_ms` ends after the preview
input system updates Bevy's keys. The transform and submission measurements
use the same frame numbers as slice 11. `presented_ms` ends at the first
captured compositor frame showing motion in the Game pane. The driver
rejects a runtime restart, a missing key or an unexpected fallback. For
MJPEG, `capture_interval_ms` measures successive screenshot requests.
`encoded_to_stream_ms` measures the wait from encoding each transmitted
image to starting its HTTP write. These samples include changes during
braking and landing. They do not measure the time to decode or paint.

On 2026-12-21 the delayed route used the slice 11 GPUs, with an 816 by
738 Game pane. The native X11 view imported three linear dma-bufs. Both
runs used 200 presses, seven walks and seven jumps on each surface.
All 400 presses and all 28 jumps moved on the update that processed the
key. Times below are p50/p95 in milliseconds from the key request, except
for RTT. The last column counts observed position changes per second
during held walks. Capture can miss frames. Compilation overlapped the runs.

| View | RTT | Child input pipe | Transform | Submission | Presentation | Changes/s |
|---|---|---|---|---|---|---|
| Native | 100.3/107.5 | 2.2/4.0 | 14.3/24.4 | 18.0/29.3 | 66.8/90.2 | 38.1 |
| MJPEG | 101.4/107.6 | 2.3/4.8 | 15.2/30.9 | 18.7/33.5 | 181.8/246.8 | 9.5 |

Flat and moving-platform jumps reached the compositor in 64.0/77.5 and
65.0/81.9 ms on native, 154.3/182.6 and 166.5/184.8 ms on MJPEG.
MJPEG requested captures 117.1/127.2 ms apart and each encoded frame
waited 31.2/61.0 ms to start transmission. An earlier run hit a long
stall and X11 generated three repeats for one held key. The observer
rejected it. The private editor display now disables keyboard repeat.

### MJPEG delivery (study 092, slice 15)

The 66 ms limit now runs from screenshot request to request. While
readback is pending the preview waits for that image. If the renderer
skips a target, the preview retries one second past the next deadline.
The HTTP writer wakes when an image is available. Only the newest image
and one notification can wait behind a slow write. The writer compares
both the complete JPEG and its interface layout before skipping a repeat.
The native GPU path, game tick rate and JPEG quality are unchanged.

Repeat the slice 14 commands with `--routes shaped`. On the same machine,
the MJPEG run measured 102.7/109.1 ms RTT. All 200 presses and 14 jumps
changed the transform on the first update. The two runs used separate
processes and overlapped compilation. The timings describe this 2D course
and display. The jump p95 for seven observations is the largest sample.

| MJPEG measurement | Before p50/p95 (ms) | After p50/p95 (ms) |
|---|---|---|
| Screenshot interval | 117.1/127.2 | 69.6/84.0 |
| Encoded image to HTTP write | 31.2/61.0 | 0.01/0.11 |
| Key to transform | 15.2/30.9 | 15.8/30.9 |
| Key to visible movement | 181.8/246.8 | 103.7/143.3 |
| Key to visible jump | 154.3/182.6 | 102.1/150.4 |
| Key to visible jump from a moving platform | 166.5/184.8 | 86.7/152.5 |

Steady walking rose from 9.5 to 13.9 observed changes per second. The
compatibility stream still targets about 15 captures per second. It can
miss brief changes between captures.

The native control repeated all 221 inputs at 99.2 ms median RTT on the
flat course. Movement reached the compositor in 66.8/86.2 ms, flat jumps
in 68.2/81.0 ms and moving-platform jumps in 64.5/77.9 ms. The control
showed 39.5 changes per second during walks. The native code did not
change between runs.

### Study 092 closeout (slice 16)

Use the release runtime test executable from slice 11 for the fast tests
and the ten real-time runs. Keep the display probes separate. The two
editor commands in slice 14 and the desktop command in slice 11 use the
default counts below. Use a separate output directory for each path.

```sh
"$probe" lan:: server:: predict:: motor:: preview:: --test-threads=1
"$probe" lan::remote:: --ignored --skip oracle::desktop:: --nocapture --test-threads=1
CARGO_INCREMENTAL=0 cargo test --locked --release -p blockloom-net --lib --test lan --test loopback
CARGO_INCREMENTAL=0 cargo test --locked --release -p blockloom-net --test loopback -- --ignored --nocapture matrix
python3 -B scripts/test-presentation.py
python3 -B scripts/check-presentation.py desktop /tmp/loom-presentation
python3 -B scripts/check-presentation.py native /tmp/loom-native
python3 -B scripts/check-presentation.py mjpeg /tmp/loom-mjpeg
just prune-target
```

The checker requires five routes per path with 200 taps, seven walks,
seven flat jumps and seven moving-platform jumps each. It recomputes
the report from the runtime log, finds the first changed capture again,
and checks event order and measured RTT ordering. Integrated solo must
take no more updates than direct play at p95. LAN movement and jumps
must change the transform on the first update at p95. Compositor times
and walk cadence are measurements specific to this machine.

The headless tests compare the standard 2D and 3D motors to direct play
over nine combinations of nominal 0/50/100 ms RTT and 0/1/5 percent
loss, with jitter and duplication as in slice 4. They check reconciliation,
correction bounds, teleports, seat changes, single delivery of jump
events, moving supports and collisions. The remote actor oracle checks
interpolation at its delayed playback time in the 2D co-op template.

The 200-press headless phase run measured one update at p50 and p95 on
all five routes. On delayed LAN, median RTT was 99.2 ms. Median time to
the authority pose was 101.1 ms and to reliable snapshot receipt was
250.9 ms. The drawing transform changed within 0.64 ms at p95 after the
headless input edge. All three LAN phase runs reported zero correction
on flat ground and 38.4 to 39.8 distinct authority pose ticks per second.

On 2026-12-21 all 37 focused runtime tests, ten real-time runtime tests
and 31 transport checks passed on Linux. The largest remote actor error
at the requested playback tick was 0.581 pixels, with a largest step of
4.206 pixels against a direct peak of four.

The desktop rows recheck the saved slice 13 captures. Native and MJPEG
are fresh runs of the slice 15 editor and runtime probe. Each path covers
1,105 inputs. Some runs overlapped compilation or headless tests. The
desktop and Game pane have different sizes and presentation paths.
RTT is the flat run's median in ms. Move and jump columns show p50/p95
in ms from the synthetic key request to the first captured compositor
frame showing motion. The last column counts observed position changes
per second over short walking intervals. It can miss frames or count a
change near each boundary.

| View | Route | RTT | Move | Jump | Moving platform jump | Changes/s |
|---|---|---|---|---|---|---|
| Desktop | Direct | n/a | 107.6/114.9 | 107.5/114.7 | 107.8/114.5 | 59.3 |
| Desktop | Integrated solo | n/a | 99.8/114.0 | 91.4/97.9 | 91.1/95.5 | 58.3 |
| Desktop | Loopback | 16.7 | 92.0/99.0 | 92.4/98.7 | 92.0/97.1 | 59.2 |
| Desktop | Delayed | 99.2 | 91.5/99.6 | 89.9/97.2 | 91.6/98.1 | 59.3 |
| Desktop | Delayed with loss | 152.6 | 91.3/98.7 | 91.3/98.5 | 91.5/98.3 | 58.7 |
| Native | Direct | n/a | 82.9/103.9 | 81.1/93.6 | 85.2/97.9 | 37.5 |
| Native | Integrated solo | n/a | 77.4/100.3 | 67.7/93.2 | 66.2/88.7 | 39.1 |
| Native | Loopback | 16.7 | 66.3/89.5 | 68.8/88.9 | 65.5/77.6 | 39.7 |
| Native | Delayed | 99.2 | 66.8/86.2 | 68.2/81.0 | 64.5/77.9 | 39.5 |
| Native | Delayed with loss | 153.1 | 67.1/86.1 | 64.0/78.2 | 66.2/81.3 | 34.4 |
| MJPEG | Direct | n/a | 122.2/150.8 | 134.6/149.9 | 119.7/144.3 | 15.6 |
| MJPEG | Integrated solo | n/a | 105.5/135.3 | 117.5/134.6 | 103.8/135.1 | 14.8 |
| MJPEG | Loopback | 16.8 | 103.7/148.1 | 103.4/134.1 | 103.3/153.3 | 14.0 |
| MJPEG | Delayed | 102.7 | 103.7/143.3 | 102.1/150.4 | 86.7/152.5 | 13.9 |
| MJPEG | Delayed with loss | 153.3 | 117.6/138.9 | 102.5/134.9 | 104.2/119.7 | 14.8 |

Across the three LAN routes, 599 of 600 native taps, all 600 MJPEG taps
and all 84 editor jumps crossed the 0.01 pixel transform threshold on
the update that read the key. One native loopback tap moved 0.000259
pixels on that update and crossed the threshold on update three.
The desktop traces had 597 of 600 taps and all 42 jumps on update one.
A separate smoke test used the release editor and runtime with no test
hooks. Both editor paths showed movement in the requested direction
for three inputs before a resize and three more after it.

This closes study 092 for the standard guest motor on the tested LAN
routes. At p95 the guest moved on the first update, including on a
moving platform, and integrated solo took no extra updates for taps.
MJPEG capture and display still add visible delay. The measurements
cover synthetic input through a private Linux compositor on one machine.
Physical keyboard and monitor latency, two-machine play, WAN, browser
and rendered 3D timing remain unmeasured.
