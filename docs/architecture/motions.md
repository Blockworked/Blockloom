# Motion from examples

An example of how a prop should move, worked back into the settings it already
has. Study 523 is where the decisions come from. How to use it is in
[Motion from an example](../motions.md).

Four things are never mixed up:

- what was **seen**, with its clock and its unit, and what wasn't seen
- what somebody **decided**: whose it is, what each trial is for, where to look
- what was **worked out**, with how far off it could be
- what is in the **project**, which is ordinary settings

There is one physics. Every value is judged by what the real runtime does with
it, and nothing in the editor moves a prop by a law of its own. The solver, the
pack, the protocol and the components know nothing of any of this.

## The kernel

`blockloom-motion` has no engine, no files and no project in it. Only the editor
links it.

- `example.rs`: the `.blockmotion` document and the `.blocktrack` it names by
  SHA-256. A track never changes. Its rate, its unit and its landings can be
  unknown, each in so many words.
- `hold.rs`: makes a trial ready for a scene (`ready`) and holds a run against
  it (`hold`). It refuses a track without a rate or a unit, and one whose
  instants and the scene's steps hardly ever fall together. Landings are `Same`,
  `Differs` or `Unknown`, and unknown is neither of the others. What was cut off
  or not seen isn't compared.
- `direct.rs`: settings read straight off the trials. The law of a fall or a
  swing, summed up twice over time, is a straight sum of the settings, so least
  squares gives them without playing anything.
- `search.rs`: what comes closest, in a set number of goes. It is handed the
  learning trials and no others.
- `report.rs`: plays what was found through the kept trials, once and at the
  end, and gives it a `Standing`.
- `suggest.rs`: among trials somebody could do, the one where the candidates
  come out farthest apart.

It asks for runs through `Stage`. `toy.rs` is a stage for its own tests, worked
out by the book.

### How it looks

1. As it is now, the author's own try and what was read off are played.
2. A setting that moves nothing by 2 percent of what passes, from one end of its
   range to the other, makes no difference. It is left as it is.
3. If what was read off is within a fifth of what passes, that is the answer.
   Otherwise a few steps downhill from it (least squares with the slopes felt
   out, and feeling around where landings jump).
4. If that doesn't pass either, spots all over, and downhill from the best three
   that are apart.
5. For each setting, how far it can go either way with the others free to make
   up for it. That range is what the trials leave open, in the terms of what
   passes. It is not a statistic.
6. Ends of ranges that are loose, and other answers that pass, are candidates of
   their own. Each goes downhill once more with the setting that is farthest
   away held there, so it is as good a match as one that far off can be.

A range is loose when it goes from one value to twice that, or over 15 percent
of where it was looked for. What passes (3 cm, 3 pixels, 2 degrees, one step for
a landing) was set before anything was matched and hasn't moved since.

`MOST` is 900 recipes. When they run out it says so, and the match can't be
settled.

### What a standing allows

Only `Checked` and `CheckedAgain` go in by themselves. `Several`, `NotShown`,
`Unchecked`, `FailsCheck` and `NoMatch` take the author's word (`mine`), which
is kept with what was applied. A kept trial remembers the keys of the matches it
was held against (`looked`), so one that somebody saw before they changed
something gives `CheckedAgain` at best.

## Playing a prop

`blockloom-runtime --watch-prop <pack> [project folder]` (`watch.rs`) reads one
`physics::watch::Ask` a line and answers with a line of `Seen`. An ask has casts
(whole actors to put in place of the scene's) and tests (how the prop is let go,
a known weight on it, how many steps). Each go is a headless world of its own on
a thread of its own, with the game's `FixedUpdate` and physics, and blocks and
looks left out unless the test wants them. It writes down the pose and the turn
after every accepted step, and the contact edges of that step.

`Seen::lost` counts contact reports that named nobody (`ContactTracker::nobody`).
With any of those the landings may not be all, so they are `Unknown`. `Facts` is
what the backend made of the body: its mass, its inertia about the hinge, where
it balances. The direct estimate goes by those and not by the document.

A built game refuses the switch, as it has a pack beside it.

## In the editor

`commands/motions.rs`, with `files.rs` (documents, tracks, CSV), `fields.rs`
(which settings are read and written) and `play.rs` (the runtime on a pipe).

- Documents are in `references/motions/<name>/`. The last match is beside its
  example as a `.blockmatch`, so it can be looked at again once the project is
  opened anew.
- A match has a key: the solid parts of the scene, physics settings, gravity,
  step rate, the engine's version, the trials by hash, the ranges and what
  passes. The settings that are looked for are left out of it, so applying a
  match doesn't make it old. Anything else that changes does.
- `apply-motion` puts the recipe on a copy, writes that out, has the runtime read
  and play it, and compares. Then, under the lock, it works the key out again,
  sees that every field still is what it was, and puts exactly those fields in
  as one undo step.
- Edits of an example have an undo of their own, as captures do. What was applied
  and which matches a trial was held against aren't part of that.

`fields.rs` is the whole list of what can change: a collider's
`material_overrides.bounciness` (in 2D the bounciness of a material only this
prop has), a Rigidbody's `linear_damping`, `gravity_scale`, `angular_damping`
and `mass`, and the `motor` of its hinge.

## What leaves

`blockloom_core::motions` is all a build knows. `may_leave` refuses one where
applied values still stand and the example isn't marked `share`. `leaks` (in
`captured.rs`) looks through the finished game for bytes of any track or
document. Project ZIPs leave out `references/`.

A value somebody copied by hand to another actor or project can't be told from
any other number.

## Not here yet

- Friction, rolling, ropes, two props at once, soft bodies.
- Recordings of the player's own hand, or video.
- Ranges that hold for more than one step rate or floor: each needs a match.

## The sample

Motion yard (`physics/sample/motion_yard.rs`) has a ball and a sign that are set
up dully, and three examples: the ball, the sign with a trial that has a known
weight on it, and the same sign without one, which can't be settled.
`res/samples/motion-yard/make.py` made them with the runtime itself and holds
what they were made with. `--match` matches them again and prints how near it
came. That they come from the same solver makes them an easy case. The tests add
trials worked out by the book (`blockloom-app/tests/motions.rs`).
