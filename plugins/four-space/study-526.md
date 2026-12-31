# Ultra #21 decision record

The input is Blockworked Research study 526, `studies/526-true-four-dimensional-worlds.md`,
its `experiments/526-true-four-dimensional-worlds/` dossier and
`reviews/2026-12-30-ultra-true-four-dimensional-worlds.md`. The dossier's
`integration-corrections.md` and the S2 erratum supersede the historical
predicates. The study inspected Blockloom `2fb00b84`. This work started at
local master `9717fa24`. Existing engine features below refer to that checkout.

The first profile is a single-player fixed Euclidean chart, prescribed rigid
motion, a local grip, boxes and balls. A different observation plane changes
neither the chart nor its metric. An ordinary 3D world provides a camera
and rendering. Its gravity, contact solver and units stay as they were.

## Recommendations and ownership

| Lane | Existing support | Implemented here | Missing evidence or decision to expand |
| --- | --- | --- | --- |
| R01, independent W | TwoD and ThreeD project modes, plugin records and runtime hooks | One optional component per scene, explicit centimetres, bounded double precision XYZW, IDs under the owning actor, local calculations before drawing in metres | Large coordinates, page changes and moving physical charts need their own bounds and reference motion. |
| R02, orientation | 3D actor placement | Proper orthogonal 4 by 4 matrices, world and local increments on six planes, two orthogonal planes evaluated at the same phase, hierarchy and inverse tests | Spin pairs, fitted orientations, arbitrary animated paths and compression need lift, phase and round-trip tests. |
| R03, solid authoring | Opaque component values and typed project asset references | Closed balls and rigid orthotopes with positive extents. Child leaves keep their own IDs and materials. Invalid shape, transform, size or tree is refused. | No simplex importer, affine bake, sculpting or general Boolean union. A compound is a collection of primitives. Each surface belongs to its leaf. A union needs topology, shared-facet and partial-overlap tests. |
| R04, narrow phase | Rapier owns stock games | Common-time slabs, piecewise squared distance for rounded shapes, and the box difference's own and mixed facet axes. See `contact.rs`, `contact/whole.rs` and `tests/kernel.rs`. | No arbitrary convex support solver, contact normals, distances or penetration depths exposed. Require independent original-feature and support certificates before widening. |
| R05, dynamics | 2D and 3D rigid bodies | Prescribed kinematics only. A blocked request keeps the prior pose. | Free bodies need six-component spin, covariant inertia, phase, energy, impulse and event-order oracles. The aligned single-contact fixture alone is insufficient. |
| R06, viewing | Noncolliding stock mesh submissions | Exact analytic ball radii and box edge intersections. Oriented view, closed caps, per-face winding, source-local UVs and separate optional projected guides. See `view/` and `tests/render.rs`. | Smooth sections have a finite tessellation. Arbitrary cells, hidden-surface unions and other devices need independent silhouette and provenance tests. |
| R07, continuous time | Fixed ticks and ordered commands | One normalized interval per request. Both bodies and every leaf share it. Rotation uses interval bounds on relative motion. Unknown clearance blocks movement. | No earliest-event or elapsed-time claim. A first-event API needs verified brackets, budget, simultaneous events and discontinuity semantics. Separate calls execute in sequence. |
| R08, compounds | Parent IDs, ordinary compound colliders | Root-driven transforms and independent leaf tests. A hit identifies the two parts. | No pressure, wedge response, friction, resting stacks, general manifolds or seam impulses. Require a game where a bounded support rule loses on matched outcomes. |
| R09, coverage | Ordinary scene loading and VOXEL streaming | Resolve and validate the complete resident list before querying. Scan it directly, at most 128 parts. A missing parent or over-budget tree fails. | Sparse pages and acceleration require a measured win over this scan, zero missing pairs and explicit partial-coverage results during refits, teleports and eviction. |
| R10, traversal | Remappable project actions | Continuous W travel in both levels. The second uses two passages with shared XYZ, a divider, a gate and a moving key. Arrival reads accepted positions and actual contact. | No character motor, surface support, navigation graph or reachability claims. Require matching swept avatar, obstacle timeline and successful native arrival. |
| R11, authoring | Studio forms, scene tools, undo and project history | An inspected component drives editable forms, a slice slider and ID list. A click rechecks the ray, owner and revision. Ambiguous picks require explicit selection. Undo restores source data. | No certification of delayed GPU readback, mixed ordinary geometry selection, same-pixel edits during camera motion, collaborative edits or accessibility outcomes. |
| R12, illumination | Bevy depth, shadows, lights and materials | Ordinary section lighting. The separate guide mode passes the depth test, remains unlit and casts no shadows. A physical segment reporter queries a specific solid. | Intrinsic light, sound, transmission and indirect transport require full material and blocker coverage and an actual gameplay use. No decisions from brightness. |
| R13, lifecycle | Project saves, plugin lock, package validation, desktop export | Versioned source, target-native library, editor validation before Play and Build, source-based cold reconstruction, no feature required on ordinary projects | No in-progress game save, network authority, replay guarantee, crash recovery or accepted-prefix log. Keep those separate from authoring persistence. |
| R14, cost | Packed mesh attributes, instances, player frame profiler | Bounded CPU cuts and existing raster path. Static and moving geometry are separate. Untextured balls share a unit mesh per material. Textured balls share it only for identical source charts, offset, basis, radius and tint. Measurements include a distinct chart per part. | No GPU slicing, asynchronous worker or new device cache. Require matched geometry, labels, cold frames, cancellation, device loss, retirement, memory and paired latency data before adoption. |
| R15, player task | Native blocks, scripts and input bindings | Clamp, a W-fixed 3D comparison, a second editable mechanism and a rendering lab. The independent lookup in `tests/peg.rs` matches all 241 straight centerline crossings. Moving and resizing the peg changes 26 answers. Recomputing the lookup restores agreement. | The 3D control tests loss of W. A finite table wins on simplicity for that fixed question. Compare unseen edits, author time and blind play before claiming a broader advantage. |

## Cross-cutting decisions

| Lane | Result in this profile | Open gate |
| --- | --- | --- |
| S1 | Closed time intervals and one owner. The grip acquires a visible leaf and carries its root even off slice. All parts must clear the same request. | No marker-based conversion, free response or mapping of arbitrary rational phases to real event ticks. |
| S2 | Opaque section first. Lift an analytic front hit through the frame and check the submitted triangles. Report the leaf, local and world point, side mask and UV. The list can explicitly select an off-slice source. | No facet editing. Ties, ambiguous silhouettes, rear-boundary and synthetic cap hits do not earn a click. Hardware presentation stamps remain unqualified. |
| S3 | A grip never leaves the domain. Changing the view preserves all source coordinates. The 3D comparison restarts from the authored scene. | No 4D to 3D custody transfer. A token and a finite body have different admission conditions. Require current visit, capacity, clearance, authorization, atomic commit and recovery for either direction. |

## Review corrections applied

- V1. Check both orthogonality and determinant +1. View rotation carries no
  physical frame velocities. A physical moving chart needs origin velocity,
  orientation derivative and angular-rate terms at the accepted time.
- V2. The public path has fixed endpoints 0 and 1. Negative movement is a
  signed displacement or angle. Callers cannot supply reversed bounds.
  Exact slab denominators are positive. The revised S1 run supersedes its baseline.
- V3. Endpoints alone never admit a turn. The rotating box test clears both
  endpoints and hits in the middle. An inconclusive interval is blocked.
- V4. The ray starts at the supplied origin. Only a source entrance in
  front of it is eligible. A rear boundary at the origin, a clipped
  interior and lower-dimensional tips grant no edit rights.
- V5. Keep every occurrence through the leaf scan. Test face tags against
  the inverse-transformed source plane independently of mesh volume.
  Source IDs and revisions stay separate from draw slots.
- V6. No historical receipt, alternate branch or remote transfer is exposed.
  The scene generation changes on each new edit, including an edit after undo.
  This protects local picks only.
- V7. Reject ordinary stretch, rotation, scale and parenting of the owner.
  Dimensions belong to the primitive. Future affine support needs world-radius
  counterexamples in both directions and recertification of every consumer.

## Gate status

0. The optional domain and units are implemented. No change to ordinary
   project dimension, placement schema, physics, networking or VOXEL.
1. The small playable profile, public authoring and comparison are implemented.
   See [verification](verification.md) for exactly which builds ran.
2. Bounded geometry and opaque front picks only. General convex complexes,
   provenance through arbitrary clipping and actual display epoch guarantees
   stay open.
3. Dynamics remain gated. Neither level needs gravity or impulse response.
4. Cross-dimensional conversion, durable transfers and multiplayer remain gated.
5. The measured baseline is a CPU slicer. Streaming and GPU compute remain gated.
6. Intrinsic perception, extended shape authoring, blind human comparisons,
   one-switch accessibility, comfort and other devices remain open. Curvature
   and VR are separate work.

The 27 dossier programs ran as research controls. Comparing parsed JSON with
their archived outputs gave 26 identical results. R02 passed with maximum
error about 9.99e-16 versus 1.11e-15 in the archive. R04, S1 and S2 expanded
or corrected counts replace the relevant earlier figures. No synthetic count
is included in the native test totals.
