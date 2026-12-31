# Creatures

Made-up organisms with inherited recipes, bodies that grow and regrow, and a
line that is remembered. Study 515 is where the decisions come from, and study
530 (making whole creatures with meshes, textures and rigs) is a piece of its own
that plugs in where [Looks from a kit](#looks-from-a-kit) says. How to use them is in
[Creatures](../creatures.md).

One rule decides most of the design: **the living world is the only authority**
over who is born, what they are made of and what they lose. A body on screen is
a picture of that. A project with no family in it saves, packs and runs as it
did before.

## The recipe and the plan

`blockloom-core/src/creature/` has no Bevy and no I/O.

- `recipe.rs` is what is saved: parts, slots, genes, breeding and a mind. It is a
  closed list over whole numbers. There is no code in it and nothing that can
  grow past its limits (32 kinds of part, 48 genes, 96 grown parts, 10 deep).
- `plan.rs` works a recipe and one member's genes out into parts. Every part has a
  **path** of slots, such as `tail.1/leg.0r/foot.0`, that stays the same whatever
  else is added to the recipe. A body past a limit is refused whole, never cut
  short. Only whole numbers decide which parts there are and in what order they
  grow. Fractions come in where a part ends up in the air.
- `heredity.rs` makes a child's genes. Each draw is keyed by the world's seed, the
  event, the parents, which child it is and the gene's **own id**, so one more gene
  or somebody else's birth moves no other. `heredity::VERSION` names the method.
  A save made with another is refused rather than carried on differently.
- `mind.rs` is a list of moods and cues. A cue answers yes, no or doesn't know, and
  not knowing never turns a mood.
- `starters.rs` and `settle.rs` make a family and what it needs to live. `propose.rs`
  offers variants. `draw.rs` turns a body into flat shapes for the panel.

## Who somebody is

`state.rs`, inside the living world's own state. A creature is an entity of the
living world with a `Creature` beside it: family, recipe version, genes, parents,
generation, the event it was born in, and its parts. Two with the same genes are
two. A part has a number of its own, and one that grew back has another number,
so a hit meant for the old leg finds nothing.

A family's recipe has **versions**, named by their digest, and everybody keeps
theirs. The save holds every version somebody was born under. Past the record
limit only the records of lines with nobody left are let go, and how many is kept.

What a body is made of stays counted: growing takes it from who grows, parts hold
it, and what falls off lies in a heap that is taken up whole and once. The living
world's audit adds all of it up.

`living/tx/creatures.rs` has the steps (`hatch`, `breed`, `grow`, `mend`, `hurt`,
`salvage`, `remodel`). They are ordinary steps of a transaction, so a rule that
can't finish leaves nothing behind, and the same command twice does it once. After
any change the body's fields (`grown`, `parts`, `lost`, `gene_…`, `trait_…`) are
written on the entity for rules to read. Nothing else may write them.

## Record and real

`Family.body` says what a birth or a new part needs:

- **Record**: the world's word is enough. A body is shown when somebody is near and
  there is room, and the panel says why when there isn't.
- **Real**: the step only leaves a **want**. The runtime builds the body, lets
  physics run, holds it against the plan, and then sends `admit` or `balk`. Those
  two are only taken from the engine. Admitting checks everything again (the parent
  is alive, its body hasn't changed, it can still pay) and pays then. A want that
  nobody answers runs out.

The state on the way is never saved as done. After a crash the want is still there
and is tried again, or it isn't and nothing was paid.

## In a game

`blockloom-runtime/src/living/bodies.rs`, on the world with the authority only.

`stage` runs in the fixed step after lifetimes. For whoever is near it puts a body
together out of ordinary actors: the first part is a kinematic body with a
Character controller and motor and a Pathfinder, and every other part is a dynamic
body with a collider and a Fixed or Hinge constraint to the part it grew on. Every
muscle has a limit. `install_together` in `physics_install.rs` installs them at
once, so a joint is worked out from where both ends really are. Parts of one body
don't collide with each other (`HeldPairs`).

`measure` runs after physics. It reads the installed bodies, colliders and joints
back and compares them with the plan: is the joint there, does it hold the right
two, are its anchors where they should be, did it come apart, is its muscle
limited, was the part thrown off. A body only counts as sound after that, and only
a sound one is admitted. How far a creature walked and whether it is stuck comes
from here too, never from what it was told to do.

Minds run in `stage`. Where to is a `NavigateTo` like any other actor's, on the
stock navigation. A limb that is lost has its joint broken and lies there until it
is taken up.

The world that draws the game is not the one that runs it, on one machine as on a
LAN. `Effect::Arrive` brings it a part's look, its place and the solid it is
(`shown_to_others`). The solid comes from the plan and never from the look, since a
model doesn't say how big it is. `Engine.arrived` keeps it for as long as the part is
there, and the LAN snapshot carries it (`arrived`), so a guest that joins late bumps
into the same. Joints, motors and minds stay with the host. Guests send nothing about creatures.

At most 600 parts are on screen at once (`MOST_PIECES`), since a LAN snapshot holds
1,024 actors. Whoever doesn't fit goes on without a body.

## Finding variants, and why it is simple

`lab.rs` measures ways of finding genes against each other. A trial is the real
living world with one creature that walks for its food by the speed its parts give
it, pays for its weight, grows, is hurt, mends and has young. Every way gets the
same number of trials in four places. What it picked is judged in 24 places and
with dice it never saw, over five seeds. A success lives to the end with three
young. **Tried first** lets it try its eight best once in each new place.

| Way, tried first | Crawler 32 | Crawler 128 | Strider 32 | Strider 128 | Reed 32 | Reed 128 |
| --- | --- | --- | --- | --- | --- | --- |
| As written | 52.9% | 52.9% | 55.8% | 55.8% | 22.5% | 22.5% |
| Random samples | 63.3% | 61.2% | 63.8% | 64.2% | 27.1% | 27.9% |
| Small changes | 60.4% | 57.9% | 63.8% | 62.9% | 21.2% | 26.2% |
| Random archive | 63.8% | 66.7% | 71.7% | 71.7% | 30.8% | 33.3% |
| MAP-Elites | 65% | 66.7% | 71.2% | 72.1% | 35% | 31.2% |

What the study asked for is ten points over the best simple way before an
evolutionary search is worth its keep. MAP-Elites doesn't get there on any body: it
is at most 4 points over a **random archive**, which keeps the best of each kind of
body out of plain random samples, and the numbers themselves are good to about 6
points. Without trying first it is at most 4 over the best simple way. So
`propose` offers samples and small changes and checks them, and the search stays
in the lab.

Inherited change was measured the same way: how many lines are still there after
6,000 ticks when each gene changes so often.

| Change in 1,000 | Crawler | Strider | Reed |
| --- | --- | --- | --- |
| 0 | 69.4% | 33.3% | 48.6% |
| 50 | 72.2% | 29.2% | 48.6% |
| 150 | 72.2% | 30.6% | 45.8% |
| 400 | 76.4% | 29.2% | 47.2% |

It makes no difference to survival that this can see. It makes them differ from
each other, and that is what it is for. Don't promise more in a game's text.

## Looks from a kit

Everything goes by a part's **role** and **path**, never by a bone, a mesh or an
actor's name. A part may wear the look of another actor (`PartSpec.look`) or a slot
of a creature kit (`PartSpec.wears`), never both. Either way physics keeps the plain
solid: `Making::solid` is what a part's collider, joint, mass and guests go by.

`Recipe.kit` names one edition by the SHA-256 of what is in it. It is inside the
recipe, so another edition is another version, and everything about versions holds
for looks: who is saved keeps theirs, a child has its first parent's, and `remodel`
brings somebody over. Both fields are left out when empty, so a recipe without a kit
has the digest it always had.

`body.rs` asks a `Wardrobe` for each part that wears something, with an `Occasion`:

- It is asked when an actor for that part is made and at no other time. A part that
  grew back is asked for, and the ones beside it aren't. Whatever the answer, it is
  used in that same step, so none can come late for a part that is gone.
- Only the edition, slot, function, role, side and size may decide an answer. A body
  on trial has no owner and a part on trial no number (they are None, never 0), and
  the actor made then is the one that is kept.
- `reflected` is an odd number of right sides up the chain. A foot is mirrored under
  a right leg though its own `Side` is `One`.
- An error is a sentence with its fix. That part shows its plain solid, and `Bodies`
  tells of it once for an edition and slot, in the log and to the panel. Nothing
  looks for another edition.

The editor asks the same question with nobody, at both ends of every gene
(`body::fitting`), for the check and the Problems panel.

`creature/wardrobe.rs` says which wardrobe a project has. It reads the kit's own files,
as [Wearing a kit look](../creature-wearing.md) tells, and is the only thing here that
knows the kit's code. Opening one reads nothing, so the Problems panel can do it at
every change.

A model has no size until its file is in. `Engine.arrived` has the solid of every part
of a body, so a part is drawn as that until then, the trunk too, which has no collider
of its own. One that is put into a scene as actors gets its trunk's solid as a collider
that is off.

## The editor

`blockloom-app/src/commands/creatures.rs` holds the commands, and the same ones are
MCP tools. An edit carries the mark of the family it was made from. A variant is
tied to the digest of its recipe and is refused once that has changed. Taking one is
one undo step. The panel is `blockloom-gpui/src/creatures/`: `form.rs` is the plain
part with the tests, `pages.rs` draws it.

`blockloom-runtime --try-creature <recipe file>` stands one body on real physics with
no window and says how it went. Try it in the panel runs that.

## Not here yet

- Bodies in 2D.
- A look for every size. Genes change a part's size and never its paint, and a kit
  has the sizes somebody made.
- Swimming and flying. Everybody walks on the stock motor, and legs swing in step
  with the ground that is covered. They don't carry the weight.
- Creatures between regions are not on screen while they travel.
- Evolution in the background to a goal. The lab says why.

## The sample

**Terrarium** (`blockloom-core/src/physics/sample/terrarium.rs`) has three
families in a bright half and a dark half. Tests run it for 8,000 ticks and check
that every family is still there, that at least four generations went by, and that
nothing grown in the dark has a leaf, a plume or a spike.
