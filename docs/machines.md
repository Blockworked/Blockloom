# Machines

A machine joins doors, lifts, levers and the like into one thing that works
together. You make it out of ordinary actors, so you can move, restyle or
script any of it.

Machines need a 3D scene. Open the **Machines** panel to work on them. New
project > **Gatehouse** has one with most of what is on this page.

## Make one

1. In the Machines panel press **New machine**.
2. Pick **Add a part**. Kits such as a hinge door, a gate, a lift or a lever
   come with a look, a collider and a body. You can also add an actor of the
   scene that you made yourself, or logic that is nowhere to be seen.
3. Pick the door and choose the lever under **At its last stop while**. That
   makes the wire.
4. Play. Work the lever with a `work the control in reach` block under a key of
   the player.

What can be joined goes by type. A signal is on or off, a shaft turns one part
with another, and stock is something counted, such as charge.

| Part | What it is for |
| --- | --- |
| Control | A lever that stays, a button for a while, or a switch that works once |
| Plate | On while enough of the right things rest on it |
| Mover | Goes between stops: on a joint, along a line, round, or on rails |
| Logic | All, any, not, latch, delay, or one after the other |
| Light | Shows a signal as a color |
| Store, flow | Hold and move something counted |

A mover's **drive** sends it to its last stop while on and to its first while
off. **go** inputs send it to one stop. **allow** has to be on for it to set out.

## Say what must never happen

A **rule** names things that must never be so together, such as two gates that
are both not closed. Whatever would break it waits until it wouldn't, and the
panel says what it waits for.

**Who may work it** is a list of names, tags or `player`. Empty lets everyone.

## Let it check itself

Tell the machine where people stand and it can tell you whether they get
through:

1. Add **places**, each with an actor that marks it.
2. Add **ways** between them, and what has to be so for a way to be open.
3. Set the start and the goal.
4. Open **Check**.

It goes through everything a player could do. You get the way through, the way
to get stuck if there is one, and parts that are never needed. What stands under
**Checks and repairs always keep** is checked too: nobody gets stuck, a part is
needed, one thing before another.

**Try it with real physics** plays that way in the real game with a body that walks, carries and
rides. It is the one to trust, because it finds the step that is too high.

**Look for repairs** finds the smallest change that puts a machine right. Read what
each would do, then use one or none.

## Have one worked out

On **Work one out** pick the places a player has to get between and the locks
you like. You get up to three machines that fit the walls, gaps and ledges
that are there. Each was checked first. Pick one to see it in the scene view,
and take it when you like it. It becomes ordinary actors, and one undo takes it
all back.

If nothing fits, it says what was in the way.

## When something is in the way

A door that meets something it can't push goes back, waits, and tries again a
few times. It can stop or let go instead: change that on the part. The `reset`
block gets it going again, and the `why ... waits` block says what is wrong, for
a sign or a hint.

## Blocks

Under Motion > Machines: work a control, send a part to a stop, call it back,
reset it, cut and mend a wire, and read how a part stands and why it waits. A
part with a **tell** broadcasts each time it changes.

In a LAN game the host runs every machine. Guests work them as they do
everything else, with the keys of their own player.

Turn on **Kept in the save** and a machine goes on where it was left.
