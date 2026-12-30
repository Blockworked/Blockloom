# Reference land

Goes from pictures to a game. `setup.py` makes a project with the mini
survival blocks and first-person player, draws three reference pictures and
asks the editor's own two commands the way the **World from a reference**
panel does:

1. **valley** is a height picture with a colored map of the same place. One
   corner of the map has a color its legend doesn't name.
2. **village** is the project's own world with nine cabins built in it by
   hand.
3. **skyline** is a drawing of far peaks.

Then it matches them.

| Graph | Made from |
| --- | --- |
| `assets/worlds/valley.blockgen` | One of the six stock kinds, turned toward the valley, with the village's cabins. A route, a dry flat spot, the ground of a kept camp and a hand-drawn road to its door are required on nine seeds. |
| `assets/worlds/meadow.blockgen` | The sample's own `survival.blockgen` with its numbers turned toward the valley. Its names, trees and wheat stay. |
| `assets/worlds/peaks.blockgen` | The drawing alone. |

```bash
just voxel-plugin                      # seal the plugin into target/plugins
python3 plugins/voxel/samples/reference-land/setup.py ~/Blockloom/projects
```

The project opens on the valley. Pick another file under the world's graph
to walk the others, change the seed for new land of the same kind, or open
**World generation** to edit a graph as nodes.

`--check` goes on to save, close and reopen the project, repeat the first
match from its record, play the valley, build the game for this machine and
look through the build for anything from `references`. It needs a display,
and Xvfb with a software Vulkan driver will do.
