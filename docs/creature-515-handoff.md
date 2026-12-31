# How study 515 can use a creature kit

Checked against artificial-life `21e74c0489ae349b865fbc575c2499c6dfd17c34`.
The [reference guide](creature-references.md) covers editable identities.
The kit does not decide whether an individual or part exists.
[Wearing a kit look](creature-wearing.md) is newer. It replaces the fixed size, the
single side and the owner that every request needed here.

## Answers to the seven integration questions

1. **Kit identity and version.** Use `Rig.family`, a Studio UUID or the
   stable key of an authored rig. In a painted project `looks.json` records
   a [KitRef](../blockloom-core/src/creature_kit/appearance.rs) with family,
   profile and SHA-256 digest of an immutable format 1 index. Pin it
   alongside the living family's recipe version. Keep the living
   `Family.id` slug and `Version.digest` separate. Two species can wear
   one kit. A new edition can change looks without changing the recipe.
2. **Names and varying counts.** `PartRef` contains the kit family, role
   path and function. A Studio part has a monotonic `part/N` key. A named
   rig can use a key such as `sole` or `upper.tip`. A rig is fixed within
   a revision. Any number of live occurrences can refer to one slot.
   [Mount](../blockloom-core/src/creature_kit/appearance/mount.rs)
   matches a version, `PartSpec.id` and role. Omit its path to reuse it
   on repeats. Set the path to `""` for just the root, or use an exact
   path such as `leg.0l/foot.0`. Rebinding a new part at that path
   requires the new number. Never key a lineage by an actor ID.
3. **Removal and return.** One slot is one ordinary model or sprite.
   Remove its actor with the existing 515 operation. Resolve just that
   slot again on attachment. The paint is in the approved file. No mesh
   cutting, partial growth or body-wide rebake is needed. 515 still
   decides when a changed stance requires a rebuild. The same keys also
   work after that rebuild. There is no gradual tissue or wound shader.
4. **Numeric traits.** `TraitRef::dimension` and `surface_range` return
   min, max, value, unit and lock. Socket width and height use 20 to 160
   pixels, offset uses -120 to 120, pulse uses 4 to 12. Span and height
   use 65 to 150 percent. Brush pitch uses 4 to 160 tenths of a cm, or
   equivalent drawing units on paper. Propose one supplied value with
   `propose_dimension` or `propose_surface`. These make editable proposals,
   still subject to clearance, review and the base revision check.
   Markings, materials, colors, shapes, behavior and seed are not scalar
   genes. Map gene IDs to trait keys explicitly. Only 515 should sample,
   inherit or store alleles. Select an approved edition for a look at
   runtime. Never run proposal generation when opening a save.
5. **State.** No per-individual record here. Store any choice of edition
   with the version or individual in 515. `Occurrence` is an ephemeral
   input. A prepared result is consumed once against fresh family,
   version, individual, body revision, spec, role, path, number, size and
   mount. Commit it in the same world transaction. The kit owns no
   clock, ancestry, inventory or delivery log. A playable example has
   ordinary game-specific save variables independent of this interface.
6. **Determinism.** Named draws use a defined hash and key. The same
   stored index and GLB or PNG bytes can be verified on another machine
   without re-evaluating floats. The digest excludes actor IDs and scene
   names and covers the authored surfaces, locks, slots, sockets and
   visual file hashes. Rebuilding with floating-point geometry, another
   toolchain or another encoder is not a bit-identical cross-platform
   guarantee. Keep referenced editions and files in shipped content.
   Late guests should use 515's normal finished visual and the same
   approved files. No cross-platform or late-guest joint run is claimed.
7. **Numbers and names.** This branch keeps pack 11 and protocol 55 and
   takes no panel ID. 515's pack 12, protocol 56 and
   `PanelId::Creatures` remain available. 530 uses
   `editor.creatureKit`, `editor.creatureSurfaces`,
   `creature_kit_{status,preview,cancel,apply}` and
   `creature_kit_review`. Source lives in
   `blockloom-core/src/creature_kit{.rs,/}`,
   `blockloom-app/src/commands/creature_kit.rs` and
   `blockloom-gpui/src/creature_kit{.rs,/}`. See the overlap list below.

## Where to connect

For one fixed-size spec today, import a hidden scene actor with **only**
its approved visual and set `PartSpec.look` to that template's ID. Let
`Making::dress` copy its visual. Do not copy the template's physics,
behavior, joint, scene transform or ID onto the moving part. The 515
solid, constraint, pose and movement remain authoritative. The template
lookup on this revision only receives a string. It cannot select a
different size or appearance for each individual, and the saved recipe
does not pin an index by itself.

A per-occurrence adapter belongs at 515's `Making` and `Bodies::change`
boundary. Pass the committed version's mount and current occurrence to
`Edition::open`, `prepare` and `Prepared::take`. Cache the verified index
by its complete key. On a stale result, discard it. On a missing file,
unmapped slot or wrong size, report the reason and let 515 use its plain
solid. The checked adapter accepts centred 3D models within 1 mm on
each axis. The size check concerns bounds only. Match the consumer's
collision shape during review. A paper sprite is not a physical limb.
No changes are needed to `Effect::Arrive` for the one-model case.
To support individuals with different sizes, select authored sizes or
prebake reviewed editions in the editor. Do not stretch a runtime texture.

The [Studio fixture](../blockloom-core/examples/creature_kit/interop/README.md)
has a 140 mm envelope and a protected cream diamond. Choose Creature kit,
Support, Smooth, 140 mm and Shape this part. Use Marking, Add marking
and Lock marking. After review choose Copy look reference. The saved
reference for this fixture is

```json
{
  "kit": {
    "family": "e384d370462749348699c2c78baeaec3",
    "profile": "Smooth",
    "digest": "83e2edd00affe515437d577b0f8db25ab3cd3492d2b8551241c0760f2b683da6"
  },
  "part": {
    "family": "e384d370462749348699c2c78baeaec3",
    "path": "part/1",
    "function": "Support"
  }
}
```

The alternate hand-authored book `sole.json` has an ochre chevron,
a named slot `sole`, function `Support` and family `shore.moss_shoe`.
The living side names `mossback`, `mossback_1`,
`foot`, `Foot` and `leg.0l/foot.0`. Both feet can use the same file.
The age of the foot is irrelevant to the key.

## Shared files for a later integration

Both branches add modules in `blockloom-core/src/lib.rs`. Keep both
exports. In `blockloom-app/src` combine registrations in `commands.rs`,
`dispatch.rs`, `shell.rs`, `state.rs`, `lib.rs` and `build_jobs.rs`.
In `blockloom-gpui/src` check `backend.rs`, `commands.rs`, `main.rs` and
`workspace/docking.rs`. Preserve 515's Creatures panel. The Studio kit
is a modal editor, so the panel can open it for a visual revision
without changing panel ownership. Keep the genetic and survival review
in 515. Direct the visible asset comparison to the kit.
No merge was performed.

### Exact intersections on the supplied revisions

I compared 515's 83 paths from `30e533ca` with the kit edits from
`9717fa24`. The 19 intervening commits on local master changed none of
those 83 paths. I checked the 11 common blobs against their Git object
IDs and compared their line ranges on the common base. Two insertions
coincide. Keep the following adjacent declarations, in this order.

| Common file | After base line | Keep both |
| --- | ---: | --- |
| `blockloom-core/src/lib.rs` | 59 | `pub mod creature;` then `pub mod creature_kit;` |
| `blockloom-app/src/commands.rs` | 56 | `pub(crate) mod creature_kit;` then `pub(crate) mod creatures;` |

The other nine have disjoint edit ranges. In GPUI check the nearby
`PanelReply::CreatureKit` and `PanelReply::Creatures` handlers and keep
`sync_creatures_run`. One handler must reach the current modal and the
other the live panel. Disjoint source edits alone give no compile or
runtime guarantee. With both commits available locally, reproduce the
comparison from the kit root with
`python3 blockloom-core/examples/creature_kit/interop/compare.py /path/to/515`.

Before shipping a combined build check old plain games and 515 saves,
an unavailable pinned edition, changing repeat counts, wrong part
numbers, reattachment, a late join and the supported export targets.
Exercise both editors, the 515 family revision checks and the two
separate adoption actions. Keep the previous color and template inputs
readable. A typed look field on the living side would be an optional
addition to a versioned recipe. Agree on migration and its digest before
changing the stored fields. Reserve any further pack or protocol number
only when that change needs one.

### Follow-up on the newer 515 tip

After the supplied note, artificial-life advanced to
`9b9d0ddcdf7c5bfce8b2c03c631663841a39f0a6`, including published master
`81f043bf5f9facbef043d1ddb1b1f1c3dad1389a`. The kit worktree stays on
Ethan's requested local base. I compared the two newer trees against
`30e533ca` again. I checked the contents using each published blob ID.
There are now 85 paths changed by 515 itself. The same 11 intersect
the kit. The only coincident insertions are still the two in the table.

The captured-workshop changes on that master also touch those 11 files
and `docs/architecture/rendering.md` at disjoint ranges. Keep the capture
registration, commands, panel and rendering notes as well. The shared
app state now has an additional review path to keep distinct. Published
master has pack 11 and protocol 55. The 515 tip has 12 and 56.
In `living/bodies.rs` the difference from the tested source removes
a placement clone. This is a source comparison. The joint executable
results above remain pinned to the version in the uploaded note.

With both revisions available locally, use the same comparison script
with `--life-base 81f043bf --life 9b9d0ddc`. After reconciling, build
both Studio and its player. Check that changing a captured asset,
editing a visible part and adopting a living variant cannot approve one
another's drafts or erase one another's data.
