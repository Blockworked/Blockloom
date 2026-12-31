# Creatures

Design made-up animals and plants that grow part by part, get around on real
physics, lose limbs and grow them back, and have young that differ a little
from their parents. They live in the project's [living world](living-world.md),
so they go on while nobody looks and are there after a save.

They are game creatures. Nothing here says how real animals or plants work.

A game that has none runs none of this. Nothing in it needs the internet or an
AI, in the editor or in a built game.

Bodies need a 3D scene. In 2D a family still lives in the living world, unseen.

## Make one

Open the **Creatures** panel and pick a body under **New family**:

| Body | What it is like |
| --- | --- |
| Crawler | Low, with more and more segments, each on two legs |
| Strider | High on long jointed legs, with a neck. It needs two parents |
| Reed | Three stubby feet under a stalk that only grows in the light |

That adds the family, a few to begin with, what they eat, and rules to live by.
All of it is ordinary: the recipe is in this panel, and the rest is in **Living
world**, where you can change any of it.

Press Play. They stand around the center of their region and begin to grow.

New project > **Terrarium** has all three in a glass box that is bright on one
side and dark on the other.

## The recipe

- **Parts** are solids in millimetres. Each says what it is for (a trunk, limb,
  foot, eye, mouth, leaf or mark), what it takes to grow, what it is worth, how
  much it can take and how often it grows back.
- **What grows on it** puts parts on parts: how many, where, turned how, one on
  each side, or each on the one before like a tail. **Only while** is a formula,
  such as `field.light >= 20`, that is looked at when it would grow. That is how
  the same family comes out differently in two places.
- **Genes** are numbers that are inherited. Type a gene's id where a number goes
  and every member has its own. A gene never leaves its **Least** and **Most**,
  and **Never changes** locks it.
- **Moods** are what it does: rest, wander, go to something, get away from it,
  gather or go home, and what makes it change its mind. **Signals its region**
  tells the living world, whose rules decide what comes of it. The starters signal
  `feed` when they get to an actor called Feeder.

`speed` under **Gives** is how fast it walks, in millimetres a second, added up
over the parts it has. One that loses its feet slows down.

**Looks like** dresses a part in the look of any actor of the scene. Physics
keeps the plain solid.

### Looks from a creature kit

A family can name one edition of a creature kit, and its parts can wear slots of
it. Copy a reference in the kit's editor and paste it into **Wears the kit** on
the family, or into **Or wears the kit's** on a part, which fills in the slot and
the function too.

The edition is part of the recipe. Whoever was born with it keeps it, also when
the kit is painted anew, and their young do too. Give the family the new edition
for newcomers, and use the **remodel** step to bring somebody over.

A look never changes how big a part is, what bumps into it or what it weighs. The
kit is told the size and either has something that fits or doesn't. Where it
doesn't, that part shows its plain solid and the game goes on. The check says so
beforehand, and **While playing** says why. An edition whose files are gone is
never replaced by a newer one.

A look fits one size, give or take a millimetre. Where a gene changes how long a
leg is, a child may come out between the sizes you made. That leg is plain and says
so. Lock the gene, make its steps the sizes you have, or set how far the look may
stretch under **Fit** in the kit's editor.

## Edits and who is alive

Everybody keeps the recipe they were born under. An edit is a new version for
newcomers from now on. A child is born under its first parent's recipe, so a
line goes on as it was. A rule can bring somebody over with the **remodel** step.

## Other bodies from the same recipe

**Variants** shows bodies the recipe can make. Set limits, such as at least 8
feet or at most 60 to grow, and tick the genes to leave alone. When nothing
keeps to the limits you are told what most of them fail on.

For each one you can:

- change its genes by hand
- **Try it**: stand it on real physics, have it walk, take a part off and see it
  grow back
- put it in the scene as ordinary actors, to keep as a prefab
- take it, for its family or as a new one
- turn it down, and it isn't shown again

A check says pass, fail or not known. Whether a body holds up on real physics is
not known until you try it.

## A body before it counts

Under **Being born and growing** pick **Waits until physics holds the body** when a
creature mustn't exist without one. The body is built first and looked at after
physics has run: every part, joint and muscle has to be there and in its place.
Only then is anything paid and somebody born. If a rock is in the way nobody is
born, nothing is paid, and the panel says why. That only happens near a player.

With **Happens anywhere** the living world decides, and the body is shown when
somebody is near.

## Rules

These steps are for creatures. They go with every other step of a rule, and all
of a rule happens or none of it.

| Step | What it does |
| --- | --- |
| `hatch` | A new one, straight from the recipe |
| `breed` | Young of one or two, paid for by the parents |
| `grow` | The next parts it can pay for and has room for |
| `mend` | Heals, and grows back what was lost |
| `hurt` | Hurts a part. One that gives way falls off with all that hangs on it |
| `salvage` | Takes up what fell off, whole and once |
| `remodel` | Goes over to the newest recipe |

Formulas can read `field.grown`, `field.parts`, `field.lost`,
`field.generation`, `field.limbs` (and `trunks`, `feet`, `eyes`, `mouths`,
`leaves`, `marks`), `field.gene_…` and `field.trait_…` of `them`.

## Blocks

Under World, Living world:

- **hurt (creature)'s (part) by (amount)**. Give it the actor that was hit and it
  is that very part.
- **nearest (kind) within (distance) of (actor)**
- **(name) of the part (actor) is**

The other living world blocks work on creatures too. Name somebody by id, or by the
actor **nearest** answers with.

## Multiplayer

The host's living world is the only one that decides. Guests see the bodies and
ask through the host's blocks. Arenas have no living world.

## Limits

A family's recipe has up to 32 kinds of part and 48 genes, and a body up to 96
parts. Every part that hangs is a body of its own with a joint, so a dozen
creatures of 20 parts near one player is a lot of physics. Set **Most at once**
to what your game can carry. At most 600 parts are on screen at once, and whoever
doesn't fit lives on without a body.
