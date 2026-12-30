# Deterministic arena protocol

This is a narrow implementation of the first integer profiles in
Study 467. See [Star ferry](../multiplayer-arenas.md) to play and
[the validation record](multiplayer-validation.md) for evidence.
The existing [server-authoritative player](runtime.md#native-multiplayer)
remains the default. There is no capability upgrade from a LAN snapshot.

## Admission

`blockloom-core/src/multiplayer/cohort.rs` and its submodules own the
deterministic domain. The [sluice](../multiplayer-arenas.md#pump-the-sluice)
also uses the closed pair in `blockloom-core/src/matter/solve/pair.rs`.
Both profiles run the same two-seat integer rules. The arena has one
public map, two permanent players, one shared 60 Hz clock and six kinds
of effect. The host alone
chooses the inputs and seals the tick. A Confirmed client presents the
sealed result. A Rollback client can also present its own predicted cell.

A saved project needs one empty 2D scene at 60 Hz. The author chooses the
layout, pressure pads and gates, cooperative or individual scoring, star
target, seed and gate interval. Reject actors, game systems, shared
stores, plugin resources or a plugin lock, other simulations, Living
settings and active Workbench. These rules do not evaluate arbitrary
blocks, user code or physics. Map validation checks bounds and optimistic
connectivity. A creator must still play through the switches.

The match manifest commits to the project ID, scene ID, profile, map,
rules, the actual Linux x86-64 executable read through `/proc/self/exe`
and the existing multiplayer asset digest. That digest hashes non-scene
files in assets and terrain in portable path order. The arena admits no
scene actors. Cosmetic project metadata and dormant LAN controls have no
simulation meaning. The schema tag binds the number of seats, clock,
history depth and draw algorithm. A build change can invalidate an old
match. Keep the original executable and project to resume it.

`blockloom-net/src/cohort.rs` uses ALPN `blockloom-cohort/1` on a separate
QUIC endpoint. Each private invite contains a pinned host fingerprint,
the manifest and a bearer capability for one seat. Invites can replace
their seat owner. Only share them with trusted players. These profiles
disclose both inputs and all gameplay state to both seats. They provide
no private projection or proof of client integrity.

The first client frame carries the manifest and seat proof. A wrong
manifest, delayed hello from an older connection or pre-baseline input
cannot acquire authority. Membership changes precede data delivery.
The host processes at most eight connections, with two current owners.
Stream zero uses a two-byte little-endian length, zero for keepalive.
The transport caps each message at 16 KiB and each per-peer drain at
128 messages and 256 KiB. Runtime envelopes use postcard, at most
512 bytes with no trailing data. These encoding bytes never serve as
the canonical simulation hash.

## Starting and fencing writers

A run ID lasts for the whole match. Each host open advances its term.
Every membership change or resync advances the assignment generation,
clears both unsealed queues, freezes simulation and sends a new baseline
to each connected owner. Clients discard their old guesses and install
the checked checkpoint. The host requires both `Installed` messages to
match the current lease and checkpoint anchor before sending `Ready`.
A transport acknowledgement cannot open this barrier.

A new lease can cover the same sealed tick. It cannot move a live
replica backwards, change the run or seat, or replace a confirmed tick
with a different checkpoint at that tick. Even at a later tick the sealed
writer, both accepted command counters and the effect cursor cannot go
backwards. Previously published effects are already represented in the
installed cursor. A new player does not
replay past celebrations. Rejoining requires the current invite. Closing
the host rotates both invitations on the next open.

## Accepting a tick

1. Authenticate the transport seat. Check the run, seat, nonzero
   sequence and axis-aligned movement of zero or one cell. A proposal
   includes the last observed sealed tick, movement and one dash edge.
2. The stable command key is `(run, seat, sequence)`. An exact retained
   retry returns the original receipt even under a later lease. A
   conflicting payload returns Conflict. An absent key below the
   accepted high-water mark returns Expired. Neither retries nor
   refusals advance the world. An invalid writer gets Denied.
3. For new commands require the current term and generation. Reject a
   future observation or request a new baseline if the sequence gap
   plus observation age exceeds 120. The pending maps keep the first
   payload for each sequence. A retransmission cannot overwrite it.
4. At each boundary consume the lowest pending sequence per seat.
   A missing slot takes a neutral step. The host may skip an absent
   lower number permanently. A late command still in range can first
   affect a future unsealed tick. There is no backdating.
5. Execute the rules and persist the receipt before release. The
   receipt supplies the actual tick, both ordered slots, lease, ordered
   effects, event cursor before this tick, state hash and prefix. The
   ordinal is the seat index, even alongside a neutral slot. The order
   of UDP packets does not define a tie break.

Real time schedules polls. A stalled host resets its wall clock deadline
if over four steps behind. No simulation ticks are skipped. The journal
records which commands actually reached each boundary.

## Rules and state

At the next integer tick sample both moving gates. After a win, count
down 180 ticks, reset the runners and draw a new star on restart. During
active play sample all pressure pads from the same pre-movement state.
Each seat in order can be swept by an arriving gate. Decrement its
cooldowns, update facing and attempt a one-cell move every seven ticks
or a three-cell dash with a 90-tick recharge. Check walls, barriers and
gate crossings at each traversed cell. A runner can share a cell with
the other player. Gate transport moves to the paired cell without an
immediate return trip.

For nonzero `sluice_ticks` append `pump-pair-v1` and the single-byte
threshold to the manifest's map and rules bytes. A 1 to 90 tick threshold
sets each capacity to twice that many drops. The supply starts full. A
held pad pumps one drop to the receiver before either runner moves. An
unoccupied pad set or intermission returns one drop. Limit transfer to the
donor's stock and receiver's space. Fire the threshold effect before movement
effects. Keep the pair's history through restarts. A rebase cannot erase a
first wetting, rewind a transition, or skip more than one drop per tick.

The last confirmed positions and intermission fix the next pump direction.
Replay that step when checking a later baseline. If its topology count
shows no further switches, replay up to one tankful and compare the
entire pair, including both crossing stamps. Beyond saturation this
direction cannot change the pair. If the pump switched again, only
the first step and bounds on later changes can be checked locally.
The host remains responsible for the missing inputs.

Only a new landing can score. Award at most one star per tick, giving
seat zero priority on a tie. Cooperative scoring alternates the next
eligible runner. The win belongs to the team in that mode. Enumerate
star candidates in row order, skip the previous location and prefer
unoccupied cells. Each draw uses the public seed, draw counter and
attempt byte with domain `star`. Read the first eight digest bytes as a
little-endian integer and reject values below `2^64 mod candidate_count`.
After eight failed attempts stop the match. A rendering frame consumes no
draws.

All integer fields use fixed-width little-endian encoding. Signed
directions use eight-bit two's complement. The hash function starts
SHA-256 with `blockloom/cohort/v1\0`, followed by the domain and each
part preceded by its own unsigned 64-bit byte length.

| Domain | Committed fields in order |
| --- | --- |
| State body, 39 bytes | Tick u64, two xy byte pairs, scores, dash timers, star xy, intermission u16, round u32, eligible seat or 255, two facing pairs, two move timers, next draw u64 |
| Sluice suffix on the state body, 29 bytes when enabled | Supply and receiver u16 each, filling byte, topology u64, last crossing u64, first wet tick u64 or u64::MAX |
| `state` | Manifest, run, last sealed term, generation, both accepted sequence maxima, state body, event cursor |
| `origin` | Manifest, run and initial state hash |
| `prefix` | Manifest, previous prefix, accepted input bytes, state hash and ordered effect bytes |
| `checkpoint` | State hash and prefix |
| `host` | Retained base anchor and journal term |

`Receipt::input_bytes` includes both presence bits and every present
command's run, seat, sequence, lease, observation and controls.
`Receipt::effect_bytes` includes the prior cursor, count and typed
payloads for Cross, Collect, Win, Dash, Restart and Sluice (tag 6, wet byte). Occurrence identity
is `(run, events_before + 1 + ordinal)`. Equal positions or a later
matching state cannot conceal a different accepted history.

## Correction and effects

A client verifies each contiguous batch against its own reconstruction
and compares its accepted inputs to what it submitted. It stages the
entire batch before exposing state or cues. A retained identical
receipt releases nothing a second time. Conflicting, stale or incomplete
history stops the update. The client keeps at most 120 delivered rows
and 120 proposals. After confirmation, it throws out every guess
through its accepted sequence, restores the sealed checkpoint and
replays only the surviving suffix with neutral remote input. The
only preview exposed to drawing is the local runner position.

Other players, pickups, barriers, score, timers and effects come from
confirmed state. There are no speculative external writes. Reconnect
can skip unseen cosmetic effects. This is an at-most-once display
policy per installed history. The protocol makes no exactly-once
promise for external services. At the depth limit or after a long
local stall the client removes the preview and asks for a fresh
baseline. Oversized stream batches or failed verification can require
a manual rejoin.

## Recovery

`MatchStore` requires a private session directory and holds an exclusive
directory lock. One writer appends a checked JSON line to `match.tape`,
syncs it and atomically replaces the 32-byte `match.head` anchor before
publication. The header holds the base checkpoint, anchor, writer term
and term binding. The file holds at most 240 rows plus its header.
Before the next append it compacts to a checkpoint and the latest 120
rows. Each record is at most 4,000 bytes before the newline. Recovery
reads at most 1 MiB plus a size sentinel, verifies the base, independently
executes every retained row and checks the final anchor. Only then may
the new term start.

A failed write stops the writer. A partial line, missing final row,
wrong executable or inconsistent anchor requires an intact backup.
These checks detect accidental damage. A trusted local writer and
filesystem are assumptions. Replacing a whole directory with an older
internally consistent copy, power loss, distributed failover and
external effect transactions are outside this guarantee.

## Local play

The GPUI preview and `--cohort-local` use two ordinary player processes
and the same pinned network path. A private datagram socket pair carries
only the other seat's five keyboard buttons and lease. Losing focus,
changing leases, intermission and a 150 ms forwarding timeout clear
stale controls. A release is required to rearm. Each player still
proposes its own commands and executes its own simulation. No world
state passes over the keyboard channel. The preview host watches the
editor's control pipe and owns both children. Closing either client
also ends a paired session.
