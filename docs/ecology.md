# What grows where

A terrain's scatter and grass layers can follow rules about what is around
them: ferns under trees, flowers out of the wind behind a boulder, moss along a
log, driftwood where the tide left it, plants worn down beside a path. Open
**Ecology** from the bottom tab strip or the command palette with a terrain
selected, or press **Ecology** at the foot of its inspector.

`examples/coastal-trail` is a whole walk made this way. Open the folder as a
project.

## Layers and their order

The list on the left is the order things grow in: every scatter layer from the
top, then grass. A rule may look at any scatter layer above its own. Move a
layer with the arrows on its row. If a rule looks at a layer that comes later,
or at something that isn't there, the row shows a dot and the rule says what to
change. Such a rule is skipped. It never empties the layer.

Name layers alike and a rule can follow all of them: `Trees*` is `Trees:
leaning` and `Trees: low` together.

## Rules

Pick a layer, choose a kind of rule and press **Add a rule**:

| Kind | What it starts as |
| --- | --- |
| Sheltered behind | Nearly all of it on the side of a thing the wind doesn't reach |
| Under | Only from half a metre to four metres from a thing |
| Clustered round | Nearly all of it right up against a thing, along its whole length |
| Keep off | Nothing inside a thing |
| Left by the tide | Only in a band of height over the water |
| Worn down beside | Nothing on a paint layer, then thinner and shorter beside it |
| Out of the wind | Only where the land upwind shelters it |
| Where a mask is painted | Only on a mask, as thick as it was painted |

Press a rule to open its settings. Distances run from the **edge** of a thing,
so a wide boulder and a small one shelter alike. **From** and **To** are where
it applies in full, and **Fades over** is how softly it ends past that.

What a rule does is one of these:

- **Grow only there** thins everything outside the range. *How strictly* 1
  leaves nothing there.
- **Grow more there** and **Grow less there** change the chance inside it.
- **Grow there all the same** brings it back up inside the range, whatever the
  rules above left. Use it to add a second place a layer may grow.
- **Change size there** leaves the numbers alone.

Rules run from the top, and each sees what the ones above it left. So let the
rules that add come first and the ones that clear come last. Holes, masks that
keep clear, slope, altitude and **Avoid actors** have the last word.

A rule never moves anything. Each spot keeps its place, its size and its luck
from the layer's seed, and a rule only changes how lucky it has to be. Turn
**Rules on** off at the top to see the same seed without any of them.

## Masks

A mask is an area you paint. **Add a mask**, then press its pencil: the scene
view takes up the brush with that mask as its target. A rule can follow it, or
tick **Keep clear** and nothing at all grows there.

## Why here?

Press **Ask why here** and click the ground. Every layer's row shows whether
something stands at its nearest spot. The picked layer tells the whole story:
its chance at the start, what each rule measured and what it left, what the
spot drew, and which step decided it. Press a step to open that rule. In the
scene the spot is marked, with lines to the things its rules measured to.

From the shell or an agent the same is `ecology-report`, `explain-terrain` and
`edit-ecology`.

## Models

A scatter layer takes three models: the full one, a lighter one for the middle
distance, and a far one. The far one can be a picture on crossed cards or a
light model. Give a log its **Length**, and it lies along its model's X, is
solid from end to end and is measured along all of it.

## What it costs

Land is placed in squares of 32 metres. An edit places again only the squares
it can reach, at most 64 metres away, and draws only those again. Patches are
drawn within each layer's cull distance, so a small cull distance on small
things is what keeps a large place quick.

Positions come from the scene as it was saved. A game that moves a boulder
while it runs moves no plants.
