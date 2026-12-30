# Room layouts

Use **Room layout** on Projects to start a local 2D game. The first draft
has a flower north of the entrance, a gate to the east and an optional
gallery to the west. Walk east before and after collecting the flower.
The bell in the east room finishes the game. Try WASD and the arrow keys.
Stop and press **H** for the room number, exits and gates. If you are
off center, the hint gives the distance to move along one axis. Move,
then press **H** again to check the other axis. The flower site marks
where a flower grows, even after you have collected it.

Choose **12-room district** to try two gated entrances. Walk west through
rose and lime to collect two flowers. Return east through the entrance,
continue to hall and go east to ring the bell. The southern loop is
optional. The third flower sits behind the gates. Try requiring three to
see which flower is out of reach. Switch back to **4-room garden** to
resume that draft. Both drafts stay available while the dialog is open.

## Make a game

1. In **Rooms**, pick a room and a direction. Add rooms, change passages to
   gates or walls and mark where to find flowers. **Protected** keeps a
   room off limits until the player has enough flowers. The player must
   have a way to win while avoiding all **Optional** rooms together.
2. In **Rules**, choose how many flowers the player needs. Keep exact room
   positions or choose **Arrange unpinned rooms**. A pin fixes a cell. A
   pin on a baked room also keeps its chosen style and openings during regeneration.
3. Enable **Creator intent** to add requirements and preferences. For
   example, limit actors or crossings, prefer the garden kit and allow
   a shortcut using **May skip**. Turning this off leaves a manually
   editable layout with its game rules and physical checks.
   **Terrain limit** restricts placement to cells at or above a chosen
   level. The scale is in rooms. The level ranges from 0 to 100 and uses
   the same seeded value field as VOXEL. It samples each room center.
   You can see the levels next to the rooms in Review. The game stays 2D.
4. Choose **Preview** and read the route, accessible rooms before the
   unlock, changes and destination. **Try another seed** compares two
   proposals. **Review previous seed** checks the earlier seed again.
   Each new review replaces the previous approval.
   **Cancel** discards the proposal.
5. Choose **Create project**. Use Play and walk the route. Open the player,
   a flower, the bell or a gate to edit its blocks. The scene, camera,
   action map, interface and prefabs use the normal project formats.

For a keyboard edit, select the player and choose **Rename actor** in
the command palette (Ctrl+K on Linux). Enter **Scout** and save.
Check the same actor and its blocks in a regenerated copy.

For a visual edit, rename the orchard floor to Mint courtyard and change
its color. Save, stop Play and choose **Tools > Room layout**. **Check
current project** tests the saved scene. Change the orchard style to Stone
and choose **Preview**, then **Create copy**. The new project retains the
name, color override and actor ID. The original stays where it was.
Unpin a protected style in a separate copy before changing it.

For a spatial edit, start with the default garden. In the saved game,
choose **Arrange unpinned rooms** and set **Seed** to 2. Review the
orchard and gallery trading places. The flower and its petals move with
the orchard. The entrance and bell room stay pinned. Before creating
the copy, check which wall pieces will leave it and which actors will
move. An edited wall that a new opening would replace stops the preview.

For a gameplay edit, open the saved district and change **Flowers needed**
from 2 to 1. Review shows the new objective and the four conditions that
will change on the player, both gates and the bell. Create the copy and
walk west to rose, then east through the entrance and hall to the bell.
Both gates now open after the first flower. The original district still
needs two.

## What a review covers

The checker works on one local scene with 2 to 24 rooms on a square grid
within 32 cells of the origin. A room is 320 px across. A centered opening
is 112 px wide. The two kits have matching geometry. There can be up to
48 passages, 8 distinct flowers and 6 optional passages. IDs use 1 to 48
ASCII letters, digits, underscores or hyphens. Names can change.

The scene uses stock 2D Room components with streaming and camera transfer
off. Each wall, floor and inlay belongs to a linked prefab instance. The
player has a top-down controller and a following camera. A flower has a
trigger and a block strand that changes a shared count and removes the
flower. Each gate has a solid collider and an upright padlock so players
can spot a closed gate without relying on color. Stock blocks remove the
lock and gate once the counter reaches its threshold. The bell checks the same
threshold. The player updates the objective and completion text. Its H
strand uses the room and position reporters. Each room's directions
are an ordinary shared text variable. The editor shows changes to these
variables on rearrangement. Handwritten directions stop regeneration.

The map in Rooms shows the requested connections. Review draws the measured
wall and gate rectangles to scale and lists each opening in text.
Step numbers show the order of visits on a winning route. A room
with two numbers is visited twice. Compare the routes in text on small maps.

The checker reads both sides of each seam from the actual bodies and
checks collision masks, gate seals, controller clearance and a navigation
path between centers in each direction. It checks the closed scene and a
copy with the gates removed. The navigation mesh leaves 20 px around
obstacles for the 16 px player, its 2 px skin and the corners of the
mesh. Where passages meet at right angles, the checker also sweeps
the controller along the actual mesh routes between the two outer
room centers. A graph edge alone cannot establish a route.
The verifier also compiles each game strand and compares the resulting
instructions, targets and conditions. It checks input bindings, visible
game cues and the interface. It then explores room and distinct-flower
states over the measured crossings. The proof relies on reversible
walking and permanent unlocks. Visiting a flower room can collect its
flower. Bypassing the flower cannot justify protection of a district.

Keyboard and text cues are built into this kit even when optional.
Making them required adds the sampled key directions and the actual
startup labels to the review report. The native profile checks both
WASD and arrows, the H key, the visible movement hint,
objective and status labels. Test actual play, assistive technology,
display size and the exported build separately. A layout check alone
cannot certify an accessible or enjoyable game.

## Reading a result

| Result | Next step |
| --- | --- |
| Passed | Check the winning route and changes before creating the game. A search stopped after finding a candidate may still have a better alternative. |
| Invalid | Repair the draft or conflicting edit. Check duplicate IDs, overlapping cells, missing prefab links and opposing openings. |
| Impossible | Change a hard rule. For example, move a flower out from behind its own gate, close a bypass into a protected room or raise the crossing limit. |
| Unknown | Resolve an open question, raise an exhausted decision limit or use a supported scene. Keep editing normally if a custom behavior falls outside the proof. |

The search tries subsets of allowed passages, then places unpinned rooms
in neighboring cells. It chooses the smallest remaining set of possible
cells first. The seed orders ties. A decision spends one unit on a
passage subset or a trial placement. The maximum is 100,000. A fixed
layout still needs one unit to check its passages. A preferred style earns
its weight per matching room. Each crossing on the shortest winning route
that skips optional rooms subtracts the shorter-route weight. A score
cannot waive any requirement.

The planner keeps the first best result in deterministic order. Its
claim of optimality only covers this kit, scoring rule and allowed choices.
The same draft and seed reproduce the plan. Fresh games get new project,
actor, instruction and asset IDs so their saves remain independent.
`request_digest` describes the normalized rules. `plan_digest` covers the
realized rules, measured crossings, walls, gates and route with flower
counts. `digest` also binds that review to a specific scene and its actor
and prefab identities. Each saved check reconstructs this evidence.

## What gets saved

The project index, scene, resource index and linked prefab files work
without the optional recipe. The recipe in `.blockloom/layout.json`
keeps requested and resolved rules, game roles, actor IDs, source
identities and the operation that created the copy. Keep it with your
private working folder for regeneration. Project import gives a copy a
fresh identity and drops the recipe. Native game builds do not need it.

Regeneration keeps cells by default and always keeps connections and pickup
roles. An explicit change to the required count updates the original
comparisons and text. It preserves block identities and canvas positions.
Rearranging moves the actors and repositions the
gates. A pin fixes the room's position, style and the direction and lock
of every opening. Each surviving member keeps its ID, name and supported appearance
override. If a passage changes direction, a side that closes may lose its
second wall piece. Only untouched, unreferenced pieces can leave the copy.
New pieces get fresh IDs, even if a later copy restores the old shape. A
missing member, edited prefab source, unexpected asset, uncertain physics
or changed gameplay stops regeneration. Continue editing the original
with the normal tools. The sibling leaves version control, backups,
build caches and local editor settings in the source folder. The script
editor regenerates its own analysis files. Unrecognized documents such
as project notes or extra scripts stop the copy.

Arbitrary scripts, custom machinery, one-way or
moving passages, 3D terrain, online games and streaming are outside the
checked profile.

A preview stages a detached project. In the shell, send the
`sourceFingerprint` returned by `layout-status` with an edited `spec` in
`layout-preview`. This catches a changed recipe even when the scene
revision stays the same. The editor checks the owner lock,
saved state, history generation and file inventory again before applying.
It reopens the copy before publishing the new folder by rename. Undo and
redo in that copy keep both sets of immutable prefab assets. If a layout
undo is interrupted, reopen the copy in the same editor installation
to recover it using the local journal. The editor stops recovery if any
document has since been edited independently. Save and reopen the project
before making a new preview after external edits.

## Reproduce locally

Build the editor, shell and native player with the repository's normal
build setup. Use a new destination for every run.

```sh
cargo test --locked -p blockloom-core --lib layout::
cargo test --locked -p blockloom-app --test layout
cargo test --locked -p blockloom-runtime --lib server::layout::
python3 scripts/layout-smoke.py /tmp/my-new-garden --compiled
python3 scripts/layout-smoke.py /tmp/my-new-district --district
```

The [three-room test](../tests/layout/clinic.json) keeps both end rooms
pinned. The tests change the middle prefab style, reopen the game and
check that the actor IDs and creator edits at both ends survive. Native
tests walk the corner in both styles without creator intent.

The garden run writes **Bell Garden**, the restyled **Mint Garden**,
the rearranged **West Garden**, a local native build of **Mint Garden**
and `receipt.json`. It changes the gate's **wait until** block to require
two flowers when only one exists, checks that regeneration stops, then
undoes that change. It checks the rename and visual override, actor
identities, the verified route and the packaged assets. The district run
uses the [manual contract](../blockloom-core/src/layout/district.json)
and checks a gate bypass and a resource shortage before building it.
It makes **Early gates** as a separate one-flower copy and checks the
revised rules after undo, redo and reopening.
Both runs compare unpacked and zipped files. The optional `--compiled`
requires native block compilation. Omit it to test the stock VM. Use an
empty data directory and a trusted local build for the next test, since
the player can load compiled game code.

```sh
export BLOCKLOOM_LAYOUT_PROJECT="$(python3 -c 'import json; print(json.load(open("/tmp/my-new-garden/receipt.json"))["project"])')"
export BLOCKLOOM_LAYOUT_BUILD="$(python3 -c 'import json; print(json.load(open("/tmp/my-new-garden/receipt.json"))["build"]["dir"])')"
export BLOCKLOOM_LAYOUT_MOVED="/tmp/my-new-garden/West Garden"
export BLOCKLOOM_DATA_DIR="$(mktemp -d)"
cargo test --locked -p blockloom-runtime --lib server::layout::reopened -- --ignored --nocapture
unset BLOCKLOOM_LAYOUT_MOVED
```

The garden test walks around the flower before collecting it. Setting
`BLOCKLOOM_LAYOUT_MOVED` also tests the rearranged source copy. Leave
that variable unset when repeating with the district's receipt to check
every directed crossing in the two-gate circuit. Set
`BLOCKLOOM_LAYOUT_REVISED="/tmp/my-new-district/Early gates"` for that
run to test both revised locks and the bell after one pickup.

Run the [desktop keyboard smoke](../blockloom-gpui/README.md#room-layout)
separately to check the editor on Linux. Compare complete fixed and
automatically arranged projects with the optional larger test.

```sh
cargo test --locked -p blockloom-core --lib layout::qualification::baked_courtyards -- --ignored --exact --nocapture
```
