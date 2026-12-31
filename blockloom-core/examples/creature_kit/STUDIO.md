# Creature authoring in Studio

Use the Studio built from this checkout. Keep the matching player beside
it. Extract [the editable examples](Studio%20projects.zip) to a writable
folder. The Projects screen, Tools menu and command palette open the
editor. No plugin, command line or generated input is needed to
author a family.

Watch [Bellroot from a blank project through Play](evidence/studio/bellroot.mp4),
[adding its surfaces](evidence/studio/bellroot-edit.mp4),
[editing the keywing](evidence/studio/keywing-edit.mp4) or
[changing the action](evidence/studio/bellroot-store.mp4). These are
recordings of the desktop application using a private project library.

## Build Bellroot from scratch

1. In Projects choose **Creature kit**. Type Bellroot and click **Add
   anchor**. Name the anchor Holdfast. Choose **Above** and name this
   plate Stalk. Lock **Mark and ink** for the stalk.
2. With Stalk selected, add **Left**. Name the plate West frond. It has
   a Pulse joint. Decrease its travel to 8 px. Lock **Mark and ink**,
   then **Mirror**. Name the new plate East frond. Mirroring copies the
   starting traits, flips the socket and gives the copy a new ID.
3. Select Stalk and add **Eye**. Name it Iris. Select Stalk again and
   add **Grip**. Name it Pollen lift. Keep Reach, choose Twin and lock
   its mark. Select each frond in turn and add a plate **Above**.
   Name these West bell and East bell. Use **Far** to check the preview.
4. Choose **Interaction**, then **Lift** and **Hold Space**. The eye has
   a range, the grip needs contact and the anchor needs support. Test
   a refusal by reducing Opening six times. Inspect the conflict under
   the preview. In **Variation**, select only West frond and regenerate
   with seed 25. The opening still obstructs the stroke. **Try up to 8
   more** checks the next eight seeds in order and offers the first
   fitting graph. It keeps the rejection if none fits. Reject it, then
   **Undo** six times to restore the opening.
5. **Review project** works directly with the authored design. **Accept
   and save** opens an editable project. Press F5 to play. Use **M** to
   shift the seed before pickup. Hold **Space** until the grip has it.
   **B** moves the shutter and **D** moves the support. Restore both,
   then hold **W** until the beacon lights. **U** leaves after a save.
   **R** brings the same individual and seed back. A delivered seed
   stays delivered. Stop with Shift+F5.
6. Reopen **Creature kit**. On Variation, select West frond. Enter 25,
   choose **Regenerate selection**, compare **Original** and **Proposal**,
   then **Use variant** or **Reject**. Undo and redo are local to the
   draft. Review checks the saved source revision again before
   publishing. If the source has changed, reopen the editor on the
   current project. Each accepted review makes a separate project.
   Seed 25 on the supplied Bellroot changes only the selected frond
   in [this comparison](RESULTS.md#what-changed-in-the-recording).
   A family created from scratch has its own ID and may draw differently.
7. For a different interaction try **Store** and **Tap F** in another
   revision. Tap **F** to call, then hold **S** to retract the seed
   into a nest. The upper beacon input cannot do this job. **B** now
   takes the nest away or restores it. **Display** animates without
   a pickup.

The graph editor supports this class of planar anchored mechanisms,
including branched plates, one sensing eye and a sliding grip. It emits
ordinary actors, components, blocks, lists, HUD and playmode tests.
It does not infer an arbitrary new action from a part name. The graph
preview is a sketch. Contact and ownership are tested in Play.
Graph rebuilds construct the encounter again. Custom blocks and scenery
on the old project stay there. A surface-only edit instead uses the
current saved scene and replaces the chosen looks and matching colliders.

## Paint an existing part

Open a saved creature. Use **Creature surfaces** in the command palette.
For a graph plate select **Add surface**. **Shape** edits layers and
cross sections. Adjust the two radii, centre, span and height, or add
another overlapping layer. **Layer bends** controls one tip's displacement
and range. Lock a bend to leave it fixed. **Material** assigns a region,
brush, base and edge color, roughness and texture scale. Layers can
share a region. **Marking** edits a local polygon and ink. **Mask** and
**Silhouette** isolate the stencil and outline. The side view is a proof
of the drawing. Check depth, both sides and lighting in Play.

In Keywing cliff start on the wing. Lock the cream marking. Increase
Span from 100 to 105 percent. On the first primary choose **Layer
bends**, then **Lock bend**. Enter seed 25, choose **New detail**,
compare **Before** and **Proposed**, and use **Keep**. Inspect the
difference on both wings. Try the same steps on the crawler's Mantle.
The unchanged marking is measured in local units. A size or bend that
puts it off the part is rejected on review. A protected shape can still
be intentionally edited by hand after unlocking it.

The artist places every layer, pivot, joint, contact, material region,
stencil, sense and action. A detail draw varies directional brush
samples and the enabled tip offsets. An unlocked marking can change.
A size draw changes the local dimensions within the permitted range.
Neither draw adds a new anatomy or edits unrelated roles. In the
separate graph tool, part size, pulse travel, ink and pattern can vary.
Draws use the current draft as their base. Reuse the same family ID,
source revision, selection, locks and seed for replay. Two hand-built
families with the same display name have different IDs.

## Use one approved part in another system

From Projects choose **Creature kit**, enter a name and use **Single part**.
Choose Body, Support, Limb or Contact, a medium and diameter. **Shape this
part** opens the same editor. Review the part and copy its look reference.

**Fit** sets the exact width, height and depth, since a body wears a part only at its own
size. It can make the right side of a body, allow stretching between limits you choose,
and add, rename or remove more parts. All of them are saved in one look. Give each part its
use when you add it, because that can't change later. Review shows the checked size of the
selected part and what an older look had that this one doesn't.
See [Wearing a kit look](../../../docs/creature-wearing.md).
[Marsh shoe](interop/README.md) is a working 140 mm example. See
[stable references](../../../docs/creature-references.md) and the
[515 handoff](../../../docs/creature-515-handoff.md) before using it on
a living part.

## Open the habitat projects

Open the folder's `project.blockloom` with Studio and press F5.
For the keywings let the bird collect the key. Its crest fans during
the call. Hold Space before pickup to hide the target, press M early to
move the target, or press B on approach or early in the carry to raise
the sill. After the load reaches the sill the shutter is locked. Reopen
Play to retry. The crawler and wader travel automatically. Space pauses
the pair and Left runs the stride backward.

Smooth, grid and paper share role paths and a task. Their cross sections,
wing construction and contact pads are separate. The grid book bakes
an exposed-face mesh and a signed lattice suitable for the optional
provider test. The playable grid is a normal actor project. The stock
VOXEL plugin has no joint endpoint for an ordinary actor in that test.
The paper book draws real sprites with overlapping ink and 2D physics.
A paper body has no 3D turntable.

The separate [automation guide](RUNS.md) covers building, generating
the authored habitats, reproducible trials, packaging and captures.
[Measured results](RESULTS.md) distinguish authored controls, offline
admission, native encounters and unsupported targets.
