# Finite material fields

Try [Sluice yard](../sluice-yard.md) in a new 3D project. Use the
[Living world](living-world.md#finite-materials) editor for the recipe.
Use a field when the result depends on how much moved, which cell received
it, how long wetting took or where a load ended up. Ordinary VOXEL water,
actor Moisture, surface friction, rendering materials and decorative
simulation graphs keep their own rules. None is a source or sink here.

## Who owns what

One optional version 1 `matter::FieldSpec` lives in a Living recipe. Each
cell owns all of its water and heat. A pore is a store with limited capacity
and a wetting threshold. Links have no stock. A pump moves water between
two existing cells. It has unlimited external drive and creates no water.
This is a discrete game model with no pressure, momentum, evaporation,
gravity head, predicted continuous crossing time or pump energy estimate.

| Quantity | One unit or rule |
| --- | --- |
| Time | One accepted Living interval of `tick_millis` ms |
| Water and pore space | One integer drop, from zero through capacity. Capacity is 1 through 1,000,000,000. |
| Heat | One integer energy token, including latent storage. Supplied and removed count the actual external transfers since start. |
| Temperature index | Heat up to 1,000, then 1,000 through the latent interval, then heat minus latent. |
| Load | One load unit per drop plus the authored dry load, on one unit of bearing area |
| Drive | A displacement in millimetres per axis at full reading, from the actor's authored origin |
| Topology | One revision per accepted interval in which the enabled links or observed terrain positions change |

Keep 1 to 32,768 cells, up to 98,304 links and up to 256 drives. These
are input bounds. See the [native measurements](material-measurements.md)
and [test plan](material-validation.md) before choosing an interval.
A cell ID is exact within the recipe. Link
endpoints are zero-based indices in the saved order. A recipe digest
includes that order, thresholds, controls, substeps and drives. A changed
recipe cannot consume the old save.

## One accepted interval

1. Finish the current tick's Living rounds. Sample each named integer
   control once. A positive value enables a valve. A watched condition
   also has to match the previous accepted state. An empty valve is open.
   The initial cut treats named valves as closed until the first sample.
2. Freeze all stocks. For capacity `C`, water `W` and coefficient `d`
   in thousandths, a passive link requests
   `floor(abs(Wa * Cb - Wb * Ca) * d / (1000 * max(Ca, Cb)))`
   drops from the fuller fraction to the emptier one. Limit to the rate.
   A pump requests the rate from its named source. Zero rate allows
   thermal contact only. Reserve both unspent starting water and unused
   starting space, in authored link order. A receipt cannot pay another
   request or free capacity in this round.
3. Debit and credit the same amount `n` and the same
   `floor(H * n / (C + W))` heat tokens from the old donor. The stationary
   matrix retains its share. Rounding stays at the donor.
4. Freeze the resulting temperatures. Conduct the signed temperature
   difference times `conduct / 1000`, rounded toward zero, on enabled
   links. Each cell's incident passive coefficients and conduction
   coefficients must separately sum to at most 500 per pass, counting
   even closed gates. This rules out a two-cell swap that would toggle
   wet and dry forever. Pumps use the two inventory limits instead.
   A positive heater
   then adds 50 tokens. An off heater removes up to 25. A cell without
   a heater exchanges no heat with the outside.
5. Add supported loads from leaves toward the ground. Each child has at
   most one parent. Cycles are invalid. Wet starts at `water >= wet_at`
   unless the threshold is zero. Hot starts at `heat >= 1000 + latent`.
   Wet strength is half dry strength rounded down. A nonzero dry strength
   enables failure when the total load exceeds current strength. This
   bearing can recover. It keeps transmitting load until the recipe's
   response changes it. There is no elastic stress tensor or crack solver.
6. Publish the whole cut or keep the previous one on refusal. Set the
   last change tick for any flag change. Record first wetting, including
   tick zero. Emit at most one before/after pair per changed cell in
   index order, with bits 1 for wet, 2 for hot and 4 for failed. The next
   interval sees the new conditions. Weather at the new tick runs after
   publication. No split stage can trigger a condition.

At every cut the total water equals the initial total. Total heat equals
initial heat plus supplied minus removed. Conditional links change which
faces can carry stock. The `open` reporter says that at least one enabled
non-pump link names the cell as its destination, even when flow reverses
or stops. It reports the mask just used.

The equal-capacity closed water kernel can subdivide an interval into
2, 4 or 8 frozen passes. Divide the coefficient by the pass count before
rounding flux. Split the rate evenly, assigning remaining drops to the
earliest passes. Observe flags once at the outer boundary. Refinement
can reduce time error and increase quantization error. It is unavailable
with controls, pumps, supports or thermal activity.

## Calling the engine

Use `World::ask` for authoritative control changes and
`World::material_value` or the field reporter to inspect a cut. A late
command below the accepted sender sequence expires unless there is an
exact retained receipt. Pending time remains explicit. All cells, even
remote cells, use the same exact discrete update. A host can delay the
next interval. It never extrapolates a sleeping bank.

Rust tools can use `FieldSpec::demo()`, `Field::new` and a reusable
`Stepper::new`. Call `step` once for each accepted interval with a pure
region and key lookup. Validate imported cuts with `Field::validate`
and read them with their matching recipe. The raw kernel supplies no
clock, command deduplication or save authenticity. Use the Living owner
for those services.

On desktop the server projects absolute translations of root decorations
and kinematic bodies before physics sync. The fraction is the reading
clamped to zero through full, divided by full. A drive supplies external
motion. It does not transfer drops to an actor or debit energy for cargo.
Keep other position writers off driven actors. Drives and terrain supports
stay in their authored scene. Don't add Persist to them during play.
Live drives require Play time with at least one fixed step per interval,
the same fixed rate in every scene and no time away. The
standard host sends the resulting poses to LAN guests. Both integer arena
profiles reject Living recipes. They admit just a separate, fixed
[two-store pump](../multiplayer-arenas.md#pump-the-sluice) under their
existing match clock and accepted inputs. Web, mobile, VR, continuous portals and cloth
are outside this field profile.

For actual VOXEL operations see [terrain transitions](../voxel-edits.md)
and [dynamic tanks](plugins.md). By default a tank exchanges stock with
its own finite supply. A carried cell replaces that supply for one owner.
There is no automatic transaction across arbitrary plugin stores.

## Terrain sites

For a valve that depends on actual geometry, choose **Terrain sites** in
Finite materials. Assign a store and a named link valve to a pair of cell
positions and palette IDs. Use a shared save. A site can change material
in place or move one cell horizontally. The native VOXEL adapter requires
supported cubes of equal density with ordinary CPU meshes. Each of up to
16 sites has exclusive use of its positions. Keep its valve separate from
heaters. Choose a different store for a moving rigid body.

The store owns the same inventory, support links and history in both
positions. It represents a fixed pair of addresses. An empty first position
and the second cube in place allow the named valve to open. A positive
control and any watched condition are still required. In the first
position the valve is closed. Use the same positions and IDs on the
provider's [terrain blocks](../voxel-edits.md) to move the cube. Read
`moved` on the store for the last accepted position, 0 or 1. In-place
changes use the palette ID to distinguish them.

The fixed host reads the provider after commands and before the interval.
It checks the current session, mesh epoch, installed tick and one common
generation and revision across sites. A missing support, unexpected cube,
pending collider or unavailable neighbor blocks the entire interval.
The clock and the inventory wait. The host discards an uncommitted cargo
proposal if its sites changed while waiting. It checks the sites again
after a mass change and before a save. A conflicting edit during the same
mass solve stops Play. A later independent edit is input to the next
interval. Check the live field and wait for the next accepted tick before
saving.

This is position-based ownership. A matching replacement cube is
equivalent at the next observation. The field does not assign a movable
identity to every palette block or infer flow paths across arbitrary
edits. A field with sites requires the native fixed-step host. Standalone
stepping, away time and unobserved editor preview refuse it.

## Carried water

Set **Carried cell** to the exact id of an initially empty store. Set
**Grams per drop** to a positive integer. Their saved names are
`carried_cell` and `grams_per_drop`. Full mass cannot exceed a billion
grams. Use named, switched pumps and no static support links on that cell.
Choose a shared save below. Assemble one tank with the same owner id,
capacity and grams per unit. With this binding, only the field can move
the water. A tank reading with `source:"field"` reports the same drops.
Add them to the world total once. Direct tank transfer is disabled.

An interval can fill or drain the tank. Opposing flows in a single
interval are refused even if the net change would be zero. Intake arrives
at rest in world space. Discharge carries the port's point velocity.
The ground network serves as an external reservoir for momentum and
work. It keeps the actual water and heat debits and credits. The
[mechanical receipt](physics.md) records energy and impulse separately.

When the carried amount changes the server holds the entire proposed
interval. Until the matching body is ready, `waiting` on the carried cell
is 1. Other readings, drives and time stay on the old cut. Incoming
commands can retry after acceptance. Shared Play admits at most one
outstanding interval and counts later blocked ticks in `held`. This
slows the field clock when a lift is delayed, even at equal rates.

The trusted native host stages one mass update and drives the proposed
poses into that same solve. It checks the signed change in installed
kilograms against the field and validates the pose tick, body identity,
shape, material revision and provider receipt. Only then does it call
`World::accept_cargo`. Ordinary reporters never see a proposed cut.
`World::staged_drive` and acceptance are host integration hooks, outside
the block API. If readback fails, Play stops. Restore the last settled
save. This path qualifies the linked VOXEL adapter in a single ordinary
frame. It does not make other providers trustworthy.

## Shared saves

Use **Shared save plugin** in Finite materials to name one linked
provider. The [Material Lock example](../../plugins/voxel/samples/material-lock/README.md)
sets `checkpoint_plugin` to `com.blockworked.voxel`. Choose one 3D scene,
Play time, no time away and save only when asked. Keep VOXEL's separate
persistence off. Use a solid, nonstreaming cube world with ordinary CPU
meshes. Before Play choose **Shared save slot** (`checkpoint_slot`).
Leave it blank for the default. A lowercase key such as `second-yard`
starts or resumes another slot for the project, including saved variables.
Stop Play to change it. To return to a previous save, restore the same
key and settings.

The ordinary Living save block requests a copy. The server captures after
fixed-step physics readback. Both owners have to be settled, including
the Living event queue, touched terrain colliders and every dynamic body.
Pending mesh changes, worker jobs, joints, seated riders and fragments
prevent the copy. Check `saving`, `save_error` and `saved_tick` with the
field reporter on a cell such as `@bank`. A value of -1 means no completed
save. Wait until writing finishes. A refused request reports a reason
and leaves the old save in place. Retry on a later step.

The format 3 copy covers the field, controls, calendar, fraction toward
the next interval and one plugin payload up to 16 MiB. It pins the
project, active scene, branch, slot, fixed rate, linked plugin hash and
resource records. A checksum binds both parts to one cut. It detects
accidental mismatches and supplies no proof of origin. There is no
separate plugin journal to replay. The plugin restores once into a fresh
world and republishes its meshes with a new session id. The saved solver
tick records where the snapshot came from. Always read a fresh pose
before applying the next command.

Player transforms, script stacks and unrelated stores are outside this
copy. Loading resumes gameplay from the start scripts, so look up
existing bodies by owner and read the installed terrain before creating
anything. A forced shutdown can lose changes since the last completed
save. Neither the editor's project Save nor stopping Play requests this
checkpoint.

For a read-only audit of the inventory and its save envelope, run
`cargo run --locked -p blockloom-core --example material_bench -- inspect /path/to/world-1`.
It prints each store and the accepted clocks. It checks the compressed
copy by itself. It does not apply later journal entries or install a
plugin. Use Play to verify geometry.
