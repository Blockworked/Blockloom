# Machines

Doors, lifts, turntables, switches and stores joined into one working thing,
with rules about what may happen and when. Study 482 is where the decisions
come from. How to make one is in [Machines](../machines.md).

A machine is one `Machine` component on one actor. It names ordinary actors as
its parts, and stock joints and bodies move them. Take the component away and
what is left is a scene like any other. A project with no `Machine` in it runs
none of this.

## The document

`blockloom-core/src/machine/` has no Bevy and no I/O. The editor, the runtime
and a build run the same code.

- `spec.rs`: what is saved. Parts, wires, rules, places, ways, cargo, the
  start, the goal and what the author insists on. Everything has an id that
  never changes, and labels are only for reading.
- `check.rs`: the ports a part has, what may be joined to what, and
  `compile`, which turns a sound document into a `Plan` or says what is wrong
  and how to put it right. A circle of signals with nothing slow in it is
  refused, and so is a circle of shafts.
- `Finder` in `spec.rs` finds the actors. It looks among the actors that hang
  off the machine's own first, so every copy of a prefab moves its own parts.

There are three types of port. A **signal** is on, off or unknown. A **shaft**
carries how far something has gone, times the wire's ratio. **Stock** is a
counted resource. An input takes one wire, except where many make sense, and
two wires never fight over one.

`revision` goes up with every edit of what is joined to what. Anything worked
out against an older one (an offer, a repair, a block's ask) is turned down.

## The reducer

`run.rs`. `Run::step` is the only place a machine's state changes. It takes
what was asked and what was measured, settles everything once in a fixed
order, and answers with what to do. Nothing outside can reach in.

Three things are kept apart, and most of the design follows from that:

- **Told.** A mover sets out when its signal, its `allow` input, every rule and
  its store let it. The charge is set aside then, and only taken on arrival.
- **Carried out.** Physics does that.
- **Arrived.** Only a measurement made after physics, within `within` of the
  stop for `settle` seconds, says so. A timer that ran out never does.

A mover that is held up for `patience` seconds does what `stuck` says. By
default it goes back where it came from, waits, and tries again, three times in
all with longer waits between. After that it stays put until it is asked anew.
If it can't go back either it is stuck until somebody resets it. Its charge
comes back unless it got there.

A signal nobody can read, because the actor is gone or no measurement came yet,
is **unknown**. It is never taken for off. A rule that hangs on it holds things
back, and a light shows it in a color of its own.

Every ask from a block may carry a number. The same number from the same actor
gets the same answer again and does nothing twice.

## In a game

`blockloom-runtime/src/machines.rs`, in the fixed step after lifetimes and
before the common step:

1. `measure` reads where the body of every mover really is.
2. The reducer runs.
3. `carry` sets the motor of a stock hinge or slider, or moves a kinematic body
   along its axis, round it, or along a corridor's baked `Track`.
4. What it says of itself goes to `sense::Machines` for blocks, to the save when
   the machine keeps one, and as broadcasts when a part has a `tell`.

A kinematic mover looks where it is about to go and stops short of whatever it
can't push. It never squeezes anyone.

Only the world with the authority runs a machine. In a LAN game that is the
host. A guest's keys reach the host's blocks like all input does, and the host
checks reach and permission against where the guest's own actor stands. There is
no message of its own for machines, and arenas and rollback play are left out:
machines are not part of what those roll back.

A save holds what was decided (controls, latches, stores, where a mover was
sent), never what was seen. On the way back every mover is unknown until it is
measured, and one that was on its way is sent again.

`mark_dirty_trees` runs in `FixedUpdate` after the simulation set. It used to
run after physics, which put a body that a block had moved back where it was.

## Working it out

`solve.rs` goes through every state a machine can get into with one player at
it, and says yes, no or unknown to each question. A budget that runs out is an
unknown, never a yes. It finds the way through with the least to do in it, the
shortest way to get stuck, parts that never do anything and outcomes that hang
on which of two things is quicker.

It has a small model of its own, apart from the reducer. What it finds is then
played through the reducer with `confirm`, so an answer rests on both. Neither
knows whether a crate fits through a door:

- `survey.rs` looks at the boxes of the scene for what is in a mover's way. It
  says so when it can't read something, such as terrain or a mesh.
- `blockloom-runtime/src/machines/trial.rs` plays the way through in the real
  engine with no window: a walking body that finds its way on the stock
  navigation, works the controls, carries the crates and rides the decks. This
  is Try it with real physics in the panel, `try_machine`, and
  `blockloom-runtime --try-machine <pack file> <actor id> [project folder]`.

`make.rs` fits whole machines between places somebody marked, `kits.rs` makes
the actors, and `repair.rs` tries one change and then two at once. A repair
keeps the goal and everything the author insists on. Nothing any of them finds
is put in a scene until somebody takes it, and taking it is one undo step.

## The editor

`blockloom-app/src/commands/machines.rs` holds the commands, and the same ones
are MCP tools. An edit carries the revision it was made against. The panel is
`blockloom-gpui/src/machines/`: `form.rs` is the plain part with the tests,
`pages.rs` draws it. The scene view draws the picked machine, or an offer
before it is taken, from `draw.rs`. While a game plays the panel shows what the
reducer says of every part and why it waits.

## Not here yet

- **Coupled materials.** The materials of the living world (`matter`, in
  [Living world](living-world.md)) have their own stores and move bodies of their
  own through `bindings`. A machine reads and writes none of that yet. It would
  come in at two places: a store whose amount is a cell's inventory, taken and
  given back in one of its transactions, and a mover that `matter` carries, where
  `measure` reads and `carry` writes. The reducer wouldn't know the difference.
  Until then one body has one owner: a mover whose actor the materials move is
  refused (`check::claimed`), and a part is a rigid body.
- 2D. A machine in a 2D scene is refused with a reason.
- Machines in arenas and rollback play.
- Reading terrain, meshes and corridors when looking for what is in the way.
- More than one player in what is worked out.

## The sample

**Gatehouse** (`blockloom-core/src/physics/sample/gatehouse.rs`) is one machine
with eight movers: a gate, a door that wants the right
crate, two gates that are never open together, a lift that runs on pumped up
charge, a bridge on a winch's shaft and a cart on rails. Tests check every state
of it, walk a body through it, and play it with its own keys, including a stone
in the way of the first gate and the wrong crate.
