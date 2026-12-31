# Creature references for other systems

Study 530 owns the authored family, geometry, surface and rig. Study 515 can
choose which parts should be present. No growth clock, lineage data,
environmental rules, resource balances or game-state writes live in this kit.

## Persisted keys

Use [PartRef and TraitRef](../blockloom-core/src/creature_kit/refs.rs).
Read the family string from `Rig.family`. Studio stores a UUID in
`recipe.json` as `key`. Hand-authored rigs use their declared family names.
The family, role path and function together identify a part.

```json
{
  "part": {
    "family": "a007206f038549c19d7b8230cd5e42a7",
    "path": "part/6",
    "function": "Contact"
  },
  "field": "pattern"
}
```

Copy the actual family key from the saved recipe. Studio uses monotonic
part numbers. A rename preserves the path. Removing a slot and drawing
another never recycles the number. A mirror gets a distinct part number.
The two face stripes on a Twin are local paths `part/6/first` and
`part/6/second`. Protect the host's `pattern` and `ink` together.
For an imported rig, use its authored canonical path such as
`upper.tip`. Keep the profile and accepted revision alongside the reference
when selecting a realization. Never assume a path exists across profiles.

Call `rig.reference(path)` and `reference.field(Trait::Pattern)` to construct
the keys. On a specific accepted revision, `reference.resolve(&rig)` gives
a local actor ID, the parent slot and the attached marking actor IDs.
Actor IDs remain local to that saved project. A new bake can allocate new
ones. Trait keys are addresses, without permission to write a protected
field. Size locks cover width, height and travel. Surface locks apply to
the named stencil. A missing family, slot, function or binding is an error.
Do not match by display name, list position or seed.

## Terminal contact fixture

`PartRef::fit_contact` prepares a copy of an ordinary project at an authoring
or load boundary. It fits or parks one planar grip together with its inlays
and collision. It validates the full recipe and rig first. A parked grip
cannot satisfy a grasp. Fitting the original slot restores its faces and
actor IDs without rerolling. The caller owns the current-revision check,
save transaction, safe timing and item ownership. Never replace a live
held item or an active engine world with the result of this offline helper.

The [native fixture](../blockloom-core/tests/creature_parts.rs) supplies the
availability bit from a test, saves and reopens both realizations and runs
the same encounter against each. This is the 530 side of the boundary.
For a real 515 event, see the separate
[consumer fixture](../blockloom-core/examples/creature_kit/interop/README.md).
The [integration guide](creature-515-handoff.md) and [Wearing a kit look](creature-wearing.md) distinguish a stable
slot from each path and number that wears it.
