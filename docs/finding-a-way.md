# Characters that find their way over anything

Add a **Pathfinder** to a character with a Character controller and it plans over
the floors that are really there: stairs, bridges, caves, several storeys, blocks
you have dug or built. It keeps its own width clear of walls and looks again when
the ground changes. Without one, routes run on the scene's flat map, as
[characters.md](characters.md) describes. 3D worlds only.

Nothing else changes. `approach`, `navigate to` and a Brain's steps send it on its way,
and `have I arrived at` is still how you know.

Three samples show it: **Lift tower**, **Shifting ground** and **Ferry crossing**.

## What it tells you

`how the way of ... stands` is one of

- **planning**, **walking**, **crossing** or **arrived**
- **waiting**, **boarding**, **riding** or **leaving**, for a deck
- **no way**: it has seen every way out and none leads there
- **unknown**: there may be one over ground that isn't loaded, or past something on the move
- **too far**: it gave up looking
- **off ground** or **no body**: it can't walk as it is

`number of the latest arrival of ...` changes each time it gets somewhere. Keep it in
a variable to do something once for each.

## Jumps, ladders and long drops

Put a **Crossing** where one starts and name the actor at the far end. It goes
one way unless you turn on Both ways.

- **Drop** walks off the ledge, **Jump** jumps and **Teleport** is there at once.
- **Action** is yours. The Crossing gets your message and
  `who is on the crossing ...` says who. Move them, play the climb, then
  `say ... is across its crossing`.

Needs keeps it for some: a ladder that needs `climb` is only for Pathfinders whose
Can do says so. Short ledges need none, since a Pathfinder steps down as far as
Drops down allows.

## Lifts, ferries and moving floors

Put a **Moving deck** on the floor that moves, and a **Deck stop** on the still floor
beside each place it comes to rest. Characters wait at a stop in the order they
came, get on when the deck is there and has a place free, and get off at theirs.

The deck itself is yours to move:

```
forever
  if does anyone want the deck at Stop 1? then
    glide 2.5 secs to (Stop 1's place)
    wait 0.7 seconds
    wait until not (is anyone getting on or off at myself?)
```

Holding still until nobody is getting on or off is what keeps feet out of the
gap. The deck needs a kinematic Rigidbody, and riders a Character motor so that they
are carried along.

A structure that VOXEL has set moving works as a deck too. Give the stop its full
name, `plugin:com.blockworked.voxel/assembly/1`.

A character waits as long as its Patience, then looks for another way without
giving up its place.
