# Portal lift

This editable 3D example joins a VOXEL chassis in the workshop to a
powered deck in the loft. The sockets meet through a six metre opening.
The workshop end turns 37 degrees from the wall. Both openings slide
and the loft end also rolls. Try `--static` for the same hinge with the
openings at rest.

Use a matching native editor, shell and sealed VOXEL adapter. The adapter
directory contains `plugin.json` and `engine/src`. The script works offline.
Choose a new project name or a fresh directory for each copy.

```sh
python3 setup.py /tmp/lift-demo --shell /path/to/blockloom-shell --package /path/to/adapter
python3 setup.py /tmp/lift-demo --shell /path/to/blockloom-shell --package /path/to/adapter --name "Fixed lift" --static
```

The last line contains the project directory and exported binary. Use
`--source-only` to create the editable project without exporting. Open
the project in the matching GPUI editor with `BLOCKLOOM_PORTAL_LAB=1`.
Keep the world rate at 60 Hz for the decorative trim animation.

## Drive the winch

1. Wait for the hinge angle to appear. Press R to raise the wood deck.
   The glowing cell stops it before the upper limit. The bearing takes
   the load while the motor presses against the cell.
2. Press H to brake. Press K to remove the cell. The deck stays put
   relative to the moving opening.
3. Press R again to reach 45 degrees. Press L to lower the deck to zero.
   Restart Play to restore the cell.

The angle is relative to the sockets. The bearing load is the magnitude
of the joint's linear reaction in kilonewtons. The native
`plugin_joints::voxel_integration_tests::portal` tests also compare
the motor torque at the stop with the ordinary connected lift.
The VOXEL blocks build and drive the assemblies. The host uses the
same bodies and socket identities on both sides of the portal.
