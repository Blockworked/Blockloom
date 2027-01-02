# Star systems

Planets go round as their author wrote, along circles that never change. A
star system moves them by their own gravity instead: a star, planets, moons
and whatever else you put in pull on each other, cast shadows on each other
and can be changed while the game runs. The sky, the ground, the light and
your blocks all show one moment of it.

Try **Star system** in the New project list. A moon covers the whole sun over
the landing a minute in, and a pod flies to that moon and back: hold Space to
take off and E until it is over the moon's pad, then C to land. J saves.

It is off unless you make one. A project without one, and one where it is
turned off, runs as it always did.

## Make one

1. Make your planets first, in [Planets](planets.md).
2. Open **Star system** from the bottom tab strip or the command palette, and
   press **New star system**. It puts a star in, with your first planet round
   it and the others as its moons.
3. Pick a body in the list and change its numbers. Each change is one undo
   step, and the orbits in the picture are worked out again.

A body with ground is a planet of the project, as large as it is there. Any
other body is a plain ball: a distant moon, a station, a rock. A scene stands
on one planet; the other planets in it stand in its sky.

| Number | What it is |
| --- | --- |
| **Mass** | Kilograms. Says how hard it pulls. Large numbers go as `5.9e17` |
| **Radius** | Metres |
| **Motion at the start** | An orbit round another body, or a place and a speed |
| **Turning** | Seconds to one turn, and how far its north leans |
| **It is a star** | Watts it shines with, and the heat that colors it |
| **Its life** | Rows of age, power, radius and heat, as you write them |
| **Others raise a tide in it** | Slows its turning, warms it and moves orbits |
| **It has a climate** | Warmth in bands from south to north, with ice |

Under the numbers stands what they come to: how hard the body pulls where you
stand on it, how fast one has to go to leave it, and how long once round takes.

## Look ahead

The picture shows where everybody goes from the start if nobody does
anything, seen from above, with a length to read it by. Each dot is where a
body is at the moment the scene shows, or in the running game, and the one you
picked has a ring. **Seen from** puts one body in the middle, which is how a
moon's path looks like one, and a star further out than the picture is named at
its edge. It looks one orbit ahead until you type another time. Under it stand
the next eclipses each light post sees. A body that takes less than a
thousandth of the light is no eclipse. All of that is a **forecast**: it
changes nothing, and it is thrown away when you change the system.

**Show the scene at** has the scene view stand at a moment you pick, sun, moon
and shadows included. Press Play and the game still begins at the start.

## While it plays

The panel then has buttons to hold time, to let it run 10, 60, 600 or 3600
times as fast, and to let a second or a minute go by. **Mass now** and **Power
now** change this run and not the project. What the panel says is always
marked: **Running game**, **Held**, **Stands still** with the reason,
**Forecast**, or **Unknown**.

Time never skips. When a step asks for more than it can work out, time goes
slower and the panel says how fast it got to. When two bodies meet, the system
stands still at that moment, or the smaller one goes into the larger one,
whichever you picked under **The whole system**. That second choice is an idea
of a collision and no model of what rock does: the heat of it is on the books
and warms no climate, and a star that is swallowed shines no more. Nobody can
swallow a planet you can stand on.

A run goes on next time from where it was, in the same save slot, and at the
system's own speed however fast it went before. Change the system in the editor
and the next Play starts it over and says so in the panel.

## Gravity

Each body pulls by its mass and nothing else, so the Gravity numbers in
Planets are left alone while a system runs. Walking and jumping go by the
ground you stand on. Loose things also feel the other bodies and the turning
of the ground, which is what makes a thrown rock go round a small moon. That
part is there only while the system runs at 1 times: at 60 times a flight
would have to go 60 times as fast too.

## Fly from one to the other

Every scene stands still on its own body. To fly on, give whoever comes along
the **Persist** component and use **fly on in scene** somewhere on the way.
They come out at the same place between the stars and as fast as they went,
so nothing jumps. The sample's pod does it 5 km from its moon. Blocks say when,
and how a ship steers is up to your game.

Do it before you are 8 km out from the scene's origin: positions get coarse
far from it.

## Light, climate and the living world

Light falls off with distance, other bodies stand in it, and the sky, the sea
and the ground go dark where a shadow falls. A **light post** is a place whose
light is added up, second by second, with every eclipse and every change of
the star in it. With a climate, its planet warms, freezes and thaws by it.

**Tell a living region** hands that to the [living world](living-world.md):
once a beat, a region's fields get the joules a square metre got, the warmth
and how much was kept off. The living world's clock then goes by the system's
time, so crops grow at 600 times as they do at 1, wherever the player is.

## Blocks

| Block | What it does |
| --- | --- |
| **run the star system at _ times** | 1 to 100000 |
| **pause / resume / start over the star system** | |
| **let _ seconds of the star system go by** | As fast as it can be worked out |
| **set mass / power of body _ to _** | For this run |
| **push body _ by _ _ _** | Metres a second |
| **take body _ out** | |
| **fly on in scene _** | See above |
| **seconds, speed, state, last event of the star system** | |
| **mass, radius, power, warmth, distance, speed towards here of body _** | |
| **x / y / z of body _**, **speed x / y / z of body _** | In this scene |
| **light / share of the sun / share kept off at _** | Watts a square metre, and 0 to 1. On the ground it is what level ground gets, high over it what faces the star gets. At night nothing is kept off |
| **warmth at _** | Degrees Celsius by latitude |

## In another project

**Save to a file** writes a `.blocksystem` file, and **Bring one in** reads it.
The bodies with ground need planets with the same ids, which a `.blockplanet`
file keeps.

## Multiplayer

Everybody sees the host's system. Guests are sent where bodies are, what they
weigh and how they shine, and never work it out themselves. A game for several
players has up to 32 bodies.

## Limits

- Up to 128 bodies. Three take a tenth of a millisecond a step at 60 times.
- The picture shows the 32 largest bodies without ground, and the light of the
  brightest star. Climate and light posts count every star.
- Up to 3 bodies shade one planet at once.
- A project with a star system needs this version of Blockloom or a newer one.
  Older ones refuse it and leave the files as they are. Take the system out
  and save, and they open it again.
- It is not made for other people's stars: sizes, masses and times are a
  game's. The sums are the real ones.
