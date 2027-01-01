# Motion from an example

Show Blockloom how a prop should bounce or swing, and it works out the ordinary
physics settings that bring it there. You see the game itself play them beside
your example, with how far off they are, before anything changes. Then you
apply them or turn them down.

It isn't a way to find out what something is made of. A match is a match with
your trials, in this scene and at this step rate, and no more.

Open the **Motion** panel (View > Motion). New project > **Motion yard** has a
ball and a sign to try it on, each with an example that is ready to match.

## Make an example

Select an actor with a Dynamic Rigidbody and press **New example**. One with a
hinge shows how far it turns, any other how high it is.

An example has trials: the same prop, let go in different ways. There are three
ways to add one.

- **Record the scene** plays it from the start, out of sight, and keeps how the
  prop moved. It doesn't matter what moved it. Put it on a cutscene track or
  move it with blocks the way it should look, record that, and then let physics
  do it.
- **Draw** puts points on the graph: where it should be, and when. Hold Shift
  and click to say where it lands.
- **Add files** takes a CSV with a heading.

```csv
# unit: metres
# rate: 60
time,height,landed
0.0000,2.250,0
0.0167,2.249,0
```

`time` is in seconds. `frame` works as well, and then somebody has to say how
many there are a second. A swing has `turn` in place of `height`, in degrees or
radians. `landed` is 1 where it landed, 0 where it didn't, and empty where
nobody looked. A line that is missing wasn't seen, and nothing is made up for
it. Add `# capped` when it was cut off while it still moved.

What a file says of its unit and rate stands, and Blockloom guesses neither.

### Keep one to check with

Set one trial to **Keep to check with**. Nothing is worked out from it. It is
played once, at the very end, and it is what tells a match that holds from one
that was only bent to fit. Let it go from higher or farther than the others.

Once you have seen how a match did in it, it can't surprise you any more. If you
change something after that, the panel says so.

### Hang a known weight on it

How a sign swings says how its spring, its hold back and its weight go together,
and not how heavy it is: twice as heavy with twice the spring swings the same.
To find out the weight, add a trial with something of known mass hung on it, and
fill in **Weight** and where it hung.

## Match it

On **Match and apply**, tick the settings to look for. For a bounce that is
Bounciness and Drag, and Gravity if you ask for it. For a swing it is Spring
back and Hold back, and Mass, Rest angle and Angular drag if you ask for them.

- **Try by hand** plays your own values from the last column.
- **Match** first reads the settings straight off the trials. If that is near
  enough, it is done. If not, it searches, by playing the prop in the real game
  a few hundred times at most.

It changes nothing in the scene. You can go on working, or press **Stop**.

The list then has the ways it could go: as it is now, by hand, read off,
searched, and any that **would do as well**. Pick one to see it on the graph and
as a little prop beside it. The yellow band is your example and how far off
passes: 3 cm, 3 pixels or 2 degrees, unless you say otherwise under **Off by at
most**. Landings have to come within one step.

Next to each value is how far off it could be with the trials none the wiser.

| It says | What to do |
| --- | --- |
| Matches, and holds in a trial it never saw | Apply it |
| Matches what it learned from, and was never checked | Keep a trial to check with |
| Quite different settings match just as well | Record the trial it asks for, or choose one yourself |
| These trials leave part of it open | Record one that shows it. A ball that never lands says nothing of how it bounces |
| Matches what it learned from, and fails the check trial | See where it goes wrong. Something else may be at work |
| Nothing in reach moves like the example | Look for something in its way, or a trial of another prop |

## Apply it or not

**What would change** lists every field. **Apply** plays it once more from a
saved copy and puts those fields in, and no others, as one step to undo. They
are ordinary settings you can change by hand.

Only a match that holds in a kept trial can be applied just like that. Anything
else takes **Apply as my own choice**, and the example remembers that it was.

If the scene or the example changed since the match, it is refused: match again.
That goes for the step rate too. What was matched at 60 steps a second isn't
known to hold at 50, and trials at 60 a second can't be used there at all.

**Reject** drops the match. **Put back what was there** takes applied values out
again, also after the project was closed. **Play it again** holds the prop as it
is now against its trials, for after you moved the floor.

## Whose it is

Nothing is worked out until you say whose example it is: yours, one somebody
allowed you to use, or made up by a program. What you record or draw here
counts as yours.

What was seen is kept in `references/motions/`. No build looks there, and it is
never in a game. The values are, and **Values from it may be in games others
get** says that they may. A build that has applied values without it is refused.

## What it can't do

- One prop at a time, falling and bouncing or swinging on a hinge that hangs on
  something that stays. Not friction, rolling, ropes, cloth or ragdolls.
- It doesn't watch videos.
- In 2D, bounciness belongs to the physics material. Give the prop one of its
  own first.

## From the shell or an agent

`list-motions`, `create-motion`, `read-motion`, `edit-motion`, `undo-motion`,
`record-motion`, `draw-motion`, `add-motion-files`, `try-motion`,
`match-motion`, `motion-progress`, `stop-motion-match`, `apply-motion`,
`reject-motion`, `take-back-motion`, `check-motion`, `delete-motion`. Agents
have all but adding files and deleting.
