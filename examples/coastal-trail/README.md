# Coastal trail

A walk of about 200 metres from a windswept headland, through a sheltered
grove, to the line the sea leaves on a beach. Twenty scatter layers and four
grasses grow by [ecology rules](../../docs/ecology.md): nothing was placed by
hand but three boulders, the trail, and the two masks.

Open this folder as a project in the Studio. Press Play and walk with WASD and
the mouse, or press **T** for a guided walk at eye height.

## Things to try

In the scene view, select **Boulder: lookout** and press **Frame selected** to
stand on the land. Then select **Coast** and press **Ecology** at the foot of
its inspector.

- **Rules on** off and on: the same seed without and with its rules.
- Press **Ask why here** and click by a boulder, under a tree and on the sand.
- Move **Boulder: lookout**. The flowers and succulents in its lee go with it,
  and only the squares of land it can reach are placed again.
- Take the brush, pick the **Trail** paint layer and paint a new path. The
  plants step back from it, and thin out towards it.
- Turn the wind round with **Wind towards**, and see which side is sheltered.

## What makes it

| Part | Where |
| --- | --- |
| Models and textures, all CC0 | `assets/`, listed in [ASSETS.md](ASSETS.md) |
| The land, paint and masks | `terrain/` |
| The script that lightened the models | `tools/lighten.py` |
| The program that wrote the project | `blockloom-core/examples/coastal_trail.rs` |

The program writes the whole project again, so run it only to start over:

```sh
cargo run --locked -p blockloom-core --example coastal_trail -- examples/coastal-trail
```
