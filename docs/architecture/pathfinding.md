# Pathfinding

How a **Pathfinder** gets somewhere over real ground, across Crossings and
aboard Moving decks. The guide for people using it is
[finding-a-way.md](../finding-a-way.md). An actor without the component is no
business of this: it walks the scene's flat map ([characters.md](characters.md))
or VOXEL's own cells, as ever.

Rules that need no world are in `blockloom-core/src/nav/`. The runtime side is
`blockloom-runtime/src/routes.rs` and the modules under it. 3D only.

## Who does what

1. Something asks for a step: a Brain, an approach, `navigate to`. That is an
   `Effect::NavigateTo`, as for anyone else.
2. `routes::plan` runs after them and before the passages. It settles each
   deck's line, gives every walker one `Step`, and spends `WORK` on searches.
3. `walk_controllers` takes the step through the walker's own controller and
   motor. Nothing here ever moves a body, but for a Teleport crossing.
4. After physics `routes::arrive` counts who stands where they were going. It is
   the only place a Pathfinder arrives, and an approach takes its word.

## The ground

`nav/ground.rs` cuts the ground into columns 0.6 of the walker's radius wide,
kept in tiles of 16 by 16. `routes/solids.rs` supplies them: it follows every
collider that isn't a trigger or a loose body, and answers with the surfaces
under a column. A `Spot` is a surface with room for the whole body, swept from
column to column, so a wide walker isn't sent through a narrow gap. There is
one `Ground` for each size of body.

A collider that comes, goes, moves or changes its shape drops only the tiles it
reaches. A route rests on tiles (`Route::over`), and is looked for again when one of
those changed. Where a voxel world hasn't loaded the ground, the answer is
`Unknown` and never `NoWay`.

## Near and far

`nav/search.rs` is the exact search, column by column. `nav/wayfinder.rs` uses it for
anywhere near. For farther it asks `nav/far.rs`, which searches **regions**: the
floors of one tile that can all be walked to from each other
(`nav/ground/regions.rs`). There is a way over the ground exactly when there is one
over the regions, and a random-world test holds the two to that. The walk
itself is then found along that line a stretch at a time, the next stretch
while the walker is still on the last.

Everything is measured by `routes/tests/measure.rs`. A field shared by everyone
with one goal isn't built. The part it would save, the search over regions, is
under a fifth of what a way takes once the ground is read.

All searches of a tick share `WORK` places, oldest first, so a crowd asks no
more of a frame than one walker does. It waits longer instead.

## Links

A Crossing, or getting on or off at a Deck stop, is a `Link` with an id of its
own (`routes/network.rs`, `Tie`) and one direction. A route names the links it
takes, and nothing guesses them again from where they end. Closing one drops
the routes through it.

## Decks

`nav/deck.rs` holds one `Board` for each deck: who waits, in the order they came,
who has a place and who is really aboard. A place is given before anyone steps
on, and is free again only once its rider is clear of the deck. Riders get on
only while the deck rests at their stop, and nobody walks where a deck goes
(`Network::closed`). Which deck a body stands on is what its motor says it stands
on, and that the deck is under its feet.

## Asking and answering

`nav/agent.rs` has the components and `Progress`, which the blocks read through
`sense::Sensors::npcs`. `NoWay` is only said when every way out was seen.

Tests: `cargo test -p blockloom-core nav`, `cargo test -p blockloom-runtime routes::`,
`cargo test -p blockloom-runtime navigation::` for voxel ground. `NAV_WORLDS=10000`
widens the random worlds. `measure_a_town` is ignored and says how to run it.
