# Curved ground

Ground that is itself curved: a saddle, where there is more room the farther
out you go, or a ball. Going straight, standing apart, looking and carrying
all follow the ground, so a needle carried round a loop comes home pointing
somewhere else. Study 527 is where the decisions come from. How to make one is
in [Curved worlds](../curved-worlds.md). Scenes whose whole space curves, up and
down too, are in [Curved space](curved-space.md).

It is a setting of one 3D scene, `World.geometry`. A scene where it is Off runs
none of this, and a project without it saves and packs as it always did.

## What is curved

Only the ground. A place is a point of the ground and an ordinary height, so
up is up everywhere, gravity pulls straight down and a wall is as tall at the
top of a ball as anywhere. In the study's terms it is S² or H² times a line,
not S³ or H³.

- A place is saved as the x and z that its author typed. They are its **true
  distance and direction from the middle of the scene**, so the map reads like
  any other scene.
- North at a place is north at the middle, brought there along the straight
  way from the middle. Every turn is measured against that.
- Going straight from one place to another turns whatever is carried along by
  the curvature times the area between that way and the middle. That is the
  whole of `Space::turn`. Nobody adds a loop up.

## The kernel

`blockloom-curved` has no Bevy, no Blockloom types and no I/O.

- `space.rs`: points, straight ways, distances, turns. Points far apart and
  very near are both worked out without losing digits. Where two points are
  opposite each other on a ball every way is as short, and `Log::way` says
  `Every` instead of choosing.
- `solid.rs`: upright solids. An outline is a round patch or a strip: a
  straight line with a width, whose long sides keep their distance from it.
  Gaps are exact for a point against either, and a line of sight meets them at
  exact roots, once for each time it passes.
- `body.rs`: walking. A step is cut so that no part of it can pass through
  something, whatever its length. Then it slides, climbs a step or stays on a
  slope of stairs.
- `draw.rs`: the **paper** an eye sees. Every point goes where its bearing and
  distance from the eye say. Lines of sight are straight on it, so an ordinary
  perspective camera draws exactly what the rays meet.

`tests/oracles.rs` holds it to answers worked out another way: closed forms,
coordinates in the space around the ground, and the study's own probes.

## In a project

`blockloom-core/src/curved/`:

- `ground.rs`: `Ground`, the scene standing on its space. It is the
  `ControllerService` and the `QueryService` of a curved scene and answers
  sight, laying down and touching too. So walking, queries, the camera's boom,
  picking and needles ask one thing about one list of solids with the ids the
  physics plan gave them.
- `needle.rs`: things on a free pivot. Each step adds what that step's way
  turned. Nothing knows what a loop is.
- `route.rs`: what a walk will do, before anyone walks it.
- `check.rs`: what a curved scene can't hold. It knows the components that mean
  the same here and **refuses every other one by name**, so what is added to
  the engine later is refused until somebody makes it work.

The same check runs in Problems, before Play, before a build and when a pack
is read. Nothing falls back to flat ground.

## In a game

`blockloom-runtime/src/curved.rs` keeps the ground told where actors are and
puts them where it says. Rapier holds no collider of a curved scene. The motor
and the controller are the stock ones: `curved::apply_motion` takes the place
of the step that writes their result, and turns the body, its view and its
speed by what the way turned.

`PlayerCamera` works out its boom as on flat ground, then lays it along the
ground from the actor to the pivot and on to the eye. What it sweeps is that
same way. Walking by the camera goes by the actor's own axes.

`curved/draw.rs` bends the picture. Boxes and planes are cut into pieces as
short as the curvature needs, and each frame every corner goes where the paper
has it. Models, capsules and balls keep their shape and are placed, turned and
stretched by what the paper does at their middle. An actor's `Transform` is
never bent, only its `GlobalTransform` between propagation and the next frame.

On a ball with a long enough `sight`, everything is drawn twice: as it is, and
from behind, past the far side. Both are the same actor, and a ray that meets
either answers with its id and which sight of it that was (`Look::pass`).

A save keeps every walker and needle, with the ground it was written on. On
another ground it is left alone. Turn `remembers` off to start each run from
the scene.

## Editing one

While the scene isn't playing, the eye is over the middle of it. Seen from
there the paper is the map, so moving, snapping, the grid and undo are the
ordinary ones. What is far out looks narrower on a saddle and wider on a ball
than it is, which is how any flat map of them looks. `curved/map.rs` picks by
what is drawn. A selected needle shows the straight way ahead of it.

`measure-walk` is the forecast as a command, for the shell and MCP.

## Not here

Refused with what to do instead: bodies that tumble, parents, joints, water,
terrain, corridors, machines, characters with a mind, portals and cloth in the
same game, tilted solids, colliders other than boxes and upright capsules,
LAN play, ray tracing, VR, web and Android.

Blocks that only know flat ground (glides across it, impulses, `navigate to`,
new actors, effects drawn in the world) say so once and do nothing.

Also so, and not hidden:

- Light from the sun falls straight down. A slanted one tints the sides of
  boxes and casts no slanted shadow.
- A carried needle is in nobody's way. It is a solid again when it lies.
- At the one point opposite the eye on a ball the picture has no one answer,
  and pieces right across it are left out.
- There is one size of curvature everywhere, and no seams where ground is glued
  to itself.
