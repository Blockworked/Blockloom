# Interface

The game's screen-space interface, UI v2 screens and styles, and the interface designer. Split out of `CLAUDE.md`; the index there lists every page.

## Interface

A game builds its HUD and its menus out of blocks, in screen space, over the
world. `blockloom-core/src/ui.rs` is the vocabulary: seven element kinds
(`Panel`, `Label`, `Button`, `Image`, `Input`, `Slider`, `Toggle`), a 9-point
anchor, and the properties `set [prop] of (id) to` can write. An element is
named by an id string the project invents, and `show` makes one *or updates
the one that id already names* - so a HUD strand can rebuild itself every
frame without piling up. `hide` takes one off the screen without forgetting
it, children and all; `delete` forgets it. A parented element flows after its
siblings inside its parent's vertical stack and its own placement is ignored,
which is what makes Resume / Settings / Quit a three-block menu.

Every `show` block spells its id, caption and placement the same way, so the
element kinds share one set of field ids (`UiId`, `UiContent`, `UiX`, ...). The
JSON field is `element` rather than `id`, because a flattened instruction
already carries its own `id` on the wire (see `wire.rs`).

Three properties have no `show` row and so live beside the style rather than
on the element: a slider's `step`, and a text input's `allow` and `max
length`. A HUD strand that re-shows its own slider every frame would
otherwise wipe them. `step` rounds a slider's number to a multiple of itself
measured from `min`, which is also applied to a number written straight in,
so a step that doesn't divide the span leaves the far end short. `allow`
names a character set (`any`, `numbers`, `digits`, `letters`) by a word
somebody types, and anything else reads as `any` - a typo shouldn't deaden a
field. A refused keystroke is simply not there: no error, since somebody
holding a key down means no harm by it.

Five reporters read the interface: `value of (id)` and `text of (id)`
(which is a label's words, or an empty input's placeholder), `is (id)
shown?`, `does (id) exist?` and `the focused element`. `hide` leaves an
element existing but not shown; only `delete` takes it out of both. An id
nothing answers to is an error for the first two, the way a missing actor
is, and plainly false for the other two.

`blockloom-runtime/src/ui.rs` is the id map and the rules over it - the
hit test, the subtree walk, the anchoring - Bevy-free but for the entity
handle, so they unit-test without a window. `overlay.rs` is the Bevy half:
`apply_ui_effects` folds the fixed step's effects into the map, and `draw_ui`
spawns, despawns and restyles. An element's anchor is a percentage plus a
`UiTransform` of its own size rather than a worked-out pixel offset, because
an auto-sized label isn't measured until Bevy has laid it out - and a window
resize then recomputes for free.

Clicks route through the interface first (`world::detect_clicks`): the
topmost visible element whose rectangle covers the pointer wins, and only
what nothing wanted reaches the world picks. A visible modal element swallows
the rest, so clicking beside a pause menu never fires the gun behind it. A
click on a text input hands it the keyboard; while it holds it, game strands
see no keys at all. `focus (id)` and `clear focus` move the keyboard without
a click, and the input holding it is drawn brighter, since otherwise nothing
would say where the typing is going.

`pause game` freezes the world: no world strand advances, no physics steps,
no key or collision event queues, so resuming never bursts. The one fork is
that strands a UI event started keep ticking - otherwise a pause menu's own
buttons would be dead - and they run on the wall clock, so a `wait 1` blink
on a frozen menu still blinks. Only the interface broadcasts while paused,
so a message then starts its receivers as UI strands too (escape and back
likewise). A `pause game` in a world strand stops that
strand where it stands, the way `delete myself` does; in a UI strand it
doesn't. `world::set_paused` is the one place that flips it, whether the
editor's Pause button or the block asked.

The wall clock is real time: `Engine::wall_time` counts `Time<Real>` seconds
from `begin_run`'s `wall_started_at`, so a pause, a game speed below 1 or a
stalled frame doesn't slow or rewind it (it used to be the fixed clock minus the
run start, which jumped back by the paused span on resume). Run clocks read
`elapsed_secs_f64`, since the `f32` form loses about a quarter millisecond an
hour in.

Pointer lock is fully manual: game code unlocks around a menu and re-locks on
close. In the Game view the editor holds it on the world's behalf (see Game
view above). The one safety net is that showing a modal while the pointer is locked
logs a warning, since a locked hidden cursor can't press anything.

UI v2 (`blockloom-core/src/ui_tree.rs`) is the only saved interface form:
a `UiScreen` of `UiNode`s, each with a `Widget` carrying only its
kind's fields, a `LayoutItem` (flowing in its parent, or `Anchored` by
anchors, pivot and position) apart from the container its widget is, and
`Spacing` overrides over the kind's own (`kind_spacing`, which mirrors the
runtime's `node_for`). `UiScreen::from_document` reads a flat `UiDocument`
(prefabs become `components`; fields a kind can't use go to `Legacy`) and
`lower` writes one back for the runtime, which still draws flat documents;
stretched anchors and non-top-left pins inside a stack refuse to lower until
the runtime draws them. The gates are the round trip in `ui_tree_tests.rs`
(the golden projects too, plus `BLOCKLOOM_UI_FIXTURES=<folder>`) and
`a_document_read_as_a_tree_lays_out_where_it_was` in `ui_design.rs`, which
lays both out, plus the Phase 5 `gate_*` tests beside it: a HUD in its
corners, a centred modal, an inventory grid of component slots, a
scrolling menu and one menu file shared by two scenes, each laid out from
a v2 screen.

A `.blockui` file is one `UiScreen` (`blockloom-core/src/ui_layers.rs`). A
scene lists the files it draws in `World.screens` (a `Screens` scene
component, saved only when there are some) and the game in
`GameSettings.screens`. Each `UiLayer` also carries its placement in `space`.
The VR Starter's wrist screen uses a regular Select widget. Its change event
clears the refresh override and picks the selected mode. A text label reads
the headset's active Hz and game FPS once per second. An open Select brings
its list in front of nearby controls and gives each row an opaque background.
`ui_layers::scene_interface` is what the world draws at every rebuild: the
scene's own interface, then its screens, then the game's, each file once,
lowered and merged (a widget id another layer took, or a style, component or
animation of the same name that differs, skips that layer with an error; the
others still draw). A closed layer's roots start hidden. Play and every
`switch scene to` compose it again (`world::load_interface` and
`world::load_scene_interface`, kept as `Engine::interface`, which widget
actions read). A scene switch loads the incoming scene's interface
synchronously before its `when scene starts` strands run or its first frame
draws; a following client does the same when the server's scene notice
arrives. A style write for an element not shown yet is kept and applied when
`show` creates the node. The files aren't in the document, so `write-screen`
marks the world stale to redraw it.
Commands: `create-screen` (`fromInterface` moves the scene's interface into
the file), `read-screen`, `write-screen`, `add-screen-layer`,
`remove-screen-layer` (`commands/screens.rs`); the Problems panel lists
layers that don't compose.

A `.blockstyle` (`UiStyleFile`: `base` theme, `tokens`, `classes`) is a
theme. Listed in a document's `stylesheets`, it sets the theme, lays its
`UiTokens` (panel, button, input, input_focused, text, accent, track,
toggle_off colors) under the document's own and adds its classes;
`GameSettings.style` names one every interface starts from (Project Settings
> Game, or `set-property target=settings path=style`). The runtime draws
those colors through `ui::Palette` (`UiManager::palette`), which falls back
to the built-in theme's for anything unset and for any other theme a `set
theme` switches to. `create-style` writes a starter one.

A tree node with `instance: Some(UiInstance { component, inputs, slots })`
uses a component by reference: `lower` (`UiScreen::expand`) writes the
component's nodes out renamed `<node>/<member>` (so the root is
`<node>/<root>`, the prefix form the v1 instance tools expect), puts the
node's own placement on the root, places `slots` nodes under the exported
slot (named where the instance is), and sets each input through the v1
`SetExposed` edit, so the designer sees them as overrides it can reset.
Components nest up to 16 deep, which also stops one that uses itself. A
screen's `inputs` are exports at screen level; `lower_with` sets them, and a
`UiLayer`'s `inputs` (`add-screen-layer inputs={...}`) are what a scene
passes. Old documents keep their expanded instances (`instance_of`), so
they still round-trip.

`open screen` and `close screen` (`OpenScreen`/`CloseScreen`, one
`Action::SetScreenOpen`, `Effect::SetScreenOpen`, `ACT_SET_SCREEN_OPEN`)
name a screen by its file name without the extension
(`ui_layers::screen_name`) or its path, and set its roots' visibility
(`UiManager::open_screen`; `Composed::screens` lists each screen's roots).
Per J6 the immediate-mode `show` blocks are retired: they still load and
run, but the palette lists Screens instead of Showing and their vocabulary
entries say so. `is screen {screen} open?` is the declared reporter verb
`screen_open` (`verbs.rs`, `read_screen_open` over `sensors.screens`).
Scripts reach the same three through `ACT_UI_SCREEN` (163, `acts.ui-screen`,
`a` = the screen, `n0` = 1 to open) and `READ_VERB` `screen_open`: the
prelude's `Actor::screen(name)` gives a `Screen` with `open`, `close`,
`toggle` and `is_open`, the guest crate's `screens` module and the C
header's `bl_set_screen_open`/`bl_screen_open` the same. Not yet: setting a
screen's inputs while it runs.

### Screens in the world

`UiLayer.space` (`blockloom-core/src/ui_space.rs`) says where a screen is drawn
in a 3D scene: `Window` (flat, the default), `World`, `Actor`, `Head`,
`LeftHand` or `RightHand`, with a position and rotation from that, a width in
metres, a resolution, how far round it curves, and whether it follows the head loosely, faces the player,
shows over the world and takes clicks. It is on the layer, not in the file, so
one menu file can be flat in one scene and on a wall in the next. `World` and
`Actor` work without a headset; the worn ones then draw flat.

`put screen on`, `put screen on actor`, `turn screen` and `make screen wide`
(verbs in the Screens section) change it while the game runs, and
`add-screen-layer space={...}` authors it. Nothing else about a screen changes:
the same widgets, blocks, bindings and scripts.

`blockloom-runtime/src/panels.rs` draws them. `sync` gives each such screen a
`Panel`: a texture, a UI camera that draws onto it, a `PanelRoot` its root
widgets hang off (`UiManager::home`) and a quad. `ui_core::place_from_core` lays
each panel out on its own, in its own pixels, and `place` puts the quads where
what they are on has got to, after transforms propagate. A screen on a head or a
hand moves back to the window without a headset, and one on an actor goes when
the actor does. On standalone Android headsets a panel outside both eyes
can skip drawing its texture after visibility is known. The next sync restores
the camera before layout and input. The flat interface and keyboard keep drawing.

The scene view picks, moves, turns and sizes screens as it does actors
(`edit.rs`). `hold_for_editing` gives every panel the pose drags work on and
lists them in `SceneEditor.screens` with what each stands on, so a drag becomes a
place from there (`placed`). A screen is selected by `SCREEN_SELECTION` and its
file where an actor's id goes. Letting go sends `ScreenPlaced`, which
`commands/screens.rs` writes as one undo step. One on a head or a hand stands on
a stand-in player there (`stand_in`, `SceneEditor.mannequin`): the scene's
`VrPlayer` actor, or its camera, drawn as a head and two hands. The editor lists
the scene's screens under its actors, the inspector shows a picked one's
`UiSpace` fields, and Place in scene on a `.blockui` asset adds one. The shell
has `select-screen` and `place-screen`.

Every pointer goes through `panels::UiPointer`, which answers which panel is
pointed at and where on it. The mouse reaches a panel only where the flat
interface has nothing under it, and a locked mouse points with the middle of the
view. `UiManager::hit_on` tests one panel's elements only, since each panel's
boxes start from its own corner. Something solid in front of a panel stops a click
on it (`Walls`), unless it shows on top; players, what a hand holds or wears and
the actor the panel is on don't. Not yet: tooltips are flat only.

Scripts name widgets through typed handles, not wire strings: the prelude's
`Actor::widget(id)` gives a `Widget` whose writes take a `UiProp` (the
prelude's copy of core's, pinned by `prelude_ui_props_match_core`), with
`say`, `bind(&[Binding])`, `items(&[&str])`, `select`, `scroll_to`, `hide`,
`delete`, `focus` and the reads. `Binding::variable(prop, name)`
(`.of(actor)` for an actor's own) and `Binding::field(prop, actor,
component, field)`, with `prefix`, `suffix`, `scale`, `decimals`, `invert`
and `two_way`, write the `Bind` JSON the host parses as `Vec<UiBinding>`;
`typed_bindings_parse_as_the_hosts_bindings` parses the text the prelude's
own test pins, so the two can't drift.

A scene's own interface (`World.interface`, and the `Interface` scene
component's `screen`) is a `UiScreen` too, saved in the scene file the way
a `.blockui` holds one. The flat form from before UI v2 no longer loads:
`ui_tree::screen_only` refuses a scene whose interface has `widgets`, and
`load-interface-asset` refuses such a file. `UiDocument` lives on only as
what `lower` produces for the runtime and the designer, and as the shape
`UiEdit`s apply to; `ui_layers::scene_interface` lowers the scene's screen
when it composes the run's interface.

The designer edits either the scene's interface or one of the screens the
scene or game lists (the toolbar's Editing picker, `UiDesigner.target`).
Both start from the screen lowered (`screen-document` shows the same thing
for a file; the GPUI designer and the web studio lower
`world.interface` themselves), and commit writes `UiScreen::from_edit`
back: the edited flat document read as a tree, with
each expanded instance folded back into a reference when lowering the fold
gives the same widgets, and the screen's inputs kept. A file edit is not a
document change, so it has no undo step yet; the scene's own screen is,
and undoes like any scene edit. `set-interface` still takes a flat document
and stores the tree it reads as.

## Interface editor

Plan and progress: `docs/interface-editor-plan.md`. The Interface workspace
(`UiDesigner.qml`) draws no layout of its own: `preview_interface` runs the
document through the player's retained widget renderer in an idle design
session and the reply carries each widget's computed transform, size, clips,
visibility and paint order, tagged with a document revision and viewport
generation. QML picks and draws handles from that geometry only.

Edits are `blockloom_core::ui_framework::UiEdit` (`apply_edit` validates and
swaps atomically): `Move`, `Resize`, `SetProperty` (canonical paths),
`Reparent` (free or flow), `Reorder`, `Create`, `Delete` and `Duplicate`. A
gesture is `begin_interface_edit` -> `update_interface_edit` (replaces the
draft, never saves) -> `commit_interface_edit` (one undo step) or
`cancel_interface_edit`; the same commands serve shell and MCP. `Create`
appends a widget (a Canvas parent forces it free, any other parent flow),
`Delete` removes the subtree and clears `scroll_target`s into it, `Duplicate`
copies the subtree after the original as `new_id` and `new_id.<old id>`,
remapping parents and `scroll_target`s inside the copy only. Blocks and
scripts that name the original ids are not rewritten. `set_interface` stays
the whole-document import path. The hierarchy is a tree built in QML from sibling order (`treeRows`) with search and fold state; Lock (`lockedIds`) is editor-only and never saved. `UiDocument.version` (`UI_SCHEMA_VERSION`) is stamped by `migrate()` on load and in `set_interface`; a newer document is refused by `validate`, not rewritten. Editor hide travels as `InterfaceDesign.hidden` and only affects the design preview. `Batch` applies several edits atomically; `property_metadata()` (`interface-properties`) is the table of `SetProperty` paths and is kept in step with `UiPropertyEdit` by a test. Selection is `selectedId` plus `extraIds` in QML (Shift-click, marquee) and Delete/Duplicate send one `Batch`. Group drag, Align and Space H/V (`arrange`) compute in QML from runtime geometry and send a `Batch` of `Move`s. Content and style fields (`style`, `class`, `bindings`, `items`, `tooltip`, `scroll_target`, `tab_index`, `transition`, `element.range`) plus `SetDocument` and `SetClass` are typed too, so `set_interface` is only the import path. Committing with a design session open sends no `Load`. A new edit shape needs the `update-interface-edit`
summary in `shell.rs` and a case in `tst_InterfaceViewport.qml`'s mock backend.

The designer loads `interface_properties` on start and `applies(path)` hides inspector rows that do not suit the selected widget kind (Modal, scroll target, Items).

The workspace is split by view, all driven by the `designer` root in `UiDesigner.qml` (selection, gestures, snapping, typed edit helpers): `UiPalette` (grouped, searchable kinds), `UiHierarchy` (tree, hide/lock, arrow keys), `UiToolbar` (a wrapping `Flow`), `UiViewport` (frame, rulers, overlay, handles; its colours are named tokens), `UiInspector` (foldable `UiSection`s, a document panel when nothing is selected, one "Advanced (JSON)" property) and `UiTimeline`. New files are listed in `build.rs`. Side panels have min/max widths and drag handles so the designer fits 1100x700 (`test_panels_fit_a_small_window`). Fold state and the preview size persist in QML `Settings` when the app has an identity. Every inspector write is a typed `SetProperty`/structural edit (`world_actor` is typed too); `set_interface` is import only. An edit attempted during a gesture reports through `error` rather than being dropped. `interface-overrides` (`interface_overrides`) lists what a component instance changed, `ResetField` puts one of those fields back, and `Rename` changes a widget id (parents, scroll targets and animation tracks follow). `update-interface-edit` takes `patch=true` and then answers with `UiPatch` (`document` without widgets, `order`, changed `widgets`); the designer applies it with `applyUpdate`. Move, resize, snap, align and reparent arithmetic is in `UiEditMath.qml`, a plain object over `InterfaceGeometry.qml` (tested in `tst_InterfaceMath.qml`). A transaction holds only the interface document it started from; `UiDocument::with_edit` is one clone and one validate, `validate` walks each parent chain once, and `scale_tests::timings` prints the 1,000 and 10,000 widget cost. `ui_framework.rs` keeps the model and `ui_framework/` holds `animation`, `edit`, `prefabs`, `rich_text` and the tests; everything still re-exports through `ui::`.

Components: `UiEdit::SavePrefab/InstantiatePrefab/DeletePrefab/DetachInstance` over `UiDocument.prefabs`; an instance root has `instance_of`, updating rebuilds instances but keeps widgets changed from the old source, and a missing prefab fails validation. Image widgets take `UiPaint.image_fit` (`Stretch`, `Sliced{border}`, `Tiled`), applied in `overlay.rs::image_node`.

## Interface effects and animation preview

`UiFx` (opacity, offset, rotation) is visual state laid over an element after
layout: `UiWidget.fx` holds the authored start (typed edit path `fx`), and the
`Opacity`/`OffsetX`/`OffsetY`/`Rotation` `UiProp`s write it at run time and are
animatable tracks. It composes with the anchor without touching its
`UiTransform` translation: offset adds to the margin (anchored), insets
(absolute) or relative insets (flow child) in `layout_node`, rotation sets the
same transform's rotation (`overlay::apply_fx_rotation`), and opacity
multiplies down the tree (`UiManager::opacity_of`) into background, border,
shadow, image and text colours. Not faded yet: slider tracks and fills.
`InterfaceDesign.world` (default true, `PROTOCOL_VERSION` 38; the toolbar's "World behind") false hides every actor for the preview only (`ui_design::hide_world`). `InterfaceDesign.animation` (`{name, time}`, `PROTOCOL_VERSION` 37) freezes a
document animation at a time in the design session through
`UiManager::sample_animation`; the editor's timeline Preview/scrub uses it and
pauses editing while it is on. Nothing is saved.

## Shared interface core

`blockloom-ui` is study 091's core: the player's layout without Bevy. It
mirrors `ui::layout_node` and `overlay::draw_ui` (`widget.rs`), Bevy's style
conversion, rounding and transform composition (`style.rs`, `layout.rs`) and
`bevy_text`'s measure (`text.rs`, FiraMono registered under the same alias), so
a widget lands on the same rect with the same line count.
`ui_parity::the_core_lays_every_fixture_out_where_the_player_does` lays eleven
screens (gate HUD, modal, inventory, scroll menu, German and Japanese
settings, rich text, a 200-row list, every kind) at three window sizes, scale
1 and 2 and text 100% and 200% through both and wants 98% within 1 px with
every line count equal; it was 100% when added. `tests/scale.rs` and
`tests/bind.rs` hold the timing gates (`--release -- --ignored`). Neither
Parley build carries ICU4X's Chinese/Japanese segmentation model (each logs
that it is missing), so neither breaks Japanese by dictionary. Taffy's rounding is switched off and `Interface::placed`
does it with Taffy's own formula, so a one-label relayout doesn't walk the
whole tree. The player places its widgets from the core (below); `bevy_ui`
still draws them.

`tree.rs` is the screen as it runs: `Screen` holds each widget's live state
(the pure half of `UiManager`: `show`, `set`, `hide`, `delete`, visibility up
the parent chain, paint states, variants, two-way binding writes) and
`Screen::settle` does what `ui_systems::collections` does (tab pages, a
scrollbar's span, pooled `::row:` widgets). `Screen::lay_out` settles,
lays out, then settles again with the laid-out heights until nothing moves.
`paint.rs` is the theme palette as sRGB arrays. The drift test now runs the
core from the document alone, and
`ui_parity::the_core_screen_model_holds_what_the_player_holds` wants every
widget, paint, value and visibility equal to the player's after its systems
run. `tests/gates.rs` holds the Phase 5 gate screens against the core. `input.rs`
is the input rules: `Screen::hit` (the `UiManager::hit` walk), `pointer`
(hover, press, release, drag, slider drags, the tooltip), `navigate` (the
D-pad's spatial score from `ui_systems::navigation`), `activate` and
`focus_order`, each answering a `Fired` list the engine turns into events.
`ui_parity::the_core_hits_what_the_player_hits` probes a 48x36 grid on every
fixture with the player's own boxes.
`frame.rs` is the draw list: `Screen::draw` walks the laid-out parts back to
front and answers `Rect` (fill, radius, border, shadow), `Image`, `Text`
(Parley's glyph runs as positioned segments with a look per rich-text run) and
`Clip`/`Unclip` around a list's rows, all in physical pixels. It follows
`overlay::draw_ui`: a bar's track and fill come from its normal style, a
radial bar is the same 64 turned dots, a toggle's lamp follows its border
color, and everything fades by `opacity_of`.
`ui_parity::the_core_draws_the_fills_the_player_paints` wants every visible
box the player fills to carry the same color in the core's list.
`a11y.rs` is what a screen reader sees: `Screen::access` answers an AccessKit
`TreeUpdate` with one node per shown widget (spacers fold away) under a window
node, each with its role, label, value or range, toggled or expanded state,
tooltip as its description, physical bounds and the actions it takes, the
topmost modal marked modal, and focus on the typing or D-pad focus.
`Screen::act` turns an AccessKit request back into the same `Fired` list:
click activates, focus moves the D-pad focus, increment and decrement step a
slider (a twentieth of its range with no step), set value types or slides.
Node ids are FNV-1a of the widget's name, so they survive a relayout.
`describe` is one widget's node without bounds or children, so the Bevy
player and the core say the same thing. A widget's `access` (`UiAccess`, the
designer's Screen reader section) is what its author wants heard over what
its kind says: a spoken name of one line up to 200 characters, and a role
(heading, button, link, image, text, group, status, alert, or decoration,
which hides it and what it holds).

A widget's `touch` (`UiTouch`) makes it an on-screen touch control that holds or
pushes an input action, and `touch_only` shows it only while the player uses
touch. `on()` is the one test of whether a widget itself is showing. A stick's
knob moves through `shift()`, beside the author's own offset effect. A control is
a button or a slider to a screen reader, named after its actions when it only
shows a picture. `UiPaint.image` gives an Image widget another picture in one
state, such as pressed. Both designers edit these in their Touch section. How
they press is in On-screen touch controls in `docs/architecture/shipping.md`.

The Bevy player hands each widget entity an `AccessibilityNode` from
`describe` (`ui_access::describe_widgets`, `PostUpdate` after
`AccessibilityUiSystems`, only once a screen reader has asked), with bounds
and a transform placed as `bevy_ui` places its own, and points `InputFocus`
at the typing or D-pad focus; `bevy_winit` sends the tree to the system's
screen reader. A widget's own parts that Bevy describes (an image's picture)
are hidden. `ui_access::act_on_requests` does the same as `Screen::act` for
the requests that come back.
`anim.rs` is motion. `Screen::play_animation`, `step_animations` and
`sample_animation` run the document's keyed animations through `set`, as
`UiManager` does. A widget's `transition` is a pass over the draw list:
`Motion::apply` eases its own fill from what it showed last frame with the
player's smoothstep, grows it in about its centre when it comes back into
view and keeps its last draws to shrink it away when it leaves. `DrawList`
carries a `Span` per widget for this. Unlike the player, a transition doesn't
tween a size change: the core lays the new size out at once.

The GPUI designer's stage (`blockloom-gpui/src/interface/stage.rs`) is the
first painter on the core. Each frame it takes the document with the
timeline's samples and any drag's draft move or resize applied, drops the
widgets the hierarchy hides (and what is inside them), lays it out with
`Screen::lay_out` at the reference size times the zoom times the window's
scale, and paints `Screen::draw`'s list in one GPUI canvas
(`stage/drawn.rs`): quads with drop shadows, turned boxes as paths, words
shaped with the core's own Fira Mono at each segment's baseline (turned words
as an SVG sprite) and clips as content masks. Images are a tinted stand-in
until the stage loads them. Picking, the resize grips, the cursor and the
arrange panel's extents all read the same placed boxes, so a widget is
grabbed where it is drawn. Web Studio compiles the same module. The runtime
design session still serves the "World behind" composite.

The Bevy player's bindings (`ui_systems::bindings`) run on the core's
`Bindings` table instead of reading every binding every tick. The table is
rebuilt only when `UiManager::bindings_revision` moves (a widget shown,
deleted or rebound, a load). A tick then reads just the sources marked since
the last one: the names `Variables::take_touched` lists as written (any
actor's slot of that name; a load, roll-back or actor copy marks everything),
the actors whose `CustomComponents` Bevy's change detection saw change, a
person's two-way writes, and `UiManager::rebind`: widgets a script, a hide or
a person's input wrote over, so the bound value is put back the next tick as
polling did. With the designer open that list folds into `rebind_all` past
1,024 entries.

The Bevy player places every widget node from the core
(`ui_core::place_from_core`, in `PostUpdate` before `UiSystems::Prepare`).
It reads the core's widgets off `UiManager` (`ui_core::widgets`), lays them
out with the camera's viewport, `UiScale` folded into the scale factor and
the device insets, and only when one of those changed. Each node is then made
absolute at `Interface::locals`: the unrounded box in its parent's padding
box. Taffy rounds from the same unrounded numbers, so Bevy lands on the
core's box, and `ui_parity::the_player_placed_by_the_core_lands_where_the_core_says`
wants every fixture widget within 1 px with equal line counts (100% when
added). The anchor's self-shift and the rotation stay in each node's
`UiTransform`, as before. A widget with a running `UiTween` keeps the size its
tween writes, since the core doesn't tween sizes. Scroll offsets are still
`bevy_ui`'s `ScrollPosition` on the list, applied over the placed rows, so
the widgets it hands the core scroll by 0. In the core, a list's `scroll`
moves its children up in `Interface::placed`.

Text size follows the person: `Screen::set_text_scale` and
`UiManager::set_text_scale` multiply every widget's text size by 1 to 2. Loom
takes it from the browser's own font size over 16px; the desktop player reads
`BLOCKLOOM_TEXT_SCALE` until players have a settings screen.

`play.rs` is the core's player for a target with no `UiManager` of its own.
`Player` loads a scene's screens (`ui_layers::scene_interface_from`), follows
the engine's interface effects (`apply` answers whether it took one), takes
the pointer, D-pad and confirm, the screen reader's requests (`act`) and the
bound values (`bind`), and `frame` answers a new draw list only when
something moved. What a screen does comes back as `Act`s: fire an event,
write a variable, or an error for the log. `paint_json` is that list for a
page (`{scale, items}`, each item a kind letter, the centre-based transform
`[a, b, c, d, e, f]`, the size and CSS colors) and `access_json` the AccessKit
tree with every node id as a string, since a 64-bit hash doesn't fit a
JavaScript number; `action_json` reads a request back the same way.

The browser player (`blockloom-gpui/web/src/preview.rs`) runs a `Player`
beside the VM. Packed screens and stylesheets are Library files named by
`ui_layers::packed_id` (a hash of `ui:` and the file name), because a Loom
game names them by file name only: Loom refuses folder paths in what it
publishes. `setUiViewport`, `uiPointer` and `uiAct` take the page's view,
pointer and mirror requests before a step, a press the interface takes
doesn't reach `click`, and `interface()` hands over the paint with its
`access` tree when it changed. The Loom export (`loom_export/interface.rs`)
packs each scene's screens and stylesheets that way and renames their paths
to file names; two files with one name are refused. Loom's page
(`apps/loom/public/interface-paint.js` in blockworked.com) paints the list on
a canvas over the game and keeps an invisible copy of the access tree in the
page, positioned at each node's bounds, for screen readers. Images are still
a tinted stand-in there, and component bindings read nothing on the web yet.

`edit.rs` is typing and the wheel. `Screen::edit` applies `TextEdit`s (insert,
delete either way, caret steps with or without selecting, home, end, select
all, an input method's preedit and commit, release) to the focused input with
the player's caret rules, and fires a change when its text moved. Control
characters are never typed. `Screen::wheel` scrolls the list under a point
by that many pixels, stopping at its ends, and fires a `scroll` event. A
page sends them as `uiWheel(x, y, dy)` and `uiEdit(json)` (`play::edit_json`:
an array of `["insert", text]`, `["backspace"]`, `["step", delta, shift]` and
the rest, 256 at most), and the paint carries `typing`, the focused input's
box in CSS pixels or null. Loom puts a hidden text field over that box, so
keys, pasting and input methods (and a phone's keyboard, as it is focused
inside the tap) go to the core. The page mirror for screen readers is built
only after the person turns it on with the first button a screen reader
reaches, and stays on for them; `setUiTextScale` takes their text size.
