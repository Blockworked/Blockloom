# Texture sets

A texture set is the maps of one real surface: color, normal, roughness, metal,
occlusion. Blockloom turns a folder of them into a material you can put on
anything, and makes it again when the maps change. You need no other program,
and no packing of channels by hand.

Open the **Texture sets** panel, or pick an object and press **Texture set** in
its Inspector. New project > **Material inspection** has sets that are done.

## Make one

1. Press **Pick a folder** or **Pick maps**, or drop the files on the panel. A
   folder can hold many sets. Pick one in the list at the top.
2. Look over what each map is used for. The names decide at first. Change any
   map, any channel, and whether white means smooth, rough, metal or hollow.
3. Say how big one picture is on the real surface, in metres. Files rarely say,
   so it starts as a guess of one metre until you change it.
4. Look at it on a ball, on a flat piece, and with **Show on** on the object you
   picked, in the Scene view. Turn single maps off to see what each one does,
   and move the light low to see relief.
5. Press **Create the material**. It is in `assets/materials`, and on the object
   if that is ticked. One undo takes all of it back.

Anything that isn't sure is asked under **Before it can be made**: a normal map
that doesn't say which way its green points, a name that only hints, a picture
that looks like something else. Nothing is made until each is answered.

## What is drawn

| Map | Drawn as |
| --- | --- |
| Base color | sRGB color, multiplied by the object's own color |
| Normal, OpenGL or DirectX | Relief. DirectX has its green turned once |
| Roughness or gloss | How sharp highlights are. Gloss is turned round |
| Metallic | What is bare metal. No map means none of it |
| Ambient occlusion | Darker hollows in light from the sky and around, never in light from a lamp or the sun |
| Packed maps (ORM, ARM, RMA, MRA and the like) | Each channel for itself. The name gives the order, and you can change it |
| Height, emissive, opacity, specular, sheen and others | Not drawn. Kept with the project, and the panel says so |

A map you leave out changes nothing: no roughness map is the Roughness dial, no
occlusion map is none. Height isn't used to move the surface or to fake shadows
in the color.

Maps of different sizes are fine. Ones that share a texture are brought to the
larger size, and the panel says when shapes don't fit.

## How it lies on things

- **In metres, on the object**: every side has its own upright picture, which
  moves, turns and grows with the object. Right for most things.
- **In metres, on the world**: pictures run on from one object to the next.
- **By the object's own UVs**: for models that were unwrapped, and characters that bend.

## Change it later

Press **Texture set** on an object that wears the material, or the button on the
material in Assets. The panel says which of the original files changed where
they came from. **Take the new ones** brings them in and **Update the material**
makes the textures again.

What you changed by hand stays: dials on the material, a tiling you typed, an
object's own scale. So does everything that follows the material.

## Where things are

- `assets/materials/Name.blockmaterial` and `assets/materials/Name/`: the
  material and its textures. Games carry these.
- `references/textures/Name/`: copies of your files as they were. No game
  carries them, and the folder they came from can go.

Nothing outside the project is ever written to.

## What it can't do

- Loom on the web doesn't take these materials: publishing there stops and says
  so.
- Models keep the maps inside their own file. Give an object a material to use a
  set instead.
- Height doesn't move the surface, and opacity doesn't make it see-through.
- TIFF, Photoshop, Substance and DDS files aren't read. Export them as PNG or
  JPEG. Maps with more than 8 bits a channel are drawn with 8.
