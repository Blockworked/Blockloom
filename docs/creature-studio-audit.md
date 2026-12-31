# Study 530 implementation audit

## Baseline before the Studio work

Compared `git diff 9717fa24..f890705e` with the original
[kit evidence](../blockloom-core/examples/creature_kit/EVIDENCE.md) and
the corrected study. The five commits added 3,653 lines. Of those, 401
were shared Rust code, including a module declaration. No Studio, app,
runtime or provider code changed. In this table native means the prior
installed Linux player. Rust example unit cases and archived research
models are separate from native gameplay. The dossier probes count as
zero implementation tests.

| Study | Shared product code at f890705e | Example only | Previous native evidence | Remaining gap |
| --- | --- | --- | --- | --- |
| R01 Identity | Rig::bind and verify check actor, path, cycles and functions | Adapter chooses required paths | Saved actors reopen | Author-owned stable IDs, true socket frames and pin migration |
| R02 Grammar | draw hashes a named stream | Bird and Pair encode every permitted choice in Rust | 41 admitted generated runs | Build a new topology and select parameters in Studio |
| R03 Connections | No seam contract | rig.rs places beads, tests check adjacent leg centres | Posed actors drawn | Enforce solid overlap along a named moving joint |
| R04 Representations | Profile and rectangular CellBlock | keywing::pose draws three charts, studio.rs refuses voxel literally | 2D and both primitive 3D packs run | Trace actual provider, distinguish masks from boxes and exercise its public boundary |
| R05 Surface | Function::Mark is a label | sun, bar, twin and walker relief | Captures measure the crest | Role-local coverage, mirrored orientation and protected asymmetric edits |
| R06 Rig | Socket reference checks | Flight and two-bone samples feed lists | Per-tick positions checked against lists | Editor joint limits, binding and seams away from rest |
| R07 Support | Gait::cruising initialises speed | marsh::qualify checks a stationary floor | Fixed journeys, precomputed dam stops | Move the support in Play and check live contact |
| R08 Clearance | swept_overlap tests an interval envelope | keywing::clearance and marsh::obstruction, Python pack audit | Only admitted cases run | Independently check rejects too, new habitats, changed obstacles in Play |
| R09 Distance | No new LOD path | check_cue.py counts a flash mask | Six fixed camera recordings | Read a patterned moving surface at both distances without adding LOD |
| R10 Sensing and action | No new behavior owner | encounter::pickup expects one pose at tick 70 | Parent checks and three negative interventions per profile | Retarget or stop on current evidence, qualify contact and mutation |
| R11 Adoption | history::accept checks and publishes new folders | CLI preview, compare, undo | Recipe and scene change refusals in Python | Studio review, current revision and protected edits at commit |
| R12 Lifetime | Append-only project snapshots | Future or missing recipe exercise | Cold project opens | Mid-action save, fresh process, unload, return, no duplicate item or effect |
| R13 Package | No loader or export changes | studio::export calls stock builder | Installed player read four exported packs and GLB probes | Run the newly built Studio, Play child and exported executable |
| R14 Selection | No learner | Small fixed seed sweeps | One route per form | Independent habitat checks with denominators. Keep explicit control unless evidence favors ranking |
| R15 Interaction | No new player affordance | Suppress detection or open the dam | Delivery and stop | Different effective input and outcome, visible instructions and human evidence boundaries |

## Test plan fixed before new implementation

Keep original seeds 0 to 11 per keywing adapter and 0 to 23 per walker.
Replay authored controls first. Include rejected candidates in independent
geometry checks. Separate static admission, launched tests, skipped tests,
failures and functional successes. Report timing separately. In the new
family use the same part graph for manual and generated arms. Compare
at least two unseen arrangements, including an off-centre obstruction and
a tighter aperture. Keep deliberate broken graph, lost marking, wrong
input, missing contact, changed support, moved item, blocked carry and
replayed delivery cases out of ordinary yield. Require actual branch
binaries and fresh saves. Test both near and distant poses. No inference
about human recognition, creator time or independent family generalization.

## After the Studio and surface work

Compare from the same base. [Launch steps](../blockloom-core/examples/creature_kit/RUNS.md),
[results](../blockloom-core/examples/creature_kit/RESULTS.md),
[creator steps](../blockloom-core/examples/creature_kit/STUDIO.md) and
[the 515 boundary](creature-515-handoff.md) give the test inputs and
limits. Core paths in this table are under `blockloom-core/src/creature_kit`.
Example names refer to `blockloom-core/examples/creature_kit`. Native
means Rust tests or the built Studio and player. Independent Python
geometry and frame audits are additional measurements. No research
probe or static check receives traversal credit.

| Track | Reusable product code | Native test or run | Example and measurement only | Gap or decision |
| --- | --- | --- | --- | --- |
| R01 Identity | `Rig`, `refs.rs`, `appearance.rs`, `appearance/mount.rs` and `family.rs` bind a family, function, persistent key, edition and occurrence | `creature_parts` rejects ambiguity and replacement. Edition tests reject a stale result even at a reused path | Marsh shoe on a real 515 foot. One hidden visual source | No living traits or individual journal here. A per-occurrence consumer still belongs in 515 |
| R02 Grammar | `Family`, GPUI `creature_kit/draft.rs` and `view.rs` implement sockets, actions, bounded draws, locks and explicit retries | `creature_kit.py` builds the eight-part Bellroot from blank, rejects an impossible extension and accepts a single-part revision | Bird, walkers, planted encounter and the supplied habitat books are designed examples | The graph editor has an anchored planar vocabulary. It cannot invent arbitrary mechanics or a 3D skeleton |
| R03 Connections | `family/geometry.rs`, `surface/loft.rs` and `surface/sweep.rs` require adjacent solids and pins through the declared motion | Floating spur, off-host paint, broken joint, mirroring, two off-axis tears during motion and stroke tests | `audit_surface.py` checks each saved pin against triangle crossings or actual sprite alpha | Overlap of rigid layers is intentional. No universal watertight skin or arbitrary continuous self-intersection proof |
| R04 Representations | `surface/mesh.rs`, `mesh/cells.rs`, `raster.rs` and optional `provider.rs` | Separate smooth, cubic, planar and crawler editor and native runs. VOXEL mask round trips, real solver lift and release, explicit actor refusal | Each book has its own sections, sampling and sockets. Provider harness imports carved occupancy | Playable grid is a meshed lattice. No VOXEL actor endpoint or textured subcell parity |
| R05 Surface | `surface/paint.rs`, `mesh/filter.rs`, region charts and GPUI `surfaces/controls.rs` | Stable stencil after size and detail edits. Exact reflected triangle partition test. Repeated grid frames after separating coplanar sockets. Studio changes first primary and ridge constraints | Emitted triangle and pixel measurements in `audit_pattern.py`, plus matched neutral and habitat frames | Physical socket coordinates preserve size. Cell quantization and raster coverage affect apparent edges. Human art review open |
| R06 Rig | Explicit socket and axis bindings, rigid motion tracks, section envelopes and graph joint types | Native malformed graph, identity, bounds, rebind, payload and movement tests | `wildlife.rs` authors paired wing roll, jaw pitch in the profile plane, crest flare and limb turns. The earlier examples use `creature_motion.rs` | Rigid actors only. No ambiguous multi-scene bone import, skin weights or hosted clip retargeting |
| R07 Support | Graph compiler emits stock support, contact and position checks. Existing gait solver remains shared | D moves the platform while carrying. Prompt and native test require regained support. Two walkers traverse the fixed stage | `clearance.py` measures projected toes. Walkers use their authored kinematic route | Safe suspension for the sliding mechanism. No general planner, changing ground or force-based gait claim |
| R08 Clearance | `swept_overlap`, `swept_ball`, `surface/sweep/{contact,payload}.rs` and graph stroke checks | Hidden spur and between-key cargo regressions, delivery interrupts, closed dam and oversized key | Original 84 plus inlet and graph cases scored before admission. Independent saved geometry audit for the painted books | Bounds are conservative. No independent mesh score when no mesh was emitted. Static rejection never counts as walking |
| R09 Distance | Existing player model culling and material filters, no new renderer | Captures from the branch player using neutral, ink, orbit, normal, distant and withdrawal cameras | `screen_audit.py` measures a visible crest relative to a separate event caption, ink, silhouette and return | Extreme-distance loss is measured separately. No guarantee of human recognition or transition on other devices |
| R10 Action | `family/game/rules.rs` emits perception, live grip, support, obstacle and parent checks through ordinary blocks | Native tests move the target, close the opening, dislodge the handle and perturb the platform | `encounter.rs` and `encounter/response.rs` author the keywing's opportunity and safe cancellation | The bird has one pickup window. No path search after a blocked attempt, no Skill Lab dependency |
| R11 Review | Studio modal, app `commands/creature_kit.rs`, `history.rs` and `history/files.rs` stage a fresh exact proposal | `creature_review` checks changed draft, saved scene, occupied destination, stale source and repeated apply. Clean ZIP, damaged counter, Studio undo and redo on both editors | CLI compare, accept, reject, undo and immutable project copies | The graph regenerates its own encounter. Edits outside the recipe stay in the original project. Surface-only review starts from saved actors |
| R12 Lifetime | Append-only accepted projects, immutable look index, live holder and saved checkpoint checked by generated blocks | Painted export boots five times including mid-carry, leaving, returning, completion, legacy slot and stale holder. 515 fixture reloads before and after mend | One seed, one named grip, one receiver, one transfer in the nursery | No inter-version network run or persistent appearance cache. Existing 515 authority owns living state |
| R13 Packaging | Content hashes, edition lookup, project read-back and existing desktop builder with collision cook | `creature_package.py` compares source, reimport and shipped files, launches the named executable and verifies the actual process | `scene_probe.py` reproduces scene-zero selection on the new player. The CLI builds Linux packages | No web, mobile or VR result. No change to the shared scene loader or package format |
| R14 Selection | Named deterministic streams, explicit subset and locks, user-requested first passing graph within eight more draws | Repeated geometry, repeated baked bytes, failed search kept in the Studio view, native outcomes of both manual and generated arms | `studio_sweep.py`, `reference.py`, `wildlife_sweep.py`, paired locked-face comparison | No independent human preference set or functional deficit in the authored controls. Retain manual control, no learned ranking or automatic adoption |
| R15 Interaction | Call and receiver choices produce distinct editable branches, prompts and outcomes | Matching calls and directions succeed. Wrong input, unavailable support or absent nest withhold credit. The ordinary Room layout game still plays | Bellroot changes where the seed goes. The keywing can be interrupted. Walker damage and habitat lore are outside the kit | One actual alternative interaction, no claim of added playtime, human comprehension, accessibility equivalence or authoring speedup |

### Corrections applied to the evidence

- A fitted contact has to carry its payload through the opening. Check
  section bounds and intervening poses even on the link with the valid
  tip. Both jaws must touch the same live handle. No sum of contacts
  across time can replace the held interval. The fixed pair of pads is
  one binding. No search over general multi-hand assignments is claimed.
- The protected mark is a local outline, ink and role. Mirroring also
  reflects triangulation. Inspect each projection in motion. A silhouette
  or mean color alone cannot certify the mark. Check a signal relative
  to the event, including the far view. No blend between two different
  models is introduced.
- Preserve a specific accepted version and its files. Refuse stale
  source data at publication. On a living body, check the occurrence
  again when taking a prepared visual. No garbage collection of old
  editions or retention protocol for a remote reader is implemented.
- Count the sessions and tested inputs. A frame is not a new family.
  A static pass, an animated route, a paused safe stop and a delivered
  item are separate outcomes. The conditional learning and proxy
  extensions have no demonstrated improvement over the authored arm
  in these encounters. Human and out-of-sample evidence would be
  required for broader claims.

### Other shared files to inspect

The [handoff](creature-515-handoff.md) lists the eleven files shared
with 515. The remaining edit points outside the kit, tests and examples
are as follows.

| Area | Paths | Why |
| --- | --- | --- |
| Core | `blockloom-core/src/creature_motion.rs` | Start the existing gait in a steady stride for the short walker routes |
| App | `blockloom-app/src/commands/{layout.rs,layout/storage.rs,review.rs}` | Share project ownership checks and publication of a new folder. A clean kit import may have no local revision file. Room layout retains its stricter existing check |
| Studio | `blockloom-gpui/src/{dialogs.rs,library.rs,workspace/menus.rs}` | Open the modal editor and surface tools from the existing project UI |
| Runtime | `blockloom-runtime/src/{plugin_joints.rs,plugins.rs}` | Register a test module and make the existing plugin helper available under the plugin test configuration. No new production system |
| Architecture | `docs/architecture/{data-model.md,rendering.md}` | Explain the saved files, lookup, collision and display limits |

The Studio commands use the same backend review that guards publication.
The graph chooses among authored interactions. A new behavior outside
that vocabulary still requires ordinary game logic. The kit has no
changes in the VOXEL plugin, protocol, player pack reader, inheritance,
renderer or NPC training.
