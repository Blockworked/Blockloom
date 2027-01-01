# Motion from an example

Show Blockloom how a prop should bounce, slide, swing or spring back, and it
works out the ordinary physics settings that bring it there. You see the game itself play them beside
your example, with how far off they are, before anything changes. Then you
apply them or turn them down.

It isn't a way to find out what something is made of. A match is a match with
your trials, in this scene and at this step rate, and no more.

Open the **Motion** panel (View > Motion). New project > **Motion yard** has a
ball and a sign to try it on, each with an example that is ready to match. None
of this needs the sample: any prop of yours in any project will do.

| It shows | The prop needs | Looked for | If you ask |
| --- | --- | --- | --- |
| How high it is | a Collider | Bounciness, Drag | Gravity |
| How far it slides | a Collider, and something to slide on | Friction | Drag |
| How far it turns | a Hinge | Spring back, Hold back | Mass, Rest place, Angular drag |
| How far out it is | a Slider or Spring | Spring back, Hold back | Mass, Rest place, Drag |

Something that swings or springs and hits something, like a lantern beside a
post, has Bounciness looked for as well, once a trial shows a hit.

## Make an example

Select an actor with a Dynamic Rigidbody and press **New example**. What holds it
says what it shows, and you can pick another under **It shows**.

An example has trials: the same prop, let go in different ways. There are four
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
radians, and something that slides or springs has `out`. `landed` is 1 where it landed, 0 where it didn't, and empty where
nobody looked. A line that is missing wasn't seen, and nothing is made up for
it. Add `# capped` when it was cut off while it still moved.

What a file says of its unit and rate stands, and Blockloom guesses neither.

- **Add a clip** follows the prop through footage of your own. See below.

Record plays the scene with nobody at the controls. What you do yourself while
you play isn't recorded.

### From a clip

A clip is a video, a moving GIF, or one of a row of pictures in a folder. It has
to be yours to use, from a camera that stood still, with the prop going flat
across its view. Videos are taken apart by `ffmpeg` and `ffprobe` on your
computer (or in the folder `BLOCKLOOM_FFMPEG` names). Without them, bring in the
pictures or a GIF.

1. Go to a picture it is still held in, not long before it is let go, and press
   **This one** beside **Starts in picture**. Tick **Held still at first**. When it
   is let go is told from how it moves then. Do the same for where it ends. If the pictures were
   slowed down, write how many a second there were when it was filmed.
2. Pick **Mark** and click something on the prop that is easy to tell from what
   is around it, like a window or a label. Half as wide says how much of it is
   looked for.
3. Something that turns needs its **Pivot**. If the mark isn't straight below
   that when the prop hangs still, write by how much. Anything else needs
   **Measure**: drag over something whose size you know, as far from the camera
   as the prop, and say how long it is. **Stands** is where the mark is when the
   prop stands as it does in the scene.
4. Press **Follow the mark**. It is drawn over the footage, and the strip below
   shows the pictures it was seen in.
5. Where it wanders off, click it again in that picture. Where something hides
   it, pick **Hide** and drag a box over that. What isn't seen isn't made up.
6. Hits are told from where it turns back sharply. Say them yourself where that
   is wrong. Very gentle ones can't be told in a clip, and don't count either way.

Then it is a trial like any other. Only what the pictures show is used. It says
so, and makes no trial, when the camera moves, nothing says how large anything
is, or the mark was lost most of the time. It warns when the mark comes nearer
to its pivot and goes away again: then it is filmed at a slant, it swings toward
the camera, or the pivot is wrong. One camera sees no depth, and nothing here
can find out whether the prop kept as far from it as you say.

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

On **Match and apply**, tick the settings to look for, and from where to where.
Nothing you leave out is touched.

- **Try by hand** plays your own values from the last column.
- **Match** first reads the settings straight off the trials. If that is near
  enough, it is done. If not, it searches, by playing the prop in the real game
  a few hundred times at most.

It changes nothing in the scene. You can go on working, or press **Stop**.

The list then has the ways it could go: as it is now, by hand, read off,
searched, and any that **would do as well**. Pick one to see it beside the
example, over the footage if there is any, and on the graph. The yellow band is your example and how far off
passes: 3 cm, 3 pixels or 2 degrees, unless you say otherwise under **Off by at
most**. Landings have to come within one step.

Next to each value is how far off it could be with the trials none the wiser.
The simplest answer wins: what is there now, then yours, then what was read off,
if it does as well as the best within a tenth of what passes.

### What the numbers mean

- **Off by at most**, in metres, pixels or degrees: the farthest the game's path
  is from the example's at any moment that was seen. This decides whether it
  passes.
- **Late**, in seconds: how long after the example the game turns back. It is
  early if it is less than nothing.
- **One full swing**, in seconds, and **keeps**, in percent: how much of a swing
  is left in the next one, so how fast it dies down.
- **Hits** and **comes back**: whether it hits things in the same order, when,
  and how far it goes after each.

None of them say how near a setting is to the true one. That can only be known
where somebody made the example with settings they know. For the ball and the
sign of the sample that was done, with this same game: the ball comes out within
2 percent of the settings it was made with and the sign within 1 percent. That
is how near the settings came and not how near the motion is, and a real ball
would not do as well.

| It says | What to do |
| --- | --- |
| Matches, and holds in a trial it never saw | Apply it |
| Matches what it learned from, and was never checked | Keep a trial to check with |
| Quite different settings match just as well | See what each does when it is pushed, record the trial it asks for, or choose one yourself |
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

If it can't bounce as much as your example with Bounciness at 1, what it hits
holds it back: two surfaces make one bounce. Set how its Collider combines them
to Maximum.

## Whose it is

Nothing is worked out until you say whose example it is: yours, one somebody
allowed you to use, or made up by a program. What you record or draw here
counts as yours.

What was seen is kept in `references/motions/`. No build looks there, and it is
never in a game. The pictures of a clip also stay out of Git and out of a project
ZIP, so on another computer the trial is there and its footage isn't. The values
are in a game, and **Values from it may be in games others
get** says that they may. A build that has applied values without it is refused.

## What it can't do

- One prop at a time, and what it hangs on or hits has to stay. Not rolling,
  ropes, cloth, ragdolls, or two props that hit each other.
- A clip is from one camera that stands still. It can't tell depth, and a prop
  that swings toward the camera can't be followed.
- Something that hits again and again is hard to say ahead: a hit that comes a
  step sooner sends it back differently, in the game as on a table. The farther
  into a trial, the less a match says.
  Beside the result it says how far off the game itself goes when the prop is let
  go a little elsewhere. No other release will come nearer than that.
- The game bounces a step after a prop reached the floor. At speed that is a long
  way, 10 cm at 6 metres a second, so an ideal ball only passes if you allow more
  under **Off by at most**. It says so when that is all there is to it.
- In 2D, bounciness belongs to the physics material. Give the prop one of its
  own first.

## From the shell or an agent

`list-motions`, `create-motion`, `read-motion`, `edit-motion`, `undo-motion`,
`record-motion`, `draw-motion`, `add-motion-files`, `add-motion-clip`,
`follow-motion-clip`, `try-motion`,
`match-motion`, `motion-progress`, `stop-motion-match`, `apply-motion`,
`reject-motion`, `take-back-motion`, `check-motion`, `delete-motion`. Agents
have all but adding files or clips and deleting.
