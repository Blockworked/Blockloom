# Two-player arenas

[Native LAN](multiplayer-lan.md) still runs ordinary projects on the
authoritative host. Two optional profiles let both players run a small
public integer game from the host's accepted commands.

| Simulation profile | What you see |
| --- | --- |
| Server authoritative | The usual Blockloom world, scripts and supported guest motors. Existing projects keep this setting. |
| Confirmed arena | Both players move when the host confirms the tick. |
| Rollback arena | Your own runner can move immediately. A late command can change that preview. Scores, gates, the other player and celebration effects always wait. |

Arenas are experimental. Use the same Linux x86-64 player executable
and a copy of the same saved project on both clients and the host.
All participants see both inputs and the whole map. Use this with people
you trust. Scripts, plugins, hidden state, physics, game packs,
mobile and browser builds stay outside these profiles.

## Play Star ferry on one machine

From a Blockloom source checkout with the native build prerequisites,
run these commands.

```sh
just prepare-patched-deps
cargo build --locked -p blockloom-runtime --no-default-features --features dedicated --bin blockloom-runtime
python3 scripts/star-ferry.py --directory /tmp/ferry-race
```

The script creates an editable project and passes it to the native
launcher. With a saved project you can also start it directly.

```sh
target/debug/blockloom-runtime --cohort-local /tmp/ferry-race/arena /tmp/ferry-race/session
```

The launcher starts a host on loopback and two independent client
windows. Focus either window and release any held keys to begin.

| | Move | Dash |
| --- | --- | --- |
| Blue, player 1 | W A S D | Space |
| Orange, player 2 | Arrow keys | Enter |

The small pointer marks the runner for that client. The first player to
collect five stars wins. Step onto the star to collect it. Dash up to
three cells, then watch the charge bar refill. The purple rings connect
the two tracks. A ring can carry you across when it slides under you.
Press M to reduce motion in the focused window. After a win, the next
round starts in three seconds.

Close either window or press Escape to end the local session. Run the
same command to resume. The launcher prints the project and save paths.
A temporary folder is chosen if you omit `--directory`. Use a permanent
folder for a game you want to keep.

### Open the cooperative relay

```sh
python3 scripts/star-ferry.py --cooperative --confirmed --directory /tmp/ferry-relay
```

Stand on a green pad to open both striped barriers. Have your partner
cross into the star room and hold a pad there so you can join them.
Either player can collect the first star. Take turns after that. If a
star appears underneath you, step away and back onto it. Your team needs
five stars altogether.

`--confirmed` and `--cooperative` are independent options for a new
project. For the default rollback profile omit `--confirmed`. To resume
the example above, pass only `--directory /tmp/ferry-relay`.

### Pump the sluice

```sh
python3 scripts/star-ferry.py --sluice --directory /tmp/ferry-sluice
```

Stand on a green pad to fill the blue gauge. A closed pair of vessels
holds 36 drops in total. At 18 drops in the receiver both barriers open.
Leave the pad and the receiver drains. The gate stays open until fewer
than 18 remain. Use `--confirmed` when creating a match to wait for
each move. To reopen it, pass only `--directory /tmp/ferry-sluice`.

In Project settings choose the relay layout and set **Fill ticks** to
1 through 90. That number is the wet threshold. Both stores have twice
that capacity. The supply starts full and the receiver empty. Zero keeps
the original instant pads.

On each tick the positions at the last confirmed boundary determine the
pump direction. Any occupied pad selects intake. An empty set of pads or
an intermission selects return. The [finite field](architecture/materials.md)
moves at most one drop. Then both players move using the resulting gate.
The pair persists across rounds. A confirmed `Sluice` effect marks each
wet or dry crossing. The gauge, barriers, other runner and effect stream
stay at the last confirmed state during prediction.

The executable, profile, layout and fill setting must match. The match
store and receipt history own the two counts, pump direction, topology,
first wetting tick and last transition. This Linux x64 profile admits only
this closed pair. General Living worlds, VOXEL geometry, Rapier bodies,
script-driven material inputs and external stores remain outside matches.

## Author a map

Open **Project settings > Multiplayer** in a project with a single
empty 2D scene at 60 Hz. For a starter project, remove Player and Ground.
Choose **Confirmed arena** or **Rollback
arena**. The layout buttons fill in the rows and team setting. Edit
the rows, star target, seed and gate interval, then apply your changes.
Use **Restore layout** to undo a draft layout, fill time and team setting.
Switching back to server authority removes the saved arena once you
apply. LAN stays off until you enable it.

The Code tab shows all possible stars. **Edit arena** opens the layout
settings. Save and press **Play** to start a fresh two-window preview
in the Linux x64 editor. The editor looks for `blockloom-runtime` beside
its own executable. Stop or close either game window to discard the
preview. Use the launcher with `--directory` to keep a match.

Use 5 to 13 rows with the same width of 5 to 21 cells. The map has no
spaces. Each character takes one cell.

| Tile | Rule |
| --- | --- |
| `#` and `.` | Wall and floor |
| `1` and `2` | One starting cell per player |
| `*` | Possible star location. Place at least two. |
| `=` and `~` | One continuous horizontal track per ring. Give each at least two cells. |
| `+` and `\|` | Optional pads and barriers. Place both kinds or neither. |

The editor checks basic connectivity. Try the timing and switch puzzle
with two players before sharing the project. Start a fresh match after
changing rules, project identity, content or executable.

```sh
python3 scripts/star-ferry.py --project /path/to/game --directory /tmp/custom-ferry
```

## Host and join separately

Create the demo once or supply your own saved project. Each command
below runs in a separate terminal after creation.

```sh
runtime=target/debug/blockloom-runtime
"$runtime" --cohort-create /tmp/ferry rollback cooperative
"$runtime" --cohort-host /tmp/ferry /tmp/ferry-session
"$runtime" --cohort-join /tmp/ferry /tmp/ferry-session/player1.invite
"$runtime" --cohort-join /tmp/ferry /tmp/ferry-session/player2.invite
```

Choose a **new** session path the first time. The host creates it
privately. For two machines append the host's specific LAN address and
UDP port, for example `192.168.1.10:7777`, to the host command. Copy the
project and player. Give each person only their own invite through a
private channel. The file lets its holder replace that player. Keep the
session folder and both invite files out of version control. The
ordinary LAN menu, announcements and relay do not handle these invites.

Each standalone client uses WASD or arrows, Space to dash and Escape to
leave. The host waits for two installed players. Rejoin with the same
invite to replace a client. When the host detects a departure it pauses
until both seats install a fresh baseline. Undelivered inputs may be
discarded. Release controls before resuming.

Stop the host with Ctrl+C. Repeating the host command replays the saved
suffix, keeps the run and issues two new invites. Copy the new invites
before rejoining. Keep the original player binary for the life of the
save. A rebuild can change its fingerprint.

## Check a stopped match

```sh
target/debug/blockloom-runtime --cohort-verify /tmp/ferry /tmp/ferry-session
python3 scripts/check-cohort-trace.py /tmp/ferry /tmp/ferry-session
```

The player checks the executable, project and saved history, then prints
the final checkpoint. The Python checker independently evaluates the
saved rules and receipt chain from the retained checkpoint. It treats
the manifest as opaque. Neither command writes the session. If a record
or the final marker is missing, restore an intact copy of both files
from the same stopped host. Starting a new session keeps the old files.

Append `--tick N` to the Python command for an accepted tick within the
retained range. It checks the full suffix, then prints the ordered slots,
last observed ticks, positions, cooldowns, scores, draw counters, event
identities and hashes. A neutral slot means the host had no input for
that player. A neutral command has its own sequence number.

See [how the protocol works](architecture/arena-protocol.md) and the
[native validation record](architecture/multiplayer-validation.md).
