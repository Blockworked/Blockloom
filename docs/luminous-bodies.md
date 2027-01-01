# Luminous bodies

Things that glow on a turning ball: a cooling impact on a moon, a fissure on a
volcanic world, a patch of anything you paint. You see them from where you
stand, they light the places you mark, and they fade as they turn away, cool
or go behind something.

The **Scar light** template shows one impact over a workshop.
`scripts/ember_world.py` makes a whole volcanic world from an empty project,
with nothing but the editor's own commands.

## Making one

1. Add a **Sphere** and put it where the world should stand. It is a real ball
   in the scene, so a radius of 63 m at 900 m looks 8 degrees wide.
2. Open **Glows** in the bottom dock, pick the ball and press **Add an
   impact**, **Add a fissure** or **Add a patch**.
3. Press **Paint** and draw on the ball in the scene. **Erase** takes light
   away, and **Move points** drags what is there. Every stroke is one undo.
4. Add **Lit by luminous bodies** to an actor in the middle of every place the
   light should reach, and set its radius to cover that place.

A body turns about its own up axis, so tilt the actor to tilt the axis. Set
**One turn takes** to 0 when blocks or physics move it.

## Trying it without playing

The Glows panel has a time of its own. Drag it and the body turns, heats and
cools in the scene, with the light it throws on every place. **All at their
hottest** shows everything at once again. **Look from** takes the view to
orbit or to any place that is lit, so the same second can be seen from each.
None of this is saved or undone, for it changes nothing in the project.

## What a glow has

| Setting | What it does |
| --- | --- |
| Starts at | Seconds on the clock. Below 0 it began before the game did. |
| Only when a block starts it | It waits for `start ... on ...`. |
| Hottest after | How long it takes to come up. |
| Half as bright after | Seconds until half of it is left. 0 never cools. |
| Draw the cooling by hand | A curve of points to drag, in place of the half-life. |
| Brightness, Color | What it gives off at its hottest, in nits, and its hue. |
| Ragged edge | Breaks the outline up. The light follows the same outline. |
| Dimmer edge | How much dimmer the edge is than the middle. |
| Mark it leaves | A crater, a crack or a burn, with a depth and a stain. It stays when the glow is gone. |
| Artistic light boost | Times the light it casts on places. 1 is what the glow really gives. Anything else is for looks. |

A body holds up to 8 glows, and each of them up to 64 strokes. They start,
cool and light places independently of each other.

## The clock

Every luminous body goes by one clock in seconds. It stops when the game is
paused and goes on from the save. Turning, cooling, the light and the blocks
all read it, so they can't drift apart. Blocks can move it: `set glow clock
to` the present reading plus one turn shows the same glow a turn later. What
the clock passes on the way starts once, at the time it should have.

What started, and when, is kept in the save, unless the body's **Remember
between runs** is off. Playing again goes on from there. Set the clock to 0 to
begin again.

## Blocks

All under **World**, in **Luminous bodies**. Leave the glow empty for
everything on the body.

- `glow clock`, and `set glow clock to ... s`
- `start ... on ...`, and `forget ... on ...`
- `heat of ... on ...`, in percent of its hottest
- `how much of ... on ... shows at ...`, in percent of facing it
- `light of ... on ... at ...`, in lux, and 0 under a roof
- `light of ... on ... over ...`, in lux, as if there were no roof
- `what hides ... on ... from ...`: its own body, another body, a wall,
  nothing, or that it isn't glowing

Going indoors changes the light on whoever goes in. The place outside is lit
as before.

## Eclipses

Any sphere with the **Luminous body** component hides what is behind it from
each place by itself, also one that nothing glows on. Give a moonlet the
component, set its turn to 0, and move it with blocks from `glow clock`.

## When nothing seems to happen

- **A speck in the sky.** A moon like ours is half a degree wide, and an
  impact on it is then a pixel or two. Make it bigger or nearer, or zoom with
  `set camera field of view`. The light on the ground is right either way.
- **It sees the glow but the ground stays dark.** Mark the place with **Lit by
  luminous bodies**, and look at the exposure: something that is a small part
  of the sky gives a few lux, which is a lot at night and nothing by day.
- **Light where there should be none.** Two places that overlap are each lit,
  so what stands in both is lit twice. Keep them apart, or put one wholly
  inside the other.
- **The glow isn't drawn.** The actor needs a Sphere look, and a material with
  no shader effect, box projection or detail layers.
