# Sluice yard

In the editor's project library, choose **New project**, **3D**, then
**Sluice yard** under **Start from**.
Press **Play** and click the four controls in the Game view, or focus the
view and use the keys below. Give the gold parcel a lift, settle a wet
bank and bring all 10,000 drops back to the left tank.

1. Press **V** to open the valve. The right tank fills, and the deck
   raises the parcel to the green marks. Wait for the prompt to cut the bank.
2. Press **D** to cut a channel through the dam. The clay darkens at 500
   drops. Leave the channel open and watch the load. Once it passes 900,
   the bank sinks and seals the cut. Try closing the cut early by pressing
   **D** again. The clay holds what it absorbed. Reopen to keep soaking it.
3. Press **H** to heat the clay. At 1,250 heat units the kiln rises.
   Keep the parcel up and the bank down until the game reports delivery.
4. Press **R** to turn off the heater, close both gates and pump the water
   home. The parcel descends under gravity. The bank rises and dries.
   Heat takes time to leave. Once the left tank is full, press **V** for
   another round.

Press a control again to reverse it. The pump works even if the cut
is closed. Turning on another control stops the pump. If the parcel stays
too low, reopen the valve. You can return the water at any time.
The blue controls show what you switched on. Even with **D** on,
the gate closes when the bank gives way.

## Inspect the water and heat

During Play, open **Living world > While playing > Everything**.
Under **Finite materials**, **Owner** shows the current topology revision.
For one round with no extra toggles, look for 1 after opening the valve,
2 after cutting the channel, 3 after the bank seals and 4 while pumping.
**Water** should stay at 10,000 tokens in three stores. Each token is
one drop in this game.

The game's **Heat** reading follows the bank. The panel counts heat
in all three stores and shows what the heater added and removed.
Pumping can leave heat in the left tank after the bank cools.
The total heat in this sample should equal the amount added minus the
amount removed, even after several rounds.

## Sculpt the survey plot

Look for the red weight and striped staff to the right of the lift.
Stop Play and select **Survey plot** in **Actors**. In **Game**, switch
to **Scene** if the game camera is active. Use **Frame selected** to
see the small green plot. Choose **Brush** and **Heights**.

1. Select **Raise**. Set **Radius (m)** to 0.4, **Strength** to 1 and
   **Falloff** to 0.
2. Click the middle of the plot ten times to build a 20 cm mound under
   the weight. Save, reopen and press Play.
3. The weight drops under gravity. It should settle about one stripe
   higher than before. To reset, stop Play and use **Flatten**. Start
   on untouched ground and drag over the mound.

The plot uses the ordinary Terrain component and a 129 by 129 grid.
The floor has a cutout under it. The terrain alone supports the weight.
To let the weight fall through, select **Holes** and **Paint**, then
click the middle of the plot with the same radius. **Erase** restores
the surface. This plot measures the effect of a terrain edit. It has no
water inventory. The cut opened with **D** uses the separate solid
dam and a connection in the material recipe.

To use a terrain this way in another project, select a 3D terrain with
collision enabled under **Living world > Set up > Terrain supports**.
Keep it unparented, without a rigidbody, extra colliders or material
drives. This opts its heightfield into server physics and playmode tests.
Keep the terrain folder with your scene. A missing or mismatched height
or hole grid prevents Play and Build.

## Make a variation

Stop Play and open **Living world** from the bottom tabs. In **Set up**,
change the recipe in your copy, apply it and play again. Try these edits
one at a time.

| Edit | Result |
| --- | --- |
| In **Connections**, lower **Water per tick** on the link from right to bank from 20 to 10. | Soaking and settling take longer. |
| In **Storage cells**, raise the bank's **Dry strength** from 1,800 to 3,000. | The clay gets wet but stays up. The wet limit of 1,500 exceeds the load that normal play produces. |
| In **Connections**, change **Open when** on the link from right to bank from **Intact** to **Dry**. | The cut seals at 500 drops. The wet bank stays up. |
| In **Actor bindings**, change **Travel (mm)** on Lift to `0, 1400, 0`. | The same water moves, but the parcel cannot reach the delivery sensor. |

Undo the change to restore the original challenge. If you design a new
challenge, edit the hints and test timings on **Sluice controls** too.
The two water columns sit below the tank floors in the authored scene.
Play raises each one from its empty position according to the water it holds.

The controls are ordinary blocks. Each writes a whole-number field of
the region `yard`. The **Living world** field reporter reads `water` from
`@left`, `@right` or `@bank`. The sum stays 10,000. The bank holds up to
2,000 of those drops. Its dry load is 200, and every drop adds one.
Wetting halves its strength. The bearing yields only above its current
limit.

The channel checks both the dig switch and the bank's last accepted
condition. On the route above, a 20-drop transfer takes the clay from
700 to 720 drops. Its load reaches 920. That transfer stands. The next
50 ms interval starts with a failed bank and closes the inlet. The pump
uses separate return pipes and switches off digging. The cut stays closed
when the bank recovers.

The heater supplies 50 heat units every 50 ms of play. When off,
it removes up to 25 per interval. The last 250 units before the hot
phase fill the latent store. Water carries heat when pumped away.

**Lift** has a kinematic rigidbody. Its collider pushes **Parcel**, a
dynamic rigidbody constrained to travel vertically. **Delivery sensor**
listens for the parcel's trigger entry and exit. The clay, dam and kiln
also have moving solid colliders. These are prescribed movements.
Cargo weight does not feed back into the water. The tank windows show
the finite stores. They have no swimming or water-surface collider.

The sample uses the desktop server's living world. Its save policy is
**When the game saves**. The game makes no save request, so each Play
starts with a full left tank. Saving the project keeps your recipe, actors
and blocks. No VOXEL installation is needed. All quantities are game units.

## Check the route

Choose **Run > Run playmode tests**. The included test checks the parcel
trigger, the sealed bank, wetting before yield, the hot phase and the
return of every drop. The test expects a flat survey plot. After sculpting,
look for a failure about the raised weight or lost support. Restore the
plot before testing the rest of the route.

The VM check below compares keyboard input in the reopened project
with button input in its game pack at each of 190 ticks.
It has no physics contacts, so the game must refuse delivery there.

The Python check makes twelve temporary projects through the shell. It
changes one part of each challenge, saves it and runs the original
playmode test. Each copy must fail at its expected step. For example,
removing the deck collider leaves the parcel behind. Removing the sensor
lets the parcel rise but prevents the game from recording its arrival.
Two edits use the real terrain brush commands to raise a mound and open
a hole. Both edited plots are then checked again with the corresponding
grid manifest removed. Play must refuse them before the first tick.

From a prepared Blockloom checkout on Linux, use a fresh local library.

```sh
just prepare-patched-deps
cargo build --locked -p blockloom -p blockloom-runtime -p blockloom-app
cargo test --locked -p blockloom-core --test sluice_yard
export BLOCKLOOM_DATA_DIR="$(mktemp -d)"
mkdir -p "$BLOCKLOOM_DATA_DIR/Projects"
target/debug/blockloom-shell --no-state --eval \
  "create-project name=Sluice location=$BLOCKLOOM_DATA_DIR/Projects mode=ThreeD sample=sluice-yard"
project="$BLOCKLOOM_DATA_DIR/Projects/Sluice"
target/debug/blockloom-runtime --test "$project"
python3 scripts/check-sluice-yard.py
target/debug/blockloom --project "$project"
```
