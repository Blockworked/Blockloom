# Characters that see, remember, work and queue

What a character knows and does without scripts of its own: a **Brain** for
senses and steering, **approach** blocks for getting somewhere and knowing it,
**Job spots** for sharing work, and **Narrow passages** for doorways.
[characters.md](architecture/characters.md) has how it works inside.

## Search where you last saw them

A Brain sees its target when it is within Sight, inside the View angle and
nothing solid stands between. While its tree has a Sees target or a Go to last
seen step, it remembers where that was for Remember for seconds. A guard that chases,
then searches, then gives up:

```
Selector
  Sequence
    Sees target
    Navigate
  Go to last seen
  Idle
```

Go to last seen walks to the remembered place and works until the memory runs
out. It is the place it was seen, never where the target went since. Navigate
on its own always knows where the target is, so keep it behind Sees target.

`does the Brain of ... see its target?`, `... of the last sighting by ...` and
`make ... forget its last sighting` read and clear the same memory.

Under Go for, **Nearest one in sight** picks among everyone the target name fits:
actors of that name, clones included, and actors with a custom component of
that name. Give each sheep a component called `Sheep` and a wolf's target can
be `Sheep`. With more than 256 of them in view, or 24 hidden ones nearer than
the first visible, it goes for nobody that tick and says so in the inspector.

## Go somewhere and know you got there

```
approach Loom at speed 4 until within 1, for up to 10 seconds
if have I arrived at Loom? then
  ...
```

The strand waits until the walk is over. `how my approach went` is then one of

- **arrived**: physics left it within reach, on the same floor, by a step of
  its own.
- **no route**: nowhere it can walk to is near enough. It says so at once.
- **timed out**, **target gone** or **stopped**.

A closed door on the way is not "no route": it pushes at the door and times
out. Reach is measured in a straight line, so keep it smaller than a wall is
thick where the other side of a wall would count too.

An approach moves the actor in place of its Brain. To let the Brain interrupt
it, put a **Go on with approach** step in the tree where the errand ranks,
say below the chase.

## One worker at a time

Put a **Job spot** on the loom, the seat or the guard post and name its job.
Then each worker runs:

```
forever
  ask for a weaving job with priority 0, waiting up to 30 seconds
  if job spot of myself is not empty then
    set claim to my job claim
    approach (job spot of myself) ...
    if have I arrived at (job spot of myself)? then
      wait 3 seconds
      finish my job under claim (claim)
      if did my last finish count? then ... pay out ...
    else
      make myself let go of its job
```

Free spots with the same job go to the nearest worker. When several ask, the
highest priority goes first and then whoever asked first; nobody is pushed off
a spot. A claim is good for one turn, so a worker that lost its spot can't
finish it late, and nothing pays twice. The spot itself can count finished work
with Message when finished. A worker or spot that leaves the world lets go.

## Doorways

A doorway one body wide jams for good when two meet in it, or when a few reach
it at once. Put a **Narrow passage** on an actor in the middle of the opening,
turned so its X runs across it. One character goes through at a time, whoever
came first, and the rest stand beside it on their own side. Kept clear is how
far the way through runs, both sides together: leave a body or two of room at
each end. Time spent waiting counts towards an approach's seconds. Wide doors
don't need one.

## Floors and walls

For stairs, storeys, lifts or ground that changes, add a Pathfinder:
[finding-a-way.md](finding-a-way.md). Everyone else walks as follows.

Routes run on the biggest static Plane in 3D. In 2D they run on the biggest
static rectangle most other solids stand on, which can be a trigger so nobody
bumps into it, or on open space around every wall when there is none. Routes keep
the scene's walker radius off walls. The editor has no field for it: set
`agent_radius` with `set-navigation` in the shell or MCP, to about half the
width of what walks. 0.4 suits a person in metres, and a 2D game wants pixels.

A character with a Character controller walks through it, so walls, slopes and
closed doors stop it, and a Character motor moves it at its own acceleration
and no faster than its own walk speed.

## See what they are up to

While a game plays in the editor, select a character, a Job spot or a Narrow
passage and the inspector shows a While playing card: its target and whether it
is in sight, where it last saw it, how its approach went, what job it has or waits
for and who has it, and whose turn it is.
