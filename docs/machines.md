# Machines

A machine joins doors, lifts, levers and the like into one thing that works
together. You make it out of ordinary actors, so you can move, restyle or
script any of it. The whole machine is one `Machine` component on one actor;
take the component away and what is left is an ordinary scene.

Machines need a 3D scene. An edit in a 2D scene is refused with
`Machines are 3D: open or make a 3D scene`, and the Problems panel warns
`machines are 3D only and won't run here`. Open the **Machines** panel to work
on them. New project > **Gatehouse** has one machine with eight movers that
uses most of what is on this page. How the runtime, checker and solver are put
together is in the [architecture page](architecture/machines.md).

## Make one

1. In the Machines panel press **New machine**. It adds an actor with an empty
   `Machine` component.
2. Pick **Add a part**. Kits such as a hinge door, a gate, a lift or a lever
   come with a look, a collider and a body. You can also add an actor of the
   scene that you made yourself, or logic, stores and flows that are nowhere in
   the world. A crate added from the kit list becomes cargo for a plate, not a
   part.
3. Pick the door and choose the lever under **At its last stop while**. That
   makes the wire from the lever's `on` output to the door's `drive` input.
4. Play. Work the lever with a `work the control in reach` block under a key of
   the player. Names in the machines blocks go by part id, or by title when
   only one part has that title.

What can be joined goes by type. A **signal** is on, off or unknown. A **shaft**
carries how far something has gone, times the wire's `ratio`. **Stock** is a
counted resource. A signal nobody can read, because its actor is gone or no
measurement came yet, is `unknown`, never off. Wires always join an output to
an input of the same type.

| Part (`kind`) | What it is for | Ports (`port` names) and settings |
| --- | --- | --- |
| Control (`control`) | A lever that stays, a button for a while, or a switch that works once | Output `on`. **When worked** is `toggle` (On, then off), `once` (On for good) or `pulse` (On for a while, **Seconds on**). **Reach (m, 0 is any)**, **Who may work it**, **Worked from** |
| Plate (`plate`) | On while enough of the right things rest on it | Output `on`. **What counts**, **How many**, **Reached from**. Needs a trigger collider. Counts loose dynamic bodies and character controllers matching the list, not scenery or the machine's own parts |
| Mover (`mover`) | Goes between stops: on a joint, along a line, round, or on rails | Inputs `drive`, `allow`, `go:<stop>` for each stop, `power` when it uses stock, `follow` shaft. Outputs `at:<stop>` for each stop, `moving`, `stuck`, `shaft`. **Moved by** `joint` (Its hinge or slider), `slide` (Sliding along), `turn` (Turning round), `rail` (Running on a corridor). **Begins at**, stops with **Called** and **At**, **Speed** or **Degrees a second**, **Gives in after (s)**, **When held up**, **Uses up each go** |
| Logic (`logic`) | All, any, not, latch, delay, or one after the other | Inputs `set` and `reset` for a latch, `in` for the others (`all`, `any` and `order` take several wires; `order` warns with one). Output `out`. **On when** chooses `all`, `any`, `not`, `latch`, `delay` (with **Seconds**) or `order` |
| Light (`light`) | Shows a signal as a color | Input `in`. **Color on**, **Color off**, **Color unknown** (defaults `#7BD88F`, `#5B6470`, `#E5A33D`). Needs a Look |
| Store (`store`) | Holds a counted resource | Input `fill` stock (several allowed). Outputs `take` stock and `full`, `some`, `empty` signals. **Holds** the resource name, **Never runs out** (`endless`), **Begins with**, **Room for**. Its state is the amount as text, or `endless` |
| Flow (`flow`) | Takes from one store to another while it runs | Inputs `run`, `from` stock, `to` stock. **Moves at a time**, **Every (s)**. Its state is `running` or `still` |

The panel labels inputs by what they do: **May go while** (`allow`), **At its
last stop while** (`drive`), **Uses up** (`power`), **Turned by** (`follow`),
**Goes by** (`in`), **On from** (`set`), **Off from** (`reset`), **Runs while**
(`run`), **Takes from** (`from`), **Filled by** (`fill`), and **Goes to
`<stop>` on** (`go:<stop>`). Wire endpoints are `part.port`, such as
`gate_lever.on`, `gate.at:open`, `tank.take` or `winch.shaft`. Every part also
has **Broadcasts on change** (`tell`). A mover also stores `pickup`, `within`
and `settle`; kits set these, and each stop has `id` and `at`.

A mover's **drive** sends it to its last stop while on and to its first while
off, so the order of the stops matters. A `drive` mover needs at least two
stops. **go** inputs send it to one stop on the signal's rising edge, when it
becomes on after not being on. **allow** has to be on for it to set out; no
wire allows it. **follow** makes it follow another mover's shaft, at the wire's
**Turns for each turn** ratio, and cannot be combined with `drive` or `go`.
**Uses up each go** (`cost.amount`) takes stock from the store wired to
**Uses up** (`power`); `cost.to` limits the charge to the named stops, and an
empty list charges every stop.

### Gatehouse's first gate and levers

In Gatehouse, `Gate lever` in the Yard and `Inner lever` in the Crate room are
both `toggle` controls with the default 2 m reach. Each feeds one input of
`Either lever`, a Logic **Any** part, and `Either lever.out` drives `Gate`:

```json
{"id":"gate_lever_either_lever","from":{"part":"gate_lever","port":"on"},"to":{"part":"either_lever","port":"in"}}
```

The gate kit's mover has joint `drive`, stops `closed` at 0 m and `open` at
2.25 m, begins at `closed`, speed 1.6 m/s, `within` 0.04, `settle` 0.1,
`patience` 2 s, `stuck` `go_back`, and `cost.amount` 0. With `Either lever`
on, `Gate.drive` is on and the gate goes to its last stop, `open`; with it off
it goes to its first stop, `closed`. `Gate lamp` is a Light whose `in` is wired
from `Gate.at:open`.

Lever `on` is also what and how long the control stays on. A `toggle` keeps its
state until worked again, `once` refuses a second working with
`<title> is already on`, and a `pulse` stays on for **Seconds on** and then
turns itself off. A machine-wide **Who may command it** list is separate from
a control's **Who may work it** list. Both take comma-separated actor ids,
actor names, custom component names and `player` for player-steered actors,
case-insensitively; empty lets everyone. **Who may command it** guards send,
call back, reset and wire changes. A control's **Reach** is checked in play:
horizontal distance up to `reach + 0.35` m and vertical distance up to 2.2 m,
unless `reach` is 0, which skips distance only, not permission. **Worked from**
(`place`) tells Check where someone stands to work a control; in play the
control actor's actual position and reach are used.

### Gatehouse's lift

The lift is a kinematic **Mover** (`slide` along the y axis) with stops `down`
at 0 m and `up` at 3.8 m, starting at `down`, speed 1.6 m/s, `patience` 2 s,
and `cost` `{ "amount": 2, "to": ["up"] }`. The charge comes from `Tank`, a
`Store` of `charge` with **Room for** 4 and **Begins with** 0. `Tank.take` is
wired to `Lift.power`.

`Pump` is a `pulse` button for 2.5 s. While it is on, `Pipe` (`Flow`, 1 unit
every 1 s) moves charge from an endless `Mains` store into `Tank`, so one pump
cycle adds two charge. `Call down`, `Call up`, `Ride down` and `Ride up` are
0.5 s buttons: the two call buttons feed `Down` and `Up` Any parts for each
floor, and the two ride buttons, parented to the lift floor, feed the same
parts from the deck. `Up.out` sets `Where the lift goes` (a Latch) and
`Down.out` resets it; its `out` drives `Lift.drive`. `Lift floor` is a place
whose **Goes along with** is `Lift`, and the ways are open while `Lift` is
`down` or `up`.

Sending the lift up needs 2 free `charge`. The charge is set aside (`held`)
when the move is told, not subtracted yet, and is taken only on arrival at
`up`. Until then `state of Tank of machine Gatehouse` still shows the amount
before the trip. If the lift gives up or its drive reverses, charge not needed
for the trip is released (going down costs 0). Calling an up trip with 0 in
`Tank` leaves the lift with
`it needs 2 charge, and there is 0` as its why. Because `Lift.drive` is wired,
`send Lift of machine Gatehouse to up` is refused with
`Lift goes by its signal: change that instead`; work the call or ride buttons,
or change the latch wiring.

## Say what must never happen

A **rule** names things that must never be so together. Its terms are a part
and a state (`on` or `off` for a control, plate or logic; a stop id for a
mover; `full`, `some` or `empty` for a store), optionally negated with
**Not**. Whatever would make every term true at once is held back until it
would not be, and the part's why says what it waits for. A rule may speak only
of parts, not places, and must contain at least one mover or control that can
be held back. A rule that names a control can refuse working that control; a
rule that names a mover holds the mover when it tries to set out.

Gatehouse's state-dependent rule is:

```json
{"id":"one_gate_at_a_time","label":"One gate at a time","never":[{"part":"outer_gate","is":"closed","not":true},{"part":"inner_gate","is":"closed","not":true}]}
```

That is never both gates not at `closed`, which includes either one moving or
open. `Outer buttons` and `Inner buttons` are Any parts fed by a button on
each side. `Outer buttons.out` sets `Outer stays open` (a Latch) and resets
`Inner stays open`; `Inner buttons.out` sets `Inner stays open` and resets
`Outer stays open`. Each Latch drives its gate. Pressing the other side while
one gate is open makes that gate go to `closed` first; the other mover waits
with why `One gate at a time` until the first is measured at rest `closed`,
then it sets out. If both buttons are pressed in one step, reset wins on both
latches and neither latch turns on. A rule's label is used as the why when it is
set; without a label the why is `the rule <id> forbids it` or `not while
<other terms>`.

## Let it check itself

Tell the machine where people stand and it can tell you whether they get
through:

1. Add **places**, each with an actor that marks it. A place with **Goes
   along with** set to a mover is that mover's deck, such as `Lift floor` on
   `Lift` or `Cart floor` on `Cart`.
2. Add **ways** between them, **From**, **To**, **Both ways** and **Open
   while** (all listed terms). **Too tight for crates** marks a way cargo
   cannot be carried along.
3. Add **crates** (cargo) with **Begins at** and **Counts as**, for the plates
   that ask for them.
4. Set **A player begins at**, **Getting through means** (the goal) and any
   items under **Checks and repairs always keep**.
5. Open **Check**.

Gatehouse's places run Yard, Crate room, Hall, Between the gates, Lift room,
Upper floor, Far ledge and Lookout, with `Lift floor` and `Cart floor` as
decks. Its ways open on arrived states: Yard to Crate room while `Gate` is
`open`, Crate room to Hall while `Crate door` is `open`, the two gates while
`Outer gate` or `Inner gate` is `open`, Lift room to `Lift floor` while `Lift`
is `down`, `Lift floor` to Upper floor while `Lift` is `up`, Upper floor to Far
ledge while `Bridge` is `across`, Far ledge to `Cart floor` while `Cart` is
`near`, and `Cart floor` to Lookout while `Cart` is `far`. `Red crate` and
`Blue crate` are cargo beginning in Crate room. `Plate` takes `Red crate`, how
many 1; only the red crate turns `Plate.on` on and drives `Crate door` open.
Gatehouse's goal is Lookout, and its wants are **Nobody can get stuck for
good**, **Nobody gets by without Plate**, and **First Outer gate open, and
only then someone at Lookout**.

Check walks through everything a player could do with one player, in states
that are solved and then confirmed through the same reducer as a game. A
budget that runs out is reported as unknown, never yes. The report gives:

- **Through**: `yes`, `no` or unknown, with the shortest list of steps and
  the seconds it takes when played through the reducer.
- **Never stuck**: `yes`, `no` or unknown, with the shortest way to get stuck
  if there is one.
- How many states were looked at and whether that was all of them, parts that
  never do anything in any run (idle), and outcomes that hang on what is
  quicker (races).
- The checks under **Checks and repairs always keep**: `never_stuck` (**Nobody
  can get stuck for good**), `needs` (**Nobody gets by without** a part),
  `before` (**First ... And only then**), `at_least` (**Steps at least**), and
  `keep` (one way through that keeps working). Builds and repairs never break
  these.

Check also looks at the boxes, balls and capsules in the scene. It reports a
static thing in a mover's path, such as
`Stone is in the way of Gate on its way to open: move one of them`, a place
with no room to stand, a control too far from its **Worked from** place, and a
warning for shapes it cannot read (terrain, meshes, corridors). It leaves out
loose non-static bodies and characters because they can get out of the way,
and it does not know whether a crate fits through an opening or whether a step
is too high.

**Try it with real physics** plays that way in a world of its own with a body
that walks, carries and rides, and changes nothing. It is the one to trust for
a step that is too high, a crate that will not fit, or a ride: each step is
reported with whether it passed and its seconds. It is offered when Check
finds a way through.

**Look for repairs** finds the smallest changes that put a machine right
while keeping the goal and every want, trying one change and then two at once.
It gives up a rule only as a last resort and says so. It changes nothing until
**Do this** is pressed, which is one undo step. It needs a goal; without one it
says `It has no goal, so nobody can say what is wrong with it: set one first`.
When nothing helps it says so rather than offering a change.

**Work one out** takes two to eight actors marking places in order and the
locks you allow: A lever, A button that times out, Buttons in order, A crate
on a plate, Charge to pump up, and One door at a time. It returns up to three
machines that fit the walls, gaps and ledges between them. Each was compiled,
bound to its scene, surveyed for obstructions, solved and played through the
reducer on a copy. Pick one to see it in the scene view, and **Add to the
scene** to take it as ordinary actors in one undo step. If nothing fits, it
says `Nothing fits there:` followed by the most common reason, such as `One
can simply walk there: pick places with a wall, a gap or a climb between them`
or `there is no room left round a place: clear some floor there`. An offer is
refused if the scene changed since it was worked out with `The scene changed
since this was worked out: ask for it again`.

## When something is in the way

A mover gives up a go when physics holds it up for **Gives in after (s)**
(`patience`, default 2 s), either because it is measured blocked or because
its motor is not keeping up. **When held up** chooses what happens:

- **Goes back** (`go_back`, the default): it returns to the stop it came from
  and refunds any charge set aside. With a `drive` signal still asking, it
  waits longer and tries again, three goes in all; after the third failure it
  stays at its original stop with why `<title> is held up each time: ask it
  again` (or with a named blocker, `<title> is held up by <thing> each time:
  ask it again`) and does not set out again until it is asked anew, such as by
  changing a drive off and on, a new `go` pulse, or a new `send`. A one-off
  `send` or `go` ask is cleared by the give-up, so it only makes the one trip
  back and needs a new ask. If it cannot get back either, it is stuck.
- **Stops until reset** (`stop`): it stays where it is with why
  `<title> is held up` and does not move until `reset`.
- **Lets go until reset** (`let_go`): it stops there, releases its motor, and
  stays stuck until `reset`.

A kinematic mover moved by `slide`, `turn` or `rail` looks one step ahead and
names what it would hit, and never squeezes a person or loose body. A mover
moved by its own joint (`joint`) notices that its body stopped keeping up and
reports `<title> is held up` without naming the thing.

In Gatehouse the `Stone` is a 900 kg dynamic box. Pressing B moves it into the
first gate's path at x 2.7, z -0.7, or back aside. Working `Gate lever` with
the stone in place moves the gate partway, never reaches `open`, and reports
`Gate is held up`; `Gate.at:open` stays off so `Gate lamp` stays off and the
way through stays shut. The default `go_back` returns it to `closed` and tries
again; taking the stone away with B lets a retry open it. With the lift, a
person standing under the descending deck gets `Lift is held up by Bob` and
the deck stops above them instead of crushing them; moving Bob away and
calling again lets it reach `down`.

`reset {part} of machine {machine}` clears a stuck mover so it can be measured
and set out again; leaving the part empty resets all stuck movers. A mover
with a drive still on sets out again once it is measured, while a manually
sent mover needs a new send. A `go_back` mover that made it back to its
original stop is not `stuck`, even after three failures, so `reset` does not
clear it: a drive needs toggling off and on, or a sent mover needs a new send.
Opening a machine's **Check** surveys static shapes, but only real play or
**Try it with real physics** catches a loose dynamic body like the stone or a
step that is too high.

## How authors know movement finished

The machine separates **told** (setting out), **carried out** (physics) and
**arrived** (measurement after physics):

- `state of {part} of machine {machine}` is the part's state word. For a mover
  it is `unknown` until a post-physics measurement has been made (at the start
  of a run, after reopening or after a live edit), `moving` while going or
  going back after a failed try, `stuck` after giving up, `gone` when its actor
  is missing, or the stop's id such as `open`, `closed`, `up`, `down`,
  `across`, `away`, `near` or `far` only when it rests there. For a mover
  that is not following a shaft, resting there requires a post-physics
  measurement within `within` of the stop held for `settle` seconds, not
  merely a target or timer; finishing a trip also requires it to be calm
  (absolute speed at most the larger of a quarter of the configured speed
  and twice `within`). A shaft-followed
  mover reports a stop when measured near it and calm. A control, plate,
  logic or light reads `on`, `off` or `unknown`; a store reads its amount as
  text or `endless`; a flow reads `running` or `still`. Parts can be named by
  id, or by title when only one part has that title.
- A mover's `at:<stop>` output is on only while it is measured at rest at that
  stop, off while moving or elsewhere, and unknown before it is measured.
  `moving` is on while going or returning, `stuck` is on when stuck. Wire
  these to lamps or logic, or use the stop as a way condition, to make a door,
  lamp or way depend on arrival, not on the request. Gatehouse does this with
  `Gate lamp` on `Gate.at:open`, the way conditions on `open`/`down`/`up`/
  `across`/`near`/`far`, and its on-screen board reading `state of` each
  listed part, including `Tank`, and `why` for `Gate`.
- `why {part} of machine {machine} waits` gives the reason a mover or flow is
  not doing what it was asked, such as `One gate at a time`,
  `Gate is held up`, `Lift is held up by Bob`,
  `it needs 2 charge, and there is 0`, or `<title> doesn't allow it`. It is
  empty when nothing holds it back. After a drive-kept `go_back` fails three
  times it is `<title> is held up each time: ask it again` (with a named
  blocker, `<title> is held up by <thing> each time: ask it again`).
- **Broadcasts on change** (`tell`) fires its named broadcast message whenever
  a part's state word changes, such as `off` to `on` or `moving` to `open`. It
  does not fire on every step of travel or for events that leave the word
  unchanged; the **While playing** page shows every part's state and why and
  the latest events, including sets out for, arrived at, gave in, stuck and
  refused.
- `ask machine {machine} to {what} {part} {stop} as number {number}, wiring
  {wiring}` sends work, send, call back or reset with a ticket number. The same
  number from the same actor and the same ask returns the first answer and
  does nothing twice. `answer of machine {machine} to number {number}` replies
  `done`, why not, or empty while there is no answer. A wiring number above 0
  is checked against `wiring of machine {machine}`; if wiring changed the ask
  is turned down with `The wiring changed since: look again and ask again`.
- **Kept in the save** (`saves`) saves decisions such as controls, latches,
  stores, sends, wire cuts and answers, never measurements. On reopen every
  mover starts `unknown` until measured, a mover that was on its way is sent
  again, and actors return to the scene's authored positions. In the Gatehouse
  reopen check the lever stays `on` and the gate is at `open`, while the crate
  actors are back where the level places them, so its plate is off and
  `Crate door` is closed.

## What is refused

Check and the live machine both refuse things with a reason:

- **Wiring and document errors**: a wrong port or type, a wire to a part that
  is not there, a missing input, or two wires into one single-wire input such
  as `Two wires go into drive of Gate: put an Any or All part between`. A mover
  cannot take both `drive` and `go` (`Gate is told where to go by Drive and by
  Go: use one of them`), nor a shaft `follow` alongside either (`Gate is on a
  shaft and told where to go as well: take one away`). A drive mover needs two
  stops. A mover with **Uses up each go** needs a store on `power`; a flow
  needs two different stores of the same resource (`Pipe takes charge and Tank
  holds water: join stores of the same thing`); a store needs a resource name.
  A loop of instant logic is refused (`A and B wait for each other: put a Delay
  or a Latch in the loop`), and so is a shaft loop (`The shaft of X comes back
  to itself: take one wire away`). Rules check their terms: no terms (`The
  rule X forbids nothing: say what must never be so`), a place (`The rule X
  speaks of a place, and people can't be held back: speak of parts`), nothing
  holdable (`Nothing in the rule X can be held back: put a mover or a control
  in it`), a shaft-followed mover (`The rule X speaks of Gate, which goes as
  its shaft does: speak of what turns it`), a rule already true before
  anything moves (`The rule One gate at a time is broken before anything
  moves: change where parts begin`), or rules that leave a mover no stop at
  all (`The rules contradict each other: they leave Gate no stop at all. Take
  one of them away`). A non-warning error stops the machine from running with
  `This machine doesn't run. <reason>`; a warning does not.
- **Actor and physics errors**: a missing actor (`Gate names "Ghost", which
  isn't in this scene: pick another actor`), two movers on one actor, a joint
  mover without the named hinge or slider, an off constraint, a stop beyond its
  limit, a `joint` mover whose actor is not a dynamic Rigidbody, a `slide`,
  `turn` or `rail` mover that is not kinematic (`isn't moved by hand: make its
  Rigidbody kinematic`), a plate actor without a trigger collider, a light
  actor without a Look, a rail that is not a Corridor, a mover whose actor the
  living world's materials already move (`is moved by the world's materials
  already: take one of them off it`), or a machine in a 2D scene.
- **Permission and reach**: `<actor> may not do that` when the actor's tags
  are not in the control's **Who may work it** or machine's **Who may command
  it** list, and `<actor> is too far away from it` when outside a control's
  reach. `Whoever asked isn't in the game any more` and `Nobody can say how
  near it is` cover a missing actor or position.
- **Asks on a running machine**: working a non-control (`Gate isn't worked by
  hand`), a control already on with `once` (`<title> is already on`), a
  missing part (`There is no part "x" here: use its id`), sending a driven
  mover (`Lift goes by its signal: change that instead`), sending a stuck
  mover (`Lift is stuck: reset it first`), an unknown stop (`Lift has no stop
  "roof"`), a mover held by allow (`X doesn't allow it`), a rule or charge
  shortfall (`it needs 2 charge, and there is 0`), or a cut or missing charge
  store (`nothing comes from Tank`). A block ask aimed at a machine that is
  not running logs `That actor is no running machine: pick one with a
  Machine`; a reporter that cannot find the machine says `"<name>" is no
  running machine: pick an actor with a Machine`, and one that cannot find a
  part says `the machine has no one part called "<name>": use its id`.
- **Live wires and tickets**: a wire change on a machine without **Wires
  change in play** is refused with `This machine's wires stay as they are:
  turn on Wires can change`. Reusing a ticket for a different ask says `The
  number N was used for something else: use a new one`; a ticket older than
  the last 64 answers per sender says `The number N is too old to say what
  became of it: ask again with a new one`; a ticket replayed after the actor
  lost permission says `You can't do that here`.
- **Editor guards**: edits carry the machine's revision; an edit against an
  older one is refused with `The machine changed meanwhile: look at it again,
  then change it`, and a wire that exists already says `Those two are joined
  already`. A wire that would make an instant logic circle is refused when it
  is drawn with `That goes round in a circle: put a Delay or a Latch in
  between`. `unwire-machine` on a missing wire says `There is no wire "x": it
  may be gone already`.

## Blocks

Under **Motion > Machines**:

| Block | What it does |
| --- | --- |
| `work the control in reach` | Works the nearest lever or button of a machine that this actor may work from where it stands. Put it under a key of the player. A control with reach 0 is not picked as nearest |
| `control in reach` | Reporter: the title of what `work the control in reach` would work now, or empty. Only filled for a player-steered actor |
| `work {part} of machine {machine}` | Works one named control, checking permission, reach when not 0, the control's press kind and rules |
| `send {part} of machine {machine} to {stop}` | Sends a mover that no `drive` or shaft drives to one of its stops; rules, `allow` and charge still apply |
| `call back {part} of machine {machine}` | Turns a sent mover round before it arrives; charge not needed for the new leg is released, and the rest is taken on arrival or refunded if it fails |
| `reset {part} of machine {machine}` | Clears stuck so a mover can set out again; leave the part empty for all stuck movers |
| `cut wire {wire} of machine {machine}` / `mend wire {wire} of machine {machine}` | Cuts or mends a wire during play when **Wires change in play** is on. A cut wire carries nothing (off) and changes the machine's wiring number |
| `ask machine {machine} to {what} {part} {stop} as number {number}, wiring {wiring}` | Safe repeatable ask with a ticket number and optional wiring guard |
| `answer of machine {machine} to number {number}` | `done`, why not, or empty for a ticket from this actor |
| `wiring of machine {machine}` | Number that changes when the machine is edited or a wire is cut or mended |
| `state of {part} of machine {machine}` | The part's state word, including a mover's measured stop or `moving`, `stuck`, `unknown` |
| `why {part} of machine {machine} waits` | Why the part is not doing what it was asked, or empty |

In a LAN game the host runs every machine. Guests work them as they do
everything else, with the keys of their own player; the host checks reach and
permission against where each guest's own actor stands. Machines are left out
of arenas and rollback play. Turn on **Kept in the save** on the whole machine
to keep its decisions across saves.
