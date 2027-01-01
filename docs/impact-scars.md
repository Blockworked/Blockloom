# Impact scars

A hot crater on a moon that turns. You see it from where you stand, it lights
the places you mark, and both fade as it turns away or cools. The **Scar
light** template shows all of it.

## Making one

1. Add a **Sphere** and put it where the moon should stand. It is a real ball
   in the scene, so a radius of 63 m at 900 m looks 8 degrees wide.
2. Give it an **Impact scar**. Its own up axis is the one it turns about, so
   tilt the actor to tilt the axis.
3. Add **Lit by scars** to an actor in the middle of every place the light
   should reach, and set its radius to cover that place.

Press Play. In the editor the scar is always drawn fresh, where it hits.

| Setting | What it does |
| --- | --- |
| Turn takes | Seconds for one turn. Below 0 turns the other way, 0 stands still. |
| Turned at the start | How far round it is when the clock reads 0. |
| Latitude, Longitude | Where the scar lies. Longitude 0 is the actor's front (-Z), and east is the way it turns. |
| Reach | From the middle of the scar to its edge, in degrees of the ball. |
| Hits at | When it hits, on the clock. Below 0 it hit before the game began. |
| Brightness, Color | What the fresh scar gives off, in nits, and its hue. |
| Half as bright after | Seconds until half the glow is left. 0 never cools. |
| Dimmer edge | How much dimmer the edge is than the middle. |
| Crater depth | How deep the crater looks under any light, hot or cold. |
| Artistic light boost | Times the light it casts on places. 1 is what the glow really gives. Anything else is for looks. |
| Remember between runs | Keeps the clock in the save. |

## The clock

Every scar goes by one clock in seconds. It stops when the game is paused and
goes on from the save. Turning, cooling, the light and the blocks all read it,
so they can't drift apart. Blocks can move it: `set impact clock to` the
present reading plus one turn shows the same scar a turn later.

## Blocks

All under **World**, in **Impact scars**:

- `impact clock`, and `set impact clock to ... s`
- `heat of the scar on ...`, in percent of when it was fresh
- `how much of the scar on ... shows at ...`, in percent of facing it
- `light of the scar on ... at ...`, in lux

## When nothing seems to happen

- **A speck in the sky.** A moon like ours is half a degree wide, and its scar
  is then a pixel or two. Make the moon bigger or nearer, or zoom with `set
  camera field of view`. The light on the ground is right either way.
- **It sees the scar but the ground stays dark.** Mark the place with **Lit by
  scars**, and look at the exposure: a scar that is a small part of the sky
  gives a few lux, which is a lot at night and nothing by day.
- **Light where there should be none.** Two places that overlap are each lit,
  so what stands in both is lit twice. Keep them apart.
- **The scar isn't drawn.** The actor needs a Sphere look, and a material with
  no shader effect, box projection or detail layers.
