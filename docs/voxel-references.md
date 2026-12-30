# World from a reference

Show VOXEL the land you want and it turns a worldgen graph's numbers
until that graph makes land like it. The result is an ordinary `.blockgen`
file. Open it in the node editor, change it and play it like any other.
The search is a fixed calculation on your computer. It uses no AI service,
and a game made with the result carries nothing of it.

Open **Plugins > Panels > World from a reference**. It needs a trusted
VOXEL runtime and a stopped game.

## Add an example

**Add an example** keeps what you show it in
`references/<name>.blockref`, beside `assets`. Builds copy only `assets`,
so an example never ships. A project archive leaves it out too.

| From | What it reads |
| --- | --- |
| World | Part of this project's world as it is built, hand edits included. Trees are looked through to the ground. Name stamps under **Stamps** to have them found where they stand. |
| Graph | Land another graph grows on a seed. |
| Heights | A height picture, brighter is higher. Give the height of black and white, or only the relief between them when the picture shows a shape and no level. |
| Map | A map in flat colors with a legend. Add a height picture of the same place if you have one. |
| View | A drawing or photo from the ground. It gives the skyline and the share of each ground color. |

Put pictures in the project's `references` folder first. A color that the
legend doesn't name counts as unknown, not as missing. The answer lists
what was read, what is unknown and what was taken for granted, such as
how wide the picture is in blocks. One view can't tell how big anything
in it is, so a match from a view alone says that its numbers are open.

## Match it

**Match examples** tries graphs against your examples.

1. Add an example and leave **Use** on Fit. Use Stamps to take only the
   way its stamps are placed, so a village from one place can go onto land
   like another. Use Check for land that is only compared. With no Check example a third of
   each Fit example is held back for that.
2. Choose a **Start**. File turns the numbers of a graph you have. Its
   parameters turn within their own ranges. A graph with none has its
   numbers found, and the answer says that their ranges are a guess. Any
   tries six stock kinds: hills, peaks, ridges, mesas, isles and dunes.
   **Numbers to leave alone** takes parameter names or places in the file.
3. Add **Rules to keep** if some land won't do. A rule can ask for a
   block's or water's share of an area, a range of ground heights, a count
   of props, a dry flat spot, a way on foot or a box nothing grows into.
4. Add **Places built by hand** to level the ground under them. The graph
   gets ordinary nodes that ease the land to each floor, and props stay
   off it.
5. Add **Roads drawn by hand** for a road, track or river bed with a course
   of its own. The land comes to it along its whole length, stamps and props
   stay off it, and the same check runs on every seed. Its points can be
   those of a corridor in the scene.
6. Choose **Preview**. The picture shows the example, the match on the
   world's seed and on one more, then other matches. Read the lines under
   it and choose **Create file**.

The new graph goes to `assets/worlds/<name>.blockgen`, and what you asked
to `references/<name>.blockmatch`. **Repeat an earlier match** takes that
second file and gives the same answer again. Neither overwrites a file.
Your starting graph stays as it is. In the new one only the turned numbers,
added stamp rules and kept places differ, so your names, notes and layout
are still there. Choose it under the world's graph file to play it.

## Read the answer

A score of 1 means the match is as far from the example as another seed
of the same land would be. The lines give one for the seeds that weren't
fitted on, one for each part, such as steepness or ground cover, one for
the land held back and one for the graph before fitting.

A rule reads as kept, BROKEN or UNKNOWN. Broken names the seed and the
place that shows it. Unknown means that nobody could look, for example at
an area larger than the check reads, and it never counts as kept. While a
rule you marked **Must** is broken or unknown there is no file to create.
A rule set to every seed is checked on the world's seed and eight more. It
is not a proof for all seeds. A route is walked the way a game
character finds its way over blocks, up to 192 blocks.

"The examples don't settle" lists numbers that could be almost anything.
A height picture can't tell how many trees there are. Those keep the
value they had unless that made the match worse. The record gives a range
for each other number. In the benchmark that range held the true number
eight times in ten.

Stamps found three times or more in an example get a rule of their own:
how far apart they are, how evenly spread, on which ground, which way they
face and how deep they are set. Their old positions aren't copied. Fewer
than three get a note and no rule. A stamp that is too big for a prop, cuts
out air or sits below the ground becomes a structure, which needs a
version 2 graph.

## Limits

- A graph repeats in every direction. It can't hold a slope that runs
  across the whole example, a certain coastline or a certain summit.
- Fitting looks at the ground from above. Caves, overhangs and stacked
  surfaces in an example aren't matched, though a graph that has them
  keeps them.
- The course of a road or river in an example isn't inferred. Draw it under
  **Roads drawn by hand**.
- A view assumes an ordinary lens. Set its width in degrees and the
  horizon by hand.
- Only editors on Linux, Windows and macOS can match. A finished graph
  plays wherever VOXEL does.

## Check it yourself

```sh
cargo test --locked -p blockloom-voxel --lib reference::
cargo test --locked -p blockloom-voxel --test reference
cargo test --release --locked -p blockloom-voxel --lib -- reference::bench --ignored --nocapture
```

The last one makes hidden worlds, shows the fitting 160 by 160 blocks of
each and scores the result on other seeds with measures the fitting never
uses. `hidden_worlds` holds the 20 it was tried on while it was written,
`drawn_worlds` 20 more drawn by dice and `numbers_come_back` land made by
the stock kinds with known numbers. Each compares the fit with the plain
start and with random tries at the same cost.

[The sample](../plugins/voxel/samples/reference-land/README.md) goes from
two pictures to a game and back.
