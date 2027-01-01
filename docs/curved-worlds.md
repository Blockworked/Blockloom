# Curved worlds

There are two kinds, both a setting of one 3D scene:

- **Curved space**: all of space curves, the same up and down as sideways. Fly,
  walk, build rooms over and under each other. Start here.
- **Curved ground**: only the ground curves, with ordinary height over it.

## Curved space

New project, **Drowned Observatory** or **Freight Well**. Or from nothing:

1. New project, 3D.
2. Tools, **Curved space**. Choose Hyperbolic, Spherical or Flat and a radius,
   and press **Open the scene as this space**. The player now flies.
3. In the same window, **Room**: a size, and ways through any side, above and
   below too, and a lamp inside. **Hall** joins two actors along the straight
   way between them.
4. Press Play. WASD and the mouse fly, Space and C rise and sink, Z and X roll,
   Shift goes fast.

| Setting | What it does |
| --- | --- |
| Curve | Spherical closes on itself: go straight on and you come home. Hyperbolic has more room the farther out you go. Flat plays by the same rules without a curve, to compare with. |
| Radius | How curved it is. Smaller is more. At 12 m a room is plainly bent, at 200 m hardly. |
| Edge | How far from the middle anyone can go. In hyperbolic space at most 7 times the radius. |
| Sight | How far you see. On a sphere, past half way round you see things from behind. |
| Remembers | The save keeps where everyone is, how fast, and what they hold. |

### Place things

Every actor's position is its **true distance and direction from the middle**
of the scene, whichever way, and its turn is measured against what was carried
there straight from the middle. Move and Rotate work on what you see: the
handles stand at the actor and follow the pointer. Boxes have flat faces in the
space itself, so a box looks a little swollen or pinched from some sides. That
is how a flat face looks there.

Six equal slabs don't close a cube in curved space. Let **Room** and **Hall**
work the walls out, then move, color or delete them like any box.

**Measure** in the same window takes actors in order and says how long the
straight ways between them are, and how far something carried along ends up
turned.

### Who goes there

- **SpaceMover** flies or walks. It has a size, sweeps the whole of every step,
  slides, climbs steps and rides what it stands on. Footing **Surface** walks
  round the outside of things. Steered by Script, blocks drive it.
- **SpaceProp** drifts, spins, bounces, falls if asked to, and can be picked
  up. **Keeps its direction** is what makes loops show: while it is on, turning
  on the spot never turns it, and only the way it is carried does. What you
  look right at is picked up first, then what is near that, never what is
  behind you.

Blocks, all under Curved space:

- `pick up what I look at`, `let go of what I hold`, `throw what I hold`
- `steer`, `send me`, `spin me`, `take me straight ... in ... s`
- `metres straight to`, `metres right/up/ahead on the straight way to`
- `degrees ... is turned against ...`, `degrees ... points away from ...`
- `what I hold`, `what I could pick up`, `metres ... was carried`, `my speed`,
  `am I standing on something?`, `put movers and props back`

A Rust script has the same as methods of its actor:

```rust
use blockloom::*;

fn tick(me: &Actor, _dt: f32) {
    // Drifts to the beacon by the straight way, and stops near it.
    let ahead = |side| me.space_way(side, "Beacon").unwrap_or(0.0);
    if me.space_distance("Beacon").is_some_and(|m| m > 2.0) {
        me.space_steer(ahead("right"), ahead("up"), ahead("ahead"));
    } else {
        me.space_steer(0.0, 0.0, 0.0);
    }
}

blockloom::export!(tick = tick);
```

### What a loop does

Anything carried round a flat loop comes home turned about the line through the
loop, by the area it went round divided by the radius squared. On a sphere it
turns the way you went, in hyperbolic space the other way. Loops in different
planes turn it about different lines, so which comes first matters.

### The samples

**Drowned Observatory**: one plan, three spaces. Three galleries run through
each other. Bring the instrument to the Pearl, Amber and Jade receivers, turned
as their marks are. Nothing looks at where you swam, only at how the instrument
lies. N goes to the next space: in the flat one no way turns anything.

**Freight Well**: a small sphere with weight. Take three crates up a lift,
across a shuttle and up the stairs.

## Curved ground

A scene can stand on curved ground. Walk round a loop with a compass needle
and it comes back turned, by how much depends on the way you took, and no
block had to say so.

### Start one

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

### Place things on it

The scene view is a map. Every place is at its true distance and direction
from the middle. Things far out look narrower there than they are on a saddle
and wider on a ball. In Play they have their own size.

A Plane is a round floor as wide as its longer side. Use boxes for walls and
steps, and turn them about Y only.

### Needles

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

### The Long Orchard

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
