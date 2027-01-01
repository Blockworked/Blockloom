# Planets

A scene can stand on a round world: walk over its mountains and along its
coast, jump at the pole, dig into it, and pull the view out until the whole
planet is in the picture. It is one world all the way. There is no second
globe for the view from space and no change of scene on the way there.

Try **Round worlds** in the New project list. It has a green planet with a
coast made by hand, and its small red moon to stand on.

Planets are for 3D scenes. A project without one runs as it always did.

## Make one

1. Open **Planets** from the bottom tab strip or the command palette, and
   press **New planet**.
2. Give it a name, pick what it starts as, and say how big it is. 2000 metres
   is a small world that takes about half an hour to walk round.
3. Press **Make it**. It stands in the open scene, with its ground at the
   origin, so what is there already stands on it. In a scene that stands on a
   planet already, the new one is a moon in its sky.
4. Change what you like. Every change shows at once and is one undo step.

Nothing about a planet is fixed by what it started as. The next planet is made
the same way, or with **Copy**, which gives it an id of its own.

| Tab | What is there |
| --- | --- |
| **Land** | Size, seed, seas and continents, cliffs, mountains, hills, craters |
| **Ground colors** | Shore, low, wet and dry land, rock, snow, the bed of the sea, and where snow lies |
| **Water and sky** | The sea and its waves, the air, one layer of clouds. Each can be left out |
| **Gravity and motion** | How hard it pulls and how far up, its day, what it goes round |
| **Landmarks** | What was put there by hand, one by one |
| **Look it over** | What is wrong or odd, how high it goes, and what the scene shows right now |

Lengths are metres, times seconds, angles degrees.

## Work on the ground

Pick a tool in the panel and drag over the planet in the scene view. **Size**
is how far it reaches from the middle.

- **Raise**, **Lower**, **Level** and **Soften** shape the land. Level takes
  the height where the drag began.
- **Paint** shows bare shore, low land, rock or snow.
- **Put a landmark** sets down a mountain, a ridge or headland, a sea stack, a
  level place, a bay, an island or a crater. Pick it under **Landmarks** to
  change its numbers, and **Move the chosen one** to put it elsewhere.
- **Dig** and **Fill in** work in three dimensions, so a cave or an arch is
  possible. The first dig in a place makes a **dig site** there, a block of
  ground around it. Nothing outside a dig site can be dug.
- **Stand the scene here** moves the planet, not your scene: the place you
  click comes to the scene's origin, with north ahead.

Landmarks and brush strokes lie on the planet, by latitude and longitude. They
stay when you change the seed.

## See what is going on

The buttons at the top of the panel change only what the scene view shows.

- **From orbit** takes the view out to all of the planet, and back to where it
  was.
- **Detail levels** colors the ground by how finely it is drawn.
- **Seams** draws the edges of its tiles, and in red every edge that meets
  nothing. There should be none.
- **Solid ground** shows the ground that can be stood on right now. It is made
  ahead of everybody who moves, whatever the camera does.
- **Gravity** draws which way things fall. A red dot is a place where nobody
  knows.

## Gravity

While a planet pulls, it decides which way is down and the scene's own gravity
is off. Every character, crate and wheel is pulled towards it once. Players
lean with the ground, keep their speed when up changes, and look and walk as
they do on the flat.

**Reaches up to** is where the pull ends. Above it there is none, and things
float on. That is not the same as a planet whose place nobody knows: then
everything waits where it is until somebody does.

Choose **Leave it to the scene** to keep the scene's gravity. A large planet
with the scene at its pole can do without its own.

## Blocks

Under **Planets** in the palette:

| Block | What it does |
| --- | --- |
| dig / fill | Takes ground out or puts it in, in a dig site |
| raise the ground | Lifts or lowers it in a round hill |
| pull the view out / back | Moves only the camera. The player stays and goes on playing |
| height over the ground | Metres from an actor straight down to the nearest planet |
| latitude / longitude | Where an actor is on it |
| sun height | Degrees the sun stands over the level there. Under 0 it is night |
| pull | How hard an actor is pulled |
| is the pull known? | No while a planet has no place to pull from |

Pulling the view out is a camera move. Flying there is a matter for your
game's own physics, which a planet's pull works on like on anything else.

What players dig and raise is kept with the game's save and is there the next
time. Turn that off with **Saves** on the planet's actor. Your own planet in
the project is never changed by playing.

## Day, night and moons

With a **day** of 0 the scene's sun lights the planet. With any other number
the planet turns, and its sun rises and sets, at a different time in each
place.

A second planet can go **round** the first: set what it goes round, how far
out, and how long it takes. Put it in the scene as **Sky** to see it there, or
as **Here** to have it stand still and be walked on. A scene holds up to
4 planets and stands on the first.

## In another project

**Save to a file** writes a `.blockplanet`, which is plain JSON, and **Open a
planet file** brings it in. A file from a newer Blockloom, or a broken one, is
refused and changes nothing. One with the id of a planet that is here comes in
as another planet.

## Multiplayer

The host decides. What anyone digs goes to everyone in order, and to those who
join late. Everyone sees the sun and the moons where the host has them.

## Limits

- Radius 60 to 65,536 metres. Up to 512 landmarks, 4,096 strokes and 32 dig
  sites on one planet.
- The scene counts in single precision from its origin. Up to 8 km away from
  there things are placed to within 0.6 mm, and up to 16 km to within 1.1 mm,
  which takes in all of a planet of 8 km radius. On the largest one the far
  side is off by up to 7 mm.
- The sea is drawn and not swum in. Put a Water volume where somebody should
  float.
- Navigation meshes and the Terrain component stay flat. Characters can still
  walk towards things on a planet.
- Continuous portals and cloth need one gravity everywhere, and can't share a
  scene with a planet. Checkpoint rooms and arenas can't hold one.

How it works inside is in
[the architecture notes](architecture/planets.md). Where bodies are, and how
another simulation can decide that, is in
[Where bodies are](architecture/planet-bodies.md).
