# VOXEL verification

Use the same signed world for edits, nearby physics, distant terrain, saves
and multiplayer. Keep test saves and the project library separate from the
creator's own files. Test the installed package and each shipping target
independently. A linked Rust test establishes only the behavior it runs.

## Ground snap

Run the focused controller checks from the workspace root.

```sh
cargo test --locked -p blockloom-core --lib -- physics::controller:: physics::motor::
cargo test --locked -p blockloom-runtime --lib -- controller_tests:: streaming_safety_tests:: deck_ride_tests::
```

On Linux at 60 Hz with a reach of 0.30 and no support, the original native
3D sweep moved down 0.30272502 units on the first tick. The corrected move
descends 0.002725 units under gravity, within 0.00001. The last move retains
the ordinary request and reports its resolved velocity. A lower step and a
30 degree slope both catch the capsule within 0.005 units of the target.
A 60 degree slope or unavailable supplemental sweep leaves it airborne.
The fixture starts grounded, so a successful descent produces no landing
event. The core fixture checks recovery, a wall hit, tilted up, invalid
normals and a consumed pending move.

These cases exercise fixed physics. Measure rendered eye movement separately
from the capsule and controller velocity.

## Streamed collision

```sh
cargo test --locked -p blockloom-voxel --lib -- coverage:: collision_safety_tests::
cargo test --locked -p blockloom-runtime --lib -- plugins::voxel_tests:: collider_receipts_require
```

The headless native dock spans x = -26 through 15. The player stands at
x = -0.5, so the swept capsule also needs the adjacent positive section.
Edits at -24, -7, 6 and 0 away from the feet cover another tile, the same
tile, the next section and its edge. Both standing and walking keep support.
The tests use the installed Rapier shape and a fixed-step readback. They
exercise a multi-material group, removal of its last solid, scene reset,
out-of-order replies and page eviction.

A separate case removes the cell underfoot at 30, 60 and 120 Hz, starting
from the same supported pose. Both still and moving controllers lose support
on the first tick with confirmed removal. At 120 Hz the stationary request
is 0.00068125 units, below the default 0.001 minimum move. The motor keeps
its gravity velocity and descends the following tick. This test deliberately
isolates support loss from the height at which an earlier free fall settled.
In a separate 120 Hz drop from y = 3 the controller came to rest at y = 2.02581,
about 0.046 higher than the 60 Hz case.
