# Living world

A game can have a world that goes on by itself: villages that grow food and
trade, people with names who travel and remember, herds that spread and
starve. It goes on when the player is in another scene, when nobody is near,
and, if you want, while the game is closed. It is off until you turn it on,
and it doesn't decide what your game is about. Try **Two villages**,
**Wild meadows** or **Thaw valley** in the New project list. In
[Sluice yard](sluice-yard.md) you move water between two vessels,
soak and heat a clay bank and lift a parcel.

## The Living world panel

Open **Living world** from the bottom tab strip or the command palette.

**Set up** is what the world is made of. Add things with the **+** beside each
heading, and pick one to change it. A red dot is something that stops the
world from running, a yellow one only looks odd. A change that would stop the
world stays in the panel, with what to fix at the top, until it is right.
**Drop changes** goes back to what the project has. Undo works as anywhere.

**While playing** is the running world: the time, what each region holds, who
is where, what is on the road, and everything that wants to happen and can't,
with the reason. Pick a region or a person to see what is due there and what
happened, each line with the rule behind it. **Start over** begins a new world.
The old one is put aside next to the save once the new one is saved, and the
last three stay there.

## Finite materials

Choose **Set up > Finite materials** to add storage cells, connect them
and move actors with the results. With a field attached, **Apply** saves
the entire living draft as one edit. See the
[editor walkthrough](../blockloom-gpui/README.md#finite-materials) for
the two-vessel example and its 60-tick preview.

In Play, use the usual **set field** block on a region to open a valve or
run a heater. Give each control a whole number. A change on one tick first
affects the next tick. Read `water` from `@bank` with the Living world
field reporter to find out how much is in the pores. Use `wet`, `hot` or
`failed` to check the bank's condition. The `@` selects a cell by its
exact id. You can read a cell this way. To change it, use its controls.

Look under **While playing > Everything** for the latest accepted tick,
the water and heat totals, and how much work is waiting. Each save slot
keeps the material field with the world. Changing the storage recipe or
clock requires a fresh world. To keep the old one, restore the previous
settings or switch save slots.

To move water onto a real body, see
[Material Lock](../plugins/voxel/samples/material-lock/README.md).
It uses one [carried store](architecture/materials.md#carried-water)
and one shared save. Set up the tank before opening its valve. If the
field reports `waiting` on that cell, check that a matching assembly
is installed. Pressing Stop does not save the simulation. Use the Living
save block and wait until `saving` is zero with no `save_error`.

## What a world is made of

| Part | What it is |
| --- | --- |
| Region | A place. It holds stock and fields, and has a center in a scene |
| Resource | Anything counted in whole numbers: grain, deer, credits |
| Kind | A sort of person or thing, and the actor it appears as |
| Person | Somebody with a name, a home, belongings, relations and memories |
| Route | A way between two regions that takes some ticks |
| Crowd | Actors that stand for a count, with no names |
| Rule | What makes things happen |

Ids are lower case with `_`, like `river_road`. Time is counted in **ticks**.
**Clock and limits** says how long one is and how many make a day.

## Rules

A rule runs in every region, or in the ones you list by id or `#tag`. It has a
trigger, may have a condition, and has steps. **All of its steps happen or
none do.** A step that can't happen undoes the others, and the panel says why.

| Runs on | When |
| --- | --- |
| Every so often | Every so many ticks |
| A signal | A step or a block sent a signal by that name |
| An arrival | Somebody or something came in by a route |
| A stock crossing a line | The moment it gets there, not all the while |
| Chance | So many times in a million ticks, on average |

**Once for each** a kind runs it for every one of that kind who is here, and
calls that one `them`. On a signal or an arrival, `them` is who it is about.

Everything due in one tick runs in the order of **In a tick**: weather first,
then making, using, leaving, arriving, interruptions, finishing and telling.

A rule set off by a signal, an arrival or a stock gets one go. Set **Try again
after** if it should keep trying, like a trader waiting for a road to open.

Creatures have steps of their own (hatch, breed, grow, mend, hurt, salvage and
remodel). See [Creatures](creatures.md#rules).

### On the road

**Send** and **Travel** set out by the shortest open route. **Hold on the road**
stops somebody where they are, for some ticks or, left empty, until **Let go
on**.
They keep what they carry and what was left of the way. A robber, a flat tire
or a chat with the player is one of these.

### Formulas

Amounts, conditions and values are formulas over whole numbers.

| Write | For |
| --- | --- |
| `stock.grain`, `free.grain` | How much is here, and how much more fits |
| `count.farmer` | How many live here |
| `field.sky == "clear"` | A field, as a number or words |
| `relation.friend@odo` | How `them` feels about somebody |
| `known.price` | What `them` last heard, which can be out of date |
| `open.river_road` | Whether a route is open |
| `tick`, `day`, `hour` | The world's time |
| `amount` | What the signal or shipment brought |
| `short` | What the last step couldn't get |
| `min(a, b)`, `max(a, b)` | |
| `chance(1, 20)`, `roll(6)` | Dice, the same after a reload |
| `successes(stock.deer, 1, 50)` | How many out of so many |

Add `@river`, `@ada` or `@them` to look elsewhere: `stock.grain@river`.
Join conditions with `and`, `or` and `not`.

## Near and far

A region's people get actors when a player comes within its **Radius**, and
lose them when everybody has left. Zero keeps them all the while its scene is
open. The actor is a clone of the kind's actor, so it can have blocks,
scripts, animations and a body of its own. It only stands in for the person:
deleting it doesn't hurt anybody, and the world never waits for it. Make an
actor for each kind and hide it. Clones are shown.

A block on that actor can ask who it is with **who (me) is** and look things
up with **(name) of (me)**.

Actors come a few at a time, the nearest first, up to **Most people on
screen**.

## Blocks

They are in **World**, under Living world. The ones that read work
everywhere. The ones that ask for something, like **change (grain) of
(ashford) by (10)**, are answered a moment later: **the living world's
answer** is empty when it went through and says why when it didn't. A rule's
**Tell the game** step is a broadcast, for **when I receive**.

## Saving and time away

A world is kept beside the save it belongs to, one for each save slot.
**All the time** writes it down as it goes, so a crash loses seconds.
**When the game saves** ties it to the save, so loading an older save brings
back the older world.

**Time away counts** lets the time the game was closed go by, up to a limit.
So does a computer that slept with the game open. It catches up a bit each
frame after you open the game, the panel shows how far behind it still is, and
people appear once it is done.

## Big worlds

A world does a little work each frame, set by **Work per step**. Too much
happening at once makes it fall behind for a moment, which the panel shows.
Past **Clock waits when behind by**, time in the world slows down until it has
caught up, and nothing is skipped. If that happens a lot, let rules run less
often, or turn on **Leave out of history** for simple ones, so they can be
worked out in one go. **History per person** is most of what a world with thousands of
people weighs.

Changing the rules doesn't rewrite what happened. A saved world takes new
rules up from where it is, or goes on with its own if you choose that.

## Multiplayer

The host's world is everybody's. Guests see its people as actors, bring
regions near by being there, and are sent nothing else of it. A dedicated
server runs it with nobody on.

Loom's hosted web copy doesn't run a living world yet, and publishing there
says so. A web build does, and keeps its saves in the browser. Open in two
tabs, the last one opened has the world, and the other stops saving and says
so in the browser's console. A browser that crashes can lose the last moments,
because it puts its storage on disk when it likes.
