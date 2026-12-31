# Captures

A capture is a real place you photographed or scanned, turned into a scene you
can play and edit. You bring in photos, depth maps or scans, say how big things
are, look at what Blockloom made of them, put right what came out wrong, and
adopt it. Each piece becomes an ordinary actor.

It all runs on your computer. No online service is asked, and nothing of it is
in the player or in a game you export but the actors you adopted.

Captures need a 3D scene. Open the **Captures** panel to work on them. New
project > **Captured workshop** and **Captured outcrop** each have one that is
done, made from drawn photos of places that don't exist.

## What to bring in

| File | What it says |
| --- | --- |
| Photos (JPEG, PNG, WebP) | Colors, and depth where a surface has a pattern |
| Depth maps (16-bit PNG, EXR, PFM) | How far everything is. Name one like its photo, with `depth` at the end |
| Scans (PLY or OBJ) | Points or a mesh from a scanner |
| Camera list (COLMAP `cameras.txt` and `images.txt`, or `transforms.json`) | Where each photo was taken from, and its lens |
| Splats (3D Gaussian PLY) | How the place looks, for the editor only |

Every photo needs a camera from a list. Blockloom doesn't work out where photos
were taken from by itself: a tool such as COLMAP does that, free and on your
own computer. A list without a scale is fine.

Take photos so that every spot is in three or more, from places well apart.
Walk round things. What no shot shows, Blockloom can't know.

## Say whose it is

Nothing is worked out until you say whose capture it is: yours, one somebody
allowed you to use, or made up. **May be in shared games** is off until you tick
it, and a build refuses a scene with a place that isn't ticked.

The raw files are copied into `references/captures/`, which no build looks at.
**Delete this capture** takes them off the disk for good, and what you adopted
stays.

## Say how big it is

Photos can't tell a room from a doll's house. If your depth maps or scans are in
metres, say you trust the files. If not:

1. Pick **Mark a spot** and click the same corner in two photos or more. Scroll
   to look closer.
2. Mark another corner, and press **Add a length I measured** on either.
3. Write what your tape said.

Add a length that is **Only to check with** too. The panel says how far off that
one comes out. Lengths that don't agree stop it, with the one that is wrong.
Tick **On level ground** at three marks if the floor comes out tilted.

## Look at what it came to

Press **Work it out**. The list has walls, floors, things and, for open land,
the ground. The picture can show it five ways:

- **How it looks**
- **What it rests on**: seen well, seen too little, shots that disagree, or your
  word
- **Its pieces**
- **What stops a body**: the colliders, which are made apart from the picture
- **Splats**, if you brought some and they look like the photos kept out

Nothing is filled in by itself. A surface nobody saw is a gap until you say what
is there.

## Put it right

Pick a piece in the list or the picture.

- Give it a name and say what it **is**. Things that can be pushed get a body.
  **Can be picked up** is for hands in VR.
- **Its shape is** a box, a post or flat when the guess from the photos is off.
- **Moved by** and **Bigger by** shift and stretch it.
- **Is part of** joins it to another piece.
- **Close what nobody saw** fills its gaps, by your word.
- **Leave it out** keeps it from the scene.
- Its surface can be made rougher or more like metal, or one plain color.

**Cut an opening** and **Add a box** are for what the shots missed. What you add
is marked as your word wherever it shows.

All of that is kept apart from the photos. Bring in more shots and work it out
again: your corrections go back on the same pieces. If a piece could be one of
two from before, the panel asks which.

## Check it

Keep a shot or two in ten to check with. Nothing is made from those, so they say
how good the rest is. The Check page holds each against what came out, tries
every opening with a body the size of your player, and names what looks wrong. **Walk through it with
real physics** does it with the game's own bodies once it is adopted, in the captured
place alone.

## Put it in the scene

The last page lists what would change. Nothing does until you press the button,
and it is one undo step.

Adopt again after more shots and only what you didn't touch is brought up to
date. An actor you moved stays there, a Material you changed stays yours, and
one you deleted stays out. Tick **Anew** to have the capture's version back.

An adopted actor has a model, a Material with the texture from the photos, and
colliders. Change any of them as on any other actor. Open land is a Terrain you
can sculpt and paint. **Use it in a machine** makes a piece a door, a plate's
weight or any other part of a [machine](machines.md).

To grow more land like it, press **Save its ground for a world graph** and match
a [world graph](worldgen.md) to that file.

## What it can't do

- Say where photos were taken from.
- See mirrors, glass, water or anything that moved between shots.
- Give depth for a plain wall from photos alone. Use a depth map there, or make
  the piece flat.
- Take the light out of a photo. Shadows on the day are in the texture.
- Tell what a thing is. It goes by shape, and a name is only a guess.
