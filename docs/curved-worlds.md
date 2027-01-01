# Curved worlds

A scene can stand on curved ground. Walk round a loop with a compass needle
and it comes back turned, by how much depends on the way you took, and no
block had to say so.

## Start one

New project, **Long Orchard**. Carry the beam, and lay it down as a bridge.

Or in any 3D scene: World settings, **Geometry**.

| Setting | What it does |
| --- | --- |
| Curve | Off is an ordinary scene. Flat uses the same rules on flat ground, to compare with. Spherical is a ball. Hyperbolic is a saddle. |
| Radius | How curved it is. Smaller is more. |
| Edge | How far from the middle anyone can go. |
| Sight | How far you see. On a ball, past half way round you see things from behind. |
| Remembers | The save keeps where everyone is, and where every needle points. |

Problems lists what the scene holds that curved ground can't, and what to do
about it. Play and Build wait until it is empty of errors.

## Place things

The scene view is a map. Every place is at its true distance and direction
from the middle. Things far out look narrower there than they are on a saddle
and wider on a ball. In Play they have their own size.

A Plane is a round floor as wide as its longer side. Use boxes for walls and
steps, and turn them about Y only.

## Needles

Add a **Needle** to anything with one box collider. Someone with a
CharacterController picks it up and lays it down:

- `pick up the needle in reach`, `lay down the needle I carry`
- `bearing of needle`, `turn of needle`, `metres needle was carried`
- `how far needle points off` another actor
- `ground distance to` and `bearing to` another actor
- `put walkers and needles back`

`distance to` is the true distance over the ground.

The angle a loop gives is the area it goes round, divided by the radius
squared. On a saddle a loop to the left turns things right. On a ball it turns
them left. The other way round gives the opposite.

Work a walk out before you build it:

```sh
blockloom-shell measure-walk '["Mound", "Well", "Gate", "Mound"]'
```

## The Long Orchard

Four scenes of one garden. N goes to the next.

1. **Long Orchard**: a saddle. Two walks are written down and give the red and
   the blue ledge. The gold one is yours to find.
2. **Flat Orchard**: the same map, flat. Nothing turns the beam.
3. **Round Orchard**: a small ball. The same walks turn it the other way, and
   you see the far side of the clearing if you look past the edge.
4. **Typed Orchard**: an ordinary scene where the turn of each way between two
   landmarks is typed into blocks. It gives the same answers on the walks it
   knows.

WASD walk, Shift run, E take or lay the beam, 1 to 4 guess a ledge, H measure,
R start over.
