# Binding existing routines in Studio

Use a saved, local 3D project with an AI motor and a colliding character
controller. Select an NPC with existing blocks and open **Tools > Skill Lab**.
Studio reads the actor's message handlers. An empty worker still opens the
[station editor](skill-lab.md). No station or job is needed here.

## Which blocks can I use?

Give the worker up to 16 named entries. Each starts with **When message**
and has one of the following actions. Use literal sockets throughout.

| Entry | Allowed action | Required evidence |
| --- | --- | --- |
| Walk A | Approach an actor by picker name or ID, with positive speed up to 20, reach up to 2 m and timeout up to 5 s | The navigation owner reports arrival at that target before the budget expires |
| Send B | Broadcast a message to 1 to 8 receivers | Every receiver runs its own Say and broadcasts its unique receipt before the deadline |
| Optional cancellation | Stop approach, at most one entry | A stopped walk is incomplete |

Each receiver uses **When message**, **Say** literal text, then **Broadcast**
its own receipt. Match the message from B. Entry, delivery and receipt names
must be separate. Nobody else may emit a receipt. Use distinct actor names,
a separate destination and fixed receivers. Each selected scene needs the
same worker name, named entries, destination name, walk settings, recipients,
speech and receipt channels. Local actor IDs can differ.

Other permitted strands are **When started**, **Wait** 0.1 to 60 seconds,
then one literal Say, broadcast to the stop entry, or change a Body actor's
position by up to 100 units. At most eight such timers are allowed per scene.
These run during Play and are listed before approval. Use independent
obstacles for position changes. Extra effects, scripts, other message
chains, jobs, plugins, multiplayer and non-stock simulations are unsupported.
The panel reports unsupported strands before enabling a run. The stock
scene, asset and isolation limits in the station guide apply here too.

## Starting empty

Create a 3D **Empty** project. For each additional independent scene choose
**New 3D scene**. Add a Ground plane and choose **Add component > Static
body** in its inspector. The first scene's starter ground already has this
component. Use a box for the destination and capsules for the worker and
listeners. Give each a name before picking targets. Place the worker one
metre above the floor for a two-metre controller.

Under **Make this a player** choose **Add controller** from the individual
components. Add a Character motor, set **Driven by** to AI, and add
Pathfinder. In Code, search for **receive**, **approach**, **send signal**
and **say**. Snap each action below its event. Choose the destination from
the Approach menu and change its ten-second default timeout to fit your
budget. Give each listener its own acknowledgment. Save before opening
Skill Lab. Review the resolved destination, recipients and time limits
before allowing the listed actions.

To check a manual export independently, save the comparison results before
applying, then run the following read-only check with the saved active scene.

```sh
python3 -B tests/skills/verify_manual.py "$player" "$review" "$project" "$pack"
```

## Before the storm

1. Open a fresh copy of [the project](../tests/skills/storm). Rowan already
   has Lookout, Shelter, Warn and Recall walk. Kit and Ada respond to Storm
   bell. The weather announcement comes at three seconds. The project has
   no decision strand until you apply one.
2. Select Rowan and open Skill Lab. Cycle **Walk A** to Shelter and use
   Warn for **Send B**. Click **Observe** to cycle between audience range,
   own X and own Z. For this run keep audience range, 4 m and 180 ticks.
   Range is sampled once at Start. Every intended listener must be strictly
   inside it. Sending outside range is suppressed even in coordinate mode.
   Both policies use the same selected input. Movement results, timers,
   receipt bits and future obstacles are excluded from their decision.
3. Set Far to A, Near to B and the zero or practice tie fallback to Wait.
   Range encodes far as -1 and near as +1. Wait takes no action and earns
   no completion. Keep **X stops walk** or toggle it off. Stopping a walk
   ends the attempt. A dispatched broadcast cannot be recalled.
4. Keep Vale as the current check. Cycle Square, Slip and Recall to Check,
   Trail and Field to Practice. The split check uses scene and actor IDs,
   obstacle shapes, controller size and the distance between the destination
   and first receiver by name. Keep related scenes in the same split.
   Review the listed actions, receipts and timers. Click **Allow listed
   actions**, then **Save draft** and **Run comparison**. Changes revoke
   approval. **Cancel run** discards the private world.
5. Scroll through each result. **Replay pairs** repeats practice and checks.
   **Save results** writes a local review. **Edit** reopens the comparison.
   **Reject** leaves the project untouched. A tied fit cannot be accepted.
   **Apply manual** explicitly adds your rule to Rowan in the current scene.
   Existing message handlers stay in place. The new strands dispatch them,
   collect receipts, handle X if enabled and expose a Play test.
6. Close and reopen Studio. Select Rowan and reopen Skill Lab for **Export
   scene pack** or **Roll back**. Undo also works in the editing session.
   For the warning export use another clean copy with Square current and
   saved as the starting scene. Use the same actions and rows. Leave all
   other scenes skipped to compare the manual rule without fitting.

## Recorded native checks

Each cell shows the actual outcome and terminal tick. The two practice
scenes only run the two actions. No decision alone earns credit.

| Scene | Always A | Always B | Side | Manual | Fit |
| --- | --- | --- | --- | --- | --- |
| Trail | Arrived 78 | Out of range 2 | | | |
| Field | No route 9 | Both heard 6 | | | |
| Vale | Arrived 87 | Out of range 2 | Arrived 87 | Arrived 87 | Arrived 87 |
| Square | No route 9 | Both heard 6 | Both heard 6 | Both heard 6 | Both heard 6 |
| Slip | No route 42 | Out of range 2 | No route 42 | No route 42 | No route 42 |
| Recall | Stopped 31 | Out of range 2 | Stopped 31 | Stopped 31 | Stopped 31 |

Manual, Side and Fit chose identically on all four checks. Two completed.
Slip and Recall have the same initial observation as Vale. The fit has no
gain. Both exports use the explicitly applied manual rule.

The independent check takes the unedited six-scene Studio review, two saved
project folders and two packs. It also plays disposable copies of the Vale
export with the moving wall and recall strands from the other layouts.
Probe tests intentionally return diagnostic failures to read native positions
and navigation status. Removing either listener from the Square export must
make the ordinary completion check fail.

```sh
python3 -B tests/skills/verify_routines.py "$player" "$review" "$vale" "$shelter_pack" "$square" "$warning_pack"
```

## Blank project check

Harbor started from Empty in Studio. Watch uses Inspect to approach Beacon
at speed 4, reach 1 m and a two-second timeout. Warn sends Fog. Ira and Bea
say they heard it and send IraOK and BeaOK respectively. All must be within
4 m. The manual rule inspects when far and warns when near. Wait is the
fallback, with 180 ticks available. Interrupt's Beacon sends Recall after
one second to trigger Stop approach on Watch.

| Scene | Role | Ground width | Controller radius | Inspect | Warn |
| --- | --- | --- | --- | --- | --- |
| Bay | Practice | 28 | 0.33 | Arrived 54 | Suppressed 2 |
| Port | Practice | 32 | 0.32 | Timeout 124 | Both heard 6 |
| Pier | Check | 20 | 0.37 | Arrived 69 | Suppressed 2 |
| Quay | Check | 24 | 0.40 | Timeout 124 | Both heard 6 |
| Interrupt | Check | 26 | 0.44 | Stopped 64 | Suppressed 2 |

Side, Manual and Fit all selected Inspect, Warn and Inspect respectively
on the three checks. The interrupted walk did not complete. The tied fit
was withheld. The 3D navigation owner checks horizontal reach and vertical
overlap separately. The panel's distance is the full centre distance.

Apply Manual on Pier, undo and compare again before reapplying. For Quay,
set it as default and compare that scene alone with the same manual rows.
After applying, delete Bea's receive event and run the Play Mode test.
It must fail after 179 ticks. Undo, save and rerun for a pass in six ticks.
Close Studio between application and export. Run the checker above on each
export and repeat with the other scene's pack to check rejection.
