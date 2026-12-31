# Wearing a kit look

A body made by another system asks the kit for one picture per part. The kit answers
with an ordinary `Visual::Model`. It never makes a collider, a joint or a body, and it
never learns who is asking.

This is study 530's side of the seam agreed with study 515. The 515 side is not in this
branch. [What still needs it](#what-still-needs-the-combined-build) is listed below.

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

Ask for `Closet::edition` before the first step, for every look the recipes and the save
name. Opening one reads and hashes all its files. A missing look is remembered as missing
until the next Play.

[The adapter](../blockloom-core/examples/creature_kit/interop/wardrobe_515.rs) joins this to
515's `Wardrobe`. [Its tests](../blockloom-core/tests/creature_wardrobe.rs) use a stand-in for
the 515 types.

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

A model with one plain collider at its middle is drawn as that box, ball or upright capsule
until its file is in, and for good if it never is. A disabled collider counts too. Sensing
uses the same solid. Without one the model is still a box of its own `scale`, which is one
metre for every kit look.

## What 515 has to change

The kit can't do these from its side.

1. **Types and call.** `KitRef`, `Wears`, `Occasion`, `Wardrobe` and `reflected`, with `who`,
   `revision` and `number` empty as agreed. `cradle` passes number 1 and `trials` passes 0
   today.
2. **Guests.** `shown_to_others` gives a model no collider. Pass it the plain solid's shape, and
   put that in the snapshot for late guests. Without it guests walk through the part and
   see a one metre box while it loads.
3. **The trunk.** It has a character controller and no collider, so nothing tells how big its
   stand-in is. Give it a disabled collider with the plain solid's shape.
4. **Capsules are too long.** `Grown.size` counts a capsule from end to end, and so does its
   mass. `Making::dress` and `Making::limb` use it as the straight part between the caps, so a
   90 by 180 mm leg is drawn and collides 270 mm long. A kit model is 180 mm, as asked. Use
   `size[1] - size[0]` for the height, or say that the longer one is meant.
5. **One `Closet` for each Play,** made from the game folder and asked for every look before the
   first step. Say each refusal once for each look and slot.

## What still needs the combined build

Nothing here has run inside 515 with this version of the kit.

1. A birth, a new part and a `Lift` on trial are dressed once and keep actor and look.
2. A leg falls and grows back. The new one is asked for with its new number, the others not.
3. `reflected` for every part of a real plan, with the leg at both ends of its gene.
4. A plain solid for one refused slot, with the body, walk, save and lineage unchanged.
5. An old save after a repaint. Its young keep the old look and `remodel` moves them over.
6. Digests of recipes without a kit, with 515's real fields.
7. A guest and a late guest: collider, look and a stand-in of the right size.
8. A trunk that wears a look, while its file loads and when it is missing.
9. A game exported with an old save, started cold on Linux, Android and the web, with the
   pinned look on screen.
10. The Creatures panel and Creature surfaces open together, each keeping its own draft.
11. The merge itself, pack and protocol numbers, and both full test suites.
