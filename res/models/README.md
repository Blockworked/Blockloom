# Sample models

`human.glb` is "Animated Human" by Quaternius, released under CC0 1.0
(https://creativecommons.org/publicdomain/zero/1.0/), from
https://opengameart.org/content/animated-human-low-poly. It was converted
from the pack's `.blend` by `scripts/convert-human.py`: scaled to 1.8 m,
feet at -0.9, facing +Z (glTF's front), with the light clothed skin, and only the Idle,
Walk, Run, Jump, Punch and Death clips kept.

`human.loom.gz` is a web copy of that same model with the texture, geometry
and six sampled clips in Loom’s mesh format. Regenerate it and the web
renderer’s legacy skin and head weights together by running `node scripts/bake-loom-human.mjs`
from the sibling `blockworked.com/apps/loom` checkout. Rebuild the renderer
and desktop editor afterward. The exporter checks the project's GLB against
the bundled bytes before substituting this asset.
