# Wearing a kit look

A body made by another system asks the kit for one picture per part. The kit answers
with an ordinary `Visual::Model`. It never makes a collider, a joint or a body, and it
never learns who is asking.

The other system here is [living creatures](creatures.md). It decides who lives, how big
each part is and what bumps into what. `blockloom-core/src/creature/wardrobe.rs` asks for
it, and is the only place where the two meet.

## Asking

`blockloom-core/src/creature_kit/appearance` has three doors:

| Call | For | Owner needed |
| --- | --- | --- |
| `Closet::fit(&KitRef, &Fit)` | A running game. Opens and checks each edition once | No |
| `Edition::fit(&Fit)` | The same question to one open edition | No |
| `Edition::prepare`, then `Prepared::take` | An answer that is used in a later step | Yes |

`Fit` holds the slot, its function, the body's word for the part, `reflected` and the size
in millimetres. The same question always has the same answer, so a birth on trial keeps
what it was given.

A part on trial has no owner. `prepare` refuses it, as it did before, and now refuses part
number 0 as well. `take` compares everything again: individual, body revision, part number,
path, size, side and look. An answer for a leg that fell never reaches the one that grew.

Nothing is read before the first question about an edition. Then all its files are read
and hashed. That is kept for the process, by project folder and edition, and counts for as
long as none of the files change on disk. So a check in the editor costs a look at their
dates. A `Closet` keeps its answers for good, missing ones too: a game that runs never
changes, and a file that was put back is worn from the next Play.

## What fits

**Size.** Within 1 mm of the baked size on each axis, and nothing else. An author can set
limits for one slot under Fit, in percent of the baked size for each axis, from 50 to 200.
Then the same model is drawn at the size asked for, markings too. The look is refused
outside those limits and the body shows its plain solid.

**Sides.** `reflected` means an odd number of right sides from the part up to the root. It is
not the part's own side: a foot under a right leg has none. A slot with a right side has a
second model, the exact mirror image across its own X axis. A slot without one is refused
there.

**Role.**

| Part | Functions |
| --- | --- |
| trunk | Body |
| limb | Limb, Wing |
| foot | Support, Contact |
| eye | Eye |
| mouth | Contact, Hinge |
| leaf | Wing, Body, Signal |
| mark | Body, Signal |

Every refusal is one sentence with its fix.

## Slots

One look can hold up to 32 separate parts. In Studio start a **Single part** and add the
others under **Fit**. The first slot is `part/1`. Later ones look like `part/2-5f0c91ab`. The
tail is random, so two copies of a project that are edited apart never give one key to two
things. A name can change. A key and its function can't, and review compares them with every
look the project still holds.

Review lists what a body dressed by the look before would lose. `Edition::lost_since`
gives the same list to another editor.

## Files

`KitRef` names an edition by digest. A repaint makes another edition beside it, so nobody
changes until a recipe names the new one. A look without right sides or limits is still
format 1 and keeps its digest. Others are format 2, which older builds refuse.

A game needs `assets/creatures` and not `looks.json`, `surfaces.json` or `rig.json`. Files are
read through `vfs`, so a folder, a web page and an Android package work alike. A hosted web
build keeps the files of every pinned look in its opening part.

## While a model loads

A part of a creature is drawn as its plain solid until its file is in, and for good if it
never is. Any other model with one collider at its middle is drawn as that box, ball or
upright capsule. The collider may be off. Sensing uses the same solid. Without one the
model is a box of its own `scale`, which is one metre for every kit look.

A collider's capsule is measured from end to end and a look's between its caps. A part of
90 by 180 mm is 180 mm long in both.

## Guests

A guest reads the look from its own copy of the game. The host tells it the solid of every
part, so it bumps into the same shape with or without the file.
