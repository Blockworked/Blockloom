# Original creature kit qualification

This is the historical baseline at `f890705e`. See the [current runs](RESULTS.md) and [comparison with the study](../../../docs/creature-studio-audit.md) for the Studio work.

Scope at Blockloom base 9717fa24, Linux x64, installed native player
`/usr/lib/blockloom/blockloom-runtime`, debug authoring tool, Core Ultra 9
275HX, shared machine. The runtime source is unchanged. The installed
player predates this branch. These results cover the supplied tracks, rigs,
stage and camera combinations. See [launch and checks](README.md).

## Matched encounters

[Keywing rows](evidence/key.csv) use seeds 0 through 11 for each profile.
[Tide pool rows](evidence/tide.csv) use seeds 0 through 23 for each plan,
played separately. Each row starts with the same authored control.
The two walkers also play together in the seed 2 project. All five
controls completed. The following rows exclude controls. Median draw and
bake and clearance times include rejected draws. Native time includes
only launched cases, from spawning the player through scene load, headless
simulation, verdict and exit. Times exclude writing the pack and artist
work. Clearance can return early. Do not interpret these as GPU frame times.

| Form | Draws | Unsafe, unplayed | Native successes / starts | Bake ms | Clearance ms | Native ms | Control native ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Smooth | 12 | 7 | 5/5 | 1.73 | 1.95 | 828 | 1310 |
| Cubic | 12 | 7 | 5/5 | 1.77 | 1.87 | 871 | 951 |
| Planar | 12 | 7 | 5/5 | 1.80 | 1.90 | 889 | 895 |
| Crawler | 24 | 6 | 18/18 | 2.71 | 28.98 | 1123.5 | 1286 |
| Wader | 24 | 16 | 8/8 | 1.63 | 9.33 | 1155.5 | 1286 |

The 84 draws had zero ill-formed recipes, 43 unsafe motions, zero skipped
admitted cases and zero unexpected functional failures. All three birds
delivered at seeds 1, 2, 3, 8 and 11. In each profile the key hit the
gate five times at interval 139 and twice at 203. Five crawler crowns
and one attached mark hit the shelf. Sixteen wader toes hit the first reef.
Repeated sweeps agreed on decisions, first failure and native outcome.
Actor UUIDs and timings vary. These are correlated draws on fixed tasks.
The authored kit remains the default and fallback. Generation adds
choices and rejection work. No gameplay or productivity advantage follows.

## Native tests and counterexamples

The seven example tests cover controls, deterministic gait and keywing
replay, support, locks, subsets, uncleared swings, sub-tick crossing,
role and cell mutations, immutable saves and stale review. The separate
motion filter passed 23 tests. Both ordinary golden schema and byte
round-trip tests passed. The manual fixture rewriter stayed ignored.

`qualify.py --export` uses fresh processes. Each of the three bird rows
below includes an authored control, seed 1 near and far, accepted project,
scene reimport, Linux export pack, edited scene, copied game with future
recipe version, copy without kit metadata and the surviving project
after refusal. Successful delivery took 329 test ticks. The negative
controls displace the key (tick 3), silence the eye (74) and silence the
call while leaving the flash (149). Each must fail for its own reason.
The dam test passes by stopping before the obstacle. It earns no arrival.

| Profile | Expected passes | Expected failures observed | Crest frames near / far | Peak cue pixels near / far |
| --- | ---: | ---: | ---: | ---: |
| Smooth | 10 | 3 | 16 / 15 | 383 / 174 |
| Cubic | 10 | 3 | 16 / 16 | 730 / 329 |
| Planar | 10 | 3 | 16 / 16 | 734 / 291 |
| Tide pools | 4 crossings and 1 stop | 0 | n/a | n/a |

A 40 mm wader swing fails before Play at tick 80. In each narrow port
test the empty beak and handle clear. The carried key fails. The Rust
checker sweeps every piece between keys. Independently, `audit.py`
decodes final pack geometry, checks the visible bodies, intersects
per-axis time intervals for every translated box against the stage
and checks planted support or both tips, custody track and crest timing.
It also catches narrowed exported ports. Bounding boxes conservatively
enclose round parts. This is an external check on baked data. Native
tests independently run the blocks, compare observed transforms at
ticks, inspect the parent and check the endpoint and receiver.
Kinematic bodies do not automatically stop at a new solid. Repeat
clearance and native tests after editing. Arbitrary scripts, rotations,
moving floors and general physics-driven grasping are outside this proof.

Six seed 1 native Play captures used a private X display, Vulkan on RTX
5080 Laptop, 960 by 720 at 30 fps. The pixels above are the maximum
turquoise mask in a body-relative region in `check_cue.py`. The call
occupies keys 132 through 163 at 60 Hz. This measures a visible interval
at two fixed cameras, without measuring human recognition or accessibility.
The paired marsh capture uses seed 2. No hosted, mobile or VR exports,
GPU budget, creator timing study or historical player matrix were tested.

## Study 530 decision record

Replayed the dossier's 26 JavaScript programs, including the seam probe
and V1 to V7, against their archived results. All matched after trimming
terminal whitespace. Those finite examples guide the following decisions.
The counts above are from this implementation alone.

| Track | Implementation, check and boundary |
| --- | --- |
| R01, R02 | Family role paths survive resizing. Rig verification rejects missing contacts and aliases. Named random draws and explicit pins share the manual kit. No inferred correspondence by child order. |
| R03 | Use joined primitive parts. Tests follow the posed leg links and gripping ends. Continuous implicit remeshing, manifold guarantees and arbitrary neck repair stay out. |
| R04 | Cubic is solid eighth-metre cells in local rectangular runs, one material per run. Test occupancy, material and exact box size. Paper has its own 2D layers, bib and tail. Play all three separately. |
| R05 | Protected badges use wing-relative positions and separate actors. Test pinned choices across rolls. No UV transfer, mip or arbitrary texture preservation claim. |
| R06, R07 | Reuse Flight, Gait and two-bone IK offline. Follow asymmetric leg phases and test each interval for a stationary supported foot. No imported weights or deck retargeting. |
| R08 | Sweep all body and limb pieces including paint relief, both gate sides and the load. Negative tests include a thin between-key obstruction. |
| R09, S1, V2 | Preserve the same actual signal geometry at both cameras. Test native composed frames. No fades, proxy, moment reduction or LOD swap justified. Other cameras and interruption remain unqualified. |
| R10, S2, V3, V7 | The ordinary eye uses DistanceTo, then the load tests both tips, handle, jaw, its own position and empty custody. Only the load requests SetParent. Check MyParent through carry and after release. Test the receiver and the three interventions together with each profile. One bird and one attempt only. No competing claims, actor credit or general hearing model. |
| R11, V4 | Digest covers source, binding, pack and ancestry. Reread the direct base including the previously absent rejection and current scene. Test a recipe edit and a separate saved scene edit. Stage and read back before publication to a fresh folder. No shared writer transaction, live selection query or GC. |
| R12 | Keep immutable earlier projects. Future recipe and metadata removal tests exercise the baked game. Undo restores the older pack without a draw. No persistent population migration, checkpoint transfer or guarantee for arbitrary old binaries. |
| R13, S3 | Validate actual actor IDs, scene dimension and solids on each profile. Check saved, reimported and built scenes. Scope is one scene of built-in assets. External package chains and ambiguous imported rigs are unqualified. |
| R14, V5 | The held-out ranking probes give no reason for a learner. Keep independent bounded draws. Run the Linux pack and audit its tracks. Hosted animation resampling and training are excluded. |
| R15, V6 | Authored controls solve every task. Suppressing detection and closing the dam change outcomes. No new strategy, timely player comprehension or authoring cost break-even demonstrated. |
| V1, V3 | The payload crosses between the named gate halves. Hinge samples supply translated pieces with fixed dimensions, so the actual in-between path is linear. A rotating rigid proxy would need a different bound. |

## Integration findings

The runtime's `model.rs` attaches glTF scene zero and `find_part` takes
the first case-insensitive descendant. `scene_probe.py` builds a single
green control and two files with asymmetric red parts named Jaw and jaw.
Changing only the default scene from zero to one still drew the two red
parts in native Play. The single-scene control drew green. Duplicate
bone selection was inspected in source only. The kit refuses ambiguous
role names and uses explicit native primitives. It makes no skinned GLB
support claim. The existing VOXEL provider lacks an animated actor socket
and custody binding for the subcell assembly. `bird voxel` fails explicitly.

The kit uses ordinary blocks and the existing actor hierarchy in
`world/lifetimes.rs`. No skeleton hand assumption from `holds.rs`, Brain
extension or Skill Lab dependency. The project and pack readers and
desktop build remain the owners of loading and export. The CLI reimports
a saved scene, without invoking a model importer. Authoring lives in
the example and reusable core module. Studio can edit the saved actors.
No kit-specific Studio panel or editor interaction study was added.
