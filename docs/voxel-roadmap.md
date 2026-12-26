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
