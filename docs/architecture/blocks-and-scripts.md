# Blocks, scripts and compiled logic

Declared block verbs, Rust and guest-language scripts, the sandbox, and blocks compiled to native code. Split out of `CLAUDE.md`; the index there lists every page.

## Finding and configuring a block

The desktop and web editors share the GPUI palette in
`blockloom-gpui/src/palette.rs`. The exported rows in `palette.json` supply
the labels, defaults and slot IDs. For a new built-in, add a description,
search words and optional comma-separated aliases in `palette/guide.txt`.
The vocabulary controls availability by dimension. A request like
"move left" in `palette/goals.rs` resolves to a regular block and patches
its initial inputs. Blockstitch keeps that draft separate from other
searches and the category draft. No new instruction type is saved.

`palette/inputs.rs` derives choices from the actor and project. Discrete
choices use stored keys and display labels. Open inputs accept suggestions,
a typed value or a nested expression. Project resources come from
`palette/assets.rs` on desktop and the Studio project on web. Rebuild
suggestions when the project changes. The palette audit tests check the
rows, choices and presets against the wire format in both dimensions.
Run `node blockloom-gpui/check-blockwork-parity.mjs /path/to/Blockwork`
to compare the shared rows after a catalog change.

## Block verbs

`vr_performance` reads the local headset's display and frame timings from
`Sensors.performance.vr`. The **set render setting** block accepts
`VrMode` and `VrRefreshHz` in the VM and compiled logic. Scripts can call
`set_vr_mode("Performance")` and `set_vr_refresh_hz(0)` to follow its
target. A numeric override survives mode changes until cleared. See
[graphics modes](vr.md#graphics-modes-and-frame-timing).

`blockloom-core/src/verbs.rs` declares a block once: a `VerbSpec` with a
snake_case `name` (saved in documents and called by scripts, so never
renamed), a `label` with `{arg}` where each slot goes, typed `VerbArg`s
(`Number`, `Text`, `Bool`, `Actor`, `Choice`, `Any`, each with a default),
the palette `category` and `section`, and a shape: a statement, a
reporter with a `read` fn over the published snapshot, or a statement that
`Waits { until }`: its strand goes on once the reporter called `until` says
yes, from the next tick on (`vm/program.rs` lowers it, so compiled logic
waits the same way). A script calls it like any statement and asks the
reporter itself. Every surface reads
that row. A statement is the one `InstructionKind::Verb { verb, args }`
(slot ids `PluginArg:i`), `Action::Verb`, `Act::Verb` (`ACT_VERB` 132 in the
logic ABI) and `ACT_VERB` 162 in the script ABI; all of them hand their
evaluated args to `verbs::effect`, which checks and coerces them (an
`Actor` becomes an id, a missing arg its default, a bad one an error) into
`Effect::Verb { actor, verb, args }`. A reporter is the `Verb` operator
(first arg the verb's name), answered by `verbs::read` for the VM, compiled
logic (through the generic sense read) and scripts (`READ_VERB` 76,
`TEXT_VERB` 36). Scripts also get a typed method per verb, generated into
`script/verbs_gen.rs`; the guest crate has `verbs::call/read_number/
read_text` and C has `BL_ACT_VERB`. The vocabulary (`blocks` in the shell,
`blockloom://blocks` in MCP) lists them under `verbs`. The desktop and web GPUI hosts
read verb names, purposes and choices directly from their specs. The
first argument of a saved reporter is its selector. The corresponding
palette draft omits the selector, so nested picker paths must account
for that offset. The vocabulary exposes Turn and SetRotation in both
dimensions. A flat draft uses Z and omits the axis selector.
The runtime acts on a statement by
name: `crate::verbs::calls(&effects, "name")` in a system of the module that
owns it. So a new block is one row, one runtime system, and `BLESS=1 cargo
test -p blockloom-core --test verbs`; no ABI constant. `logic::tests::
declared_verbs_match_the_vm_through_the_player_boundary` holds the VM and
compiled halves together.

The first verbs are generic component access: `set_property` and
`property` take a registry path (`Light.intensity`, the wrapper key of a
one-spec component may be left out, `registry::resolve_component_path`).
A write lands in the run's copy of the actor (`Engine::set_live`, looked up
before the document by `Engine::actor`, cleared on every rebuild) and
re-attaches components built only when attached (Look, Body, Sprite,
Camera, Render); the rest read their spec each frame. Reads go through
`ActorSense::spec`, an `Arc` of the actor's components shared from
`Engine::spec_of`, whose `ActorSpec` serializes each component once, so a
read is about 0.5 us against 25 ns for `my x position` (release,
`verbs::cost`); keep typed verbs for hot reads. `screen_open` answers `is screen open?` from
`Sensors::screens`. Place, Script and Parent refuse a property write.

## Checkpoint commands

The bridge and supply starters have one Controls actor. Each strand contains
`WhenKeyPressed` followed by a `checkpoint_command` or
`checkpoint_decision` verb with literal choices. Q, W and E start as save, fork and switch. The native keys C, D, F,
H, I, N, P, S, T and X stay reserved. One optional Rust system can add
letter bindings. This is its complete supported form.

```rust
use blockloom::*;

fn event(game: &System, event: &Event) {
    if let Event::Key(key) = event {
        if key == "j" {
            game.checkpoint_command("save");
        }
        if key == "m" {
            game.checkpoint_decision("cart_delivered", "right", "left");
        }
    }
}

blockloom::export_system!(event = event);
```

A decision checks a fact on the recording named by the current branch's
imported note. The first action runs if the fact is true and the second
runs if false. Both cases require an authorized note. Without one, the
room refuses the command and the turn stays put.

Choose `bridge_intact`, `cart_delivered` or, in Supply, `depot_full`.
Allowed actions are `left`, `right`, `cut` and, in Supply, `advance`.
The current room still checks the action. For example, a courier cannot
cross a gap using evidence of an intact bridge. The receipt covers the
note identity, fact and both actions.

Repeat the inner if for other keys. The room compiler in
`blockloom-core/src/checkpoint_room/rules.rs` accepts this restricted
source form and the generated single-line equivalent. Play and Build lower
the handlers to the same table as blocks. They reject duplicate keys,
other code and executable state. No guest runs at the cut. A command requests
the same checked action as the keyboard and cannot grant permission, choose
a receipt, bypass travel or issue a second payout. Ordinary games do not
expose the checkpoint palette.

### Checkpoint shapes and dialogue

The scene opt-in supports up to 64 2D square and ball actors. A shape can
be static or handle a letter followed by one literal action. **Show myself**,
**hide myself** and **set color** edit the actor. Distinct actors can use
the same letter to change their looks in one turn. **Say** sets the current
line. A **checkpoint room** block can choose a history or evidence command.
The same reserved letters apply. Use one handler per letter on each actor.
Only shape edits may share a letter across actors.

On a shape, **if recorded visible offer ... reply ...** offers a choice
when the imported recording shows that particular actor. Choose **hidden**
for the opposite test. Selecting the key checks permission and the pinned
fact again. The turn stores the key for the line. It never copies the
recorded shape into the present. Replies can contain up to 72 characters
and choices up to 32. Scripts and other block sequences are unsupported
in this mode. See the [lighthouse walkthrough](../checkpoint-forks.md#build-a-lighthouse-from-empty-2d).

## Playmode tests

A test is a strand under `when test runs [name]` (`InstructionKind::WhenTestRuns`,
`Trigger::Test`, `Event::Test`). It ends with the verbs `pass test`, `fail test
[reason]` or `expect [condition] else fail with [message]`, which outside a
test run do nothing. `blockloom-runtime/src/playtest.rs` runs each test in a
fresh headless world (`simulation::headless`, built from the document the way
Play builds it, at the project's fixed rate): the green flag is pressed, then
the test's own event fires, and `judge` reads each step's effects before they
are cleared. The first `pass test` passes; `fail test`, a false `expect` or any
block error fails it; no verdict within the tick limit (600 by default) fails
it too. Tests run on the VM, and scripts never see the test event. Every actor's
test of one name is the same test.

`blockloom-runtime --test <folder or pack file> [--name N] [--ticks N]` prints
one JSON outcome per line and exits 0, 1 (a failure) or 2 (nothing to run).
The shell's `run-tests` (and the editor's Run > Run playmode tests) writes the
open document to a temporary pack, runs that, answers `{passed, failed,
tests}` and puts one line per test in the run log, so unsaved edits are what
gets tested.

## Scripts

An actor's `Script` component names a real `.rs` file under the project's
`assets/scripts`. It is a normal crate root: it links against one generated
crate, `blockloom`, and names its entry points with `blockloom::export!`.

`blockloom-core/src/script/` owns the build. `abi.rs` is the C boundary and is
compiled *twice* - once into `blockloom-core` as the host's view, and once, as
text, into the `blockloom` crate the script links against - so editing it
changes both halves at once. `ABI_VERSION` must go up whenever it does, since
a script built against an older one is still sitting in somebody's project
folder; the runtime checks it before calling in. `prelude.rs` is the API over
that boundary and is script-side only. Building is two `rustc` runs and no
network - the `blockloom` rlib, then the script as a `cdylib` - cached in the
project's `.blockloom/build` against the source, the toolchain and the ABI.
There is no Cargo, so a script gets `std` and nothing else.

[Hex crossing](../../plugins/voxel/samples/hex-crossing/README.md)
builds a native actor script from a pure rules module and an input adapter.
It consumes each button press in `Event::Action`, since one input frame may
span several fixed ticks. It samples held drags in `tick`. The project
saves an ordered route and edit log in one actor variable, checks it on
startup and leaves incompatible data intact. Its six movement directions
belong to the project. The underlying VOXEL terrain uses cubic addresses.

For WebAssembly and Android, both crates remap project paths to relative
names and the toolchain directory to `/rust`. Android applies the same
mapping to compiled blocks. The cache stamps include the remapping version
so a new export rebuilds older modules. This covers compiler-generated paths.
A string a script author writes into a game stays as written.

The editor compiles scripts on Play (`commands::build_scripts`) so rustc's
errors land in the run log against the script's own line numbers; the runtime
only ever loads what it finds. **Scripts therefore need `rustc` on the machine
that presses Play** - a packaged install carries one in `tools/rust` beside the
editor (`script::bundled_rustc`, or `BLOCKLOOM_RUSTC`), which wins over PATH; a
linker is still the machine's own. The boundary is three calls, not one per verb, so adding
something a script can do is a new constant in `abi.rs` rather than a new
field in `HostApi` - which would break every script already built.

A script reads the world through the same frame snapshot the reporter blocks
read (`sense`) and everything it does comes back as a `vm::Effect`, applied by
the same systems. So a script and a canvas can drive one actor between them,
and reading straight back after a write gives the old value, exactly as it
does in the block editor.

A script has three entry points, any of which `export!` fills in empty:
`start`, `tick` and `event`. `event` hears what the hat blocks start on:
`Engine::fire` queues each event while scripts run (`script_events`), and
`step_scripts` hands them over before `tick` as a `ScriptEvent`, a kind
(`abi::EVENT_*`), four numbers, and words read back through `TEXT_EVENT`,
since a web host can't hand a string into the script's memory. Messages,
keys, actions, touches and interface events reach every script; clicks,
collisions, particles and animation events only the actor they name.

The host sends player join and leave events to scripts with the one-based
player number as their subject. Player and input reads use the same sensor
snapshot as blocks. For a staged MCP shell, the guest kit and bundled
compiler live beside the original shell.

A panic inside a script is caught by `export!` and
logged rather than being allowed to cross the C boundary, which would abort
the whole game window.

## The shared script host

What a script reads and asks for lives in `blockloom-script-host`, a crate with
no Bevy in it: the `number_for`/`text_for`/`act_for` answers over the `sense`
snapshot, `Asked` and `ScriptEvent`, per-actor script storage, the native
`HostApi` table (`call_native`) and the wasmi sandbox (`sandbox::WasmScript`,
which builds for every target, a browser included). A player sets where run-log
messages go with `set_messenger`, opens scripts its own way and applies what
comes back. `blockloom-runtime/src/script.rs` keeps only the loaders (native
libraries and the page's compiled modules) and re-exports the rest, so Loom's
browser player can host scripts and game systems with the same crate.

## Script sandbox and guest languages

Besides the native `cdylib`, a script can run as a core wasm module under
wasmi (`blockloom-script-host/src/sandbox.rs`, the shape web builds already
ship): only the three `blockloom.read_number/read_text/act` imports (WASI and
anything else is refused at load), a 64 MiB ceiling, fuel per call, and a trap
or empty tank stops that script with an error effect, not the run. A browser
runs web builds as its own WebAssembly, which nothing outside can interrupt,
so `compile_for` meters every wasm32 build (`blockloom-core/src/script/meter.rs`):
an exported `blockloom_fuel` global loses the instruction count of each
straight run of code as it starts (a function, a loop pass, an `if` arm, the
code after a block's `end`), so only code that runs is charged, and the
module traps below zero. The web player fills it with the same budget the
sandbox uses (10 ms of work for `tick`/`frame`/`ui`, 50 ms otherwise, and
`BOOT_CALL_FACTOR` times that for a component's first call, where a managed
runtime finishes booting) and reports a spent budget like the sandbox does.
The C# host initializes Mono's UTF-8 reader during startup so the first
event that reads text stays within its normal budget. Play builds
the wasm beside the native library when the machine has the target's std;
`ScriptBackend` (`engine.rs`) loads native first and falls back to wasm
(`BLOCKLOOM_SCRIPT_BACKEND=wasm` flips it). The browser uses WebAssembly.
Android compiles Rust actor scripts to native libraries per ABI. The frozen `blockloom:script@0.2.0` WIT world is
`blockloom-core/src/script/wit.rs`, and drift tests refuse an ABI verb with no
mapping (a `wit-parser` test also resolves the text). Guests live in
`blockloom-script-guest`: the Rust crate (`src/`, `templates/minimal.rs`), a
freestanding C binding (`c/blockloom.h`, `templates/minimal.c`, built with
`clang --target=wasm32 -nostdlib`; its verb numbers are held to `abi.rs` by
`c_header_covers_every_abi_verb`) and a Python component
(`templates/minimal.py`, componentize-py; `python/blockloom.py` is one stable
import over its generated modules), a JavaScript component
(`templates/minimal.mjs`, componentize-js; TypeScript compiles to it first) and a Go one
(`templates/minimal.go`, TinyGo wasm-unknown + wasm-tools, the `wit-bindgen-go`
tool pinned by `go.mod.template`/`go.sum.template`), a C# one (`csharp/`, Mono on wasi-wasm,
`templates/minimal.cs`) and a Kotlin one (`kotlin/`, Kotlin/Wasm WASI with a hand-written
canonical-ABI binding, `templates/minimal.kt`, wrapped with the WASI preview1 reactor adapter
vendored beside its `build.sh`; the host engine enables WasmGC and exceptions for
it). Each has a `build.sh`. Runtime tests build the Rust and C
templates and hold their effects to the WAT fixture's.

Component-model guests (Python, TypeScript, Go, ...) emit wasm components,
which wasmi cannot run, so desktop builds host them under wasmtime
(`script_component.rs`, cargo feature `components`, default on, absent on
wasm32 and Android). The guest imports the typed interfaces and exports
`entry`; each import is a thin wrapper over the same `number_for`/`text_for`/
`act_for_asked` the other backends use. Sandbox: 256 MiB, fuel per call, empty
WASI context. A script path ending `.wasm` is prebuilt: Play does not run rustc
on it and `ScriptBackend` loads a component under wasmtime or a core module
under wasmi. Compiled components are cached per process and under
`.blockloom/build/components` (first load of CPython or QuickJS is seconds),
and `wasi:http` is defined as traps. Android runs C and prebuilt core modules
under wasmi. `android::modules` plans the portable and native files, rejects
component languages and detects script name collisions before compilation.

The web player has no component host either, only the browser's own
WebAssembly. A core module (a C script's, or a prebuilt core `.wasm`) ships
flat in `.blockloom/build/` under the name a Rust script of that name would
have, where `web::script_module` finds it, with the work budget
(`meter::instrument`) the player needs. A component is turned for the
browser when the game is built (`script/web_component.rs`, the bindgen `jco
transpile` runs): its core modules and the JS that wires them land in
`.blockloom/build/components/<name>/`, each module that holds code metered
the same way. The page compiles every core module as
it does a script's, and the JS rides as a game file: a function body that
returns jco's synchronous `instantiate`. The player hands it
`blockloom-runtime/src/script_web_component.js`, which answers each
Blockloom import through the same `number_for`/`text_for`/`act_for` and a
WASI that grants what the desktop's empty context grants (console output,
clocks, random numbers; no files, network or environment). Python,
JavaScript and TypeScript carry a whole interpreter (Python about 17 MB,
JavaScript about 11 MB), so a web build says how much each such script adds
(`Build::warnings`, logged after the build), and the editor says so when one
is made; C# comes to under 3 MB, Go and Kotlin to 2 MB or less.

A desktop build builds each guest script through `lang::build_guest`, as Play
does, and ships its module (`copy_scripts`).

A script's language is its extension (`blockloom-core/src/script/lang.rs`):
`.rs`, `.c`, `.py`, `.ts`, `.mjs`, `.go`, `.cs`, `.kt`, plus `.wasm` for one
already built. Only Rust goes through rustc. Every other language is a guest
build: Play partitions the actors' scripts, hands the guests to
`lang::build_guest`, and that runs the language's own toolchain through the
guest kit's `build.sh` (C is one direct `clang --target=wasm32`) into
`.blockloom/build/guest/<name>.wasm`. A stamp beside the module (ABI, language,
source hash and, for C#, the managed bindings) reuses the last build.
`Language::available` checks each
toolchain's programs on PATH and says how to get a missing one
(`install_hint`), reported once per language in the run log rather than once per
script, and Play carries on: blocks still run. Blockloom Hub downloads every
language's toolchain but Rust's on request (Script languages on an editor's
page, or `blockloom-hubctl add-script-language <id>`), pinned to the versions
CI builds with, into `script-tools/` in the Hub's folder, which every
installation shares (`blockloom-hub-state/src/script_tools.rs`). A build runs
its programs through `lang::tool_command`, which searches those folders
(`TOOL_BIN_DIRS`, under `BLOCKLOOM_SCRIPT_TOOLS` or the Hub's own) ahead of
PATH and sets `WASI_SDK_PATH`, `JAVA_HOME` and `DOTNET_ROOT` when the machine
doesn't, so the Hub's copies come first and a machine's own toolchain still
works for a language the Hub hasn't added. The Hub has them for Linux and macOS; the guest build scripts
need bash, so Windows isn't covered yet. `ScriptBackend::is_built`/`load`
look for a guest script's module at `lang::guest_wasm_path`, opening a component
under wasmtime and a core module under wasmi, so nothing about running one
differs from a prebuilt `.wasm`. `create-script` takes a `language` (its name or
its extension, Rust by default) and copies that language's
`blockloom-script-guest/templates/minimal.<ext>`; the kit is
`BLOCKLOOM_SCRIPT_GUEST`, else `script-guest/` beside the editor (release
packages copy it there, `scripts/package-release.py`), else the repo's own
folder. A runtime test builds `templates/minimal.c` through
`build_guest` and opens it through `ScriptBackend`, holding its effects to the
WAT fixture's. `every_guest_language_builds_and_runs_its_template` does the same
for each component language whose toolchain is on the machine (C# also needs
wasi-sdk at `WASI_SDK_PATH`); the CI `guests` job installs every toolchain at a
pinned version and sets `BLOCKLOOM_REQUIRE_GUESTS`, so a missing one fails
instead of skipping.

The script editor treats every language alike. `check_script` builds a guest
through `build_guest` (rustc only for Rust), and `script_diagnostics` hands a
guest to `guest_ide::diagnostics_for`, which pins its toolchain's errors to
their lines: the `file:line:col` form (clang, TinyGo, esbuild), Kotlin's
`e: file://...`, C#'s `file(line,col)` and a Python traceback, matching the
script's own name or the copy its `build.sh` makes. `format_script` runs the
language's formatter (rustfmt, gofmt, clang-format for C/C#/JS/TS, ruff or
black for Python; Kotlin has none). Lint (clippy) and completion stay Rust
only. `add-script` takes a `language` like `create-script`, and the GPUI
script dialog asks which language a new script is in.

## Game systems

A project's Systems list (`project.systems`, `blockloom-core/src/systems.rs`)
holds script entry files that run once per fixed tick with no actor: a wave
director, scoring, match rules. Each row has a stable id, a path under
`assets/scripts/` in any script language (or a prebuilt `.wasm`), an enabled
flag and the scene ids it runs in (none means every scene). List order is
execution order. A missing list means no systems, and `systems::validate`
refuses duplicate ids, paths outside the scripts folder, extensions no
language claims and scenes that no longer exist, each with its fix.

Systems run only as wasm: Play, desktop and web exports build every enabled
system, in every scene. Rust compiles to core wasm (`wasm32-unknown-unknown` is
required, and its absence is an error, not a fallback); a guest language
builds through `build_guest` like an actor's guest script, and a missing
toolchain is an error with its install hint. Desktop builds run core modules
under wasmi and components under wasmtime. Prebuilt `.wasm` files load from
`assets/` on desktop.

Web builds package systems like actor scripts. `copy_system_modules` puts
metered core modules in `.blockloom/build/`. For components, `ship_web_guest`
writes the core modules and JavaScript to `.blockloom/build/components/<name>/`.
The page compiles the modules and passes them to the simulation worker.
Android loads Rust systems from `.blockloom/build/wasm32-unknown-unknown/`,
C systems from `.blockloom/build/guest/` and prebuilt modules from `assets/`
through the packaged asset reader. Hosted Loom publishing still refuses
projects with enabled systems.

At runtime (`blockloom-runtime/src/systems.rs`) a world rebuild opens the
active scene's systems fresh after its actors' scripts, so a scene switch
starts them at tick zero with empty data. `SimStep::Systems` runs between
`Scripts` and `PluginFixed`, authority only, `tick` and `event` only (no
`frame` or `ui`). The calls run as `system:<id>`, never an actor id. Events
reach systems through their own bounded inbox (`INBOX_LIMIT`): everything fired
in tick N is heard on tick N + 1, once, in firing order; contacts stay with the
actors touching, and nothing is queued while paused. Each call fills its own
`Asked`; a trap discards that whole buffer, stops the system for the scene and
logs one line naming it, while the others carry on. An ask aimed at the system
itself (say, move, clone or delete "myself") is dropped and reported once.
What a system asks is then applied by `apply_script_asks`, the same path as
scripts. Variable, list and dict writes land at once through the shared
stores, so a read straight after sees them, but each store keeps an undo
journal while a system's call runs (`begin_undo`/`finish_undo`): a trap puts
back every value that call changed before the next system runs.

A system's source uses `blockloom::export_system!(start = .., tick = ..,
event = ..)`, whose functions take a `&System` instead of an `&Actor`.
`System` offers the world-level half of `Actor` (its own data and timers,
globals, lists, dicts, input, `actor(name)`, clone, create, delete, broadcast,
scene switch, log) and nothing that acts on "myself", so most self-asks fail
to compile before the host ever has to refuse them. The host side is the
`SystemModule` trait (`start`, `tick`, `event`, `is_stopped`, each filling the
`Asked` it is handed). `WasmScript` (core wasm under wasmi) and
`ComponentScript` (components under wasmtime) both implement it, and on a
desktop `systems::open_module` picks one by the file's language, so a Python
or Go system runs through the same `run_systems` loop, inbox, trap handling and
self-ask refusal as a Rust one. A guest system has no `System` handle: it uses
the same frozen `blockloom:script` world as a guest script, and the host's
refusal of self-asks is what keeps it off "myself".

The `create-system` command adds a row at the end of the list with a new file
under `assets/scripts/systems/`: Rust from `systems::starter`, or with
`language=python` (any script language) the guest kit's
`templates/system.<ext>`, which logs once and broadcasts "beat" every ten
seconds. The editor's Game systems page picks the language beside the new
system's name. `a_system_in_every_guest_language_runs_with_no_actor` builds
and runs each language's template as a system; `set-systems` replaces
the whole list after `validate`, which is also how a reorder or a toggle is
saved. Both are on the MCP edit list, and `get_studio_state` reports the list.

## Watching blocks run

While a game plays, the open canvas outlines what its blocks are doing:

- **Green** ran since the last report. A loop's body stays lit; a block that
  ran once is lit for a fifth of a second.
- **Amber** is holding a strand up: a `wait`, `wait until`, a glide or tween,
  a call whose body is waiting, or wherever a paused world left the strand.
- **A red marker** failed to evaluate. Hovering it gives the reason, clicking
  it opens the run log on its errors. It stays after Stop, until the next Play.

An actor's clones run its canvas, so they light it too. `vm/program.rs` keeps
the authored block of every compiled step in `Program::sources` (and each
strand's header in `Program::headers`), which is all a report needs.
`vm/trace.rs` is the rest: `Vm::trace_blocks` turns it on for one actor's
canvas, a step then sets one flag, and `Vm::take_block_report` turns the flags
and the live strands into a `BlockReport`. Failures are followed for every
actor and reported once per block and message. An error belongs to the step
that was running when it was raised, so one inside a reporter's body goes on
the block in there, and one in the arguments of its call goes on the caller.
The step loop is compiled once with this and once without, so a game nobody
watches pays nothing for it; `cargo bench -p blockloom-core --bench
vm` times every case both ways.

The editor asks with `EditorMessage::WatchBlocks` and hears back in
`RuntimeMessage::Blocks`, at most five times a second and only on a change
(`world::report_blocks`). The world that runs the VM answers: the integrated
server's thread, or the drawing world when a run plays there. A LAN guest runs
no blocks, so it has nothing to report. `AppState::send_block_watch` keeps the
watched actor in step with the selection, and `block_run` in the state carries
the result (`Event::Blocks` after the first snapshot). `watch_blocks on=true`
turns it on from the shell. **Problems** lists every failed block in the open
scene with **Show block**, whichever actor it is on.

Editor Play always runs the VM, never compiled logic, so there is no compiled
case: native logic only ships in a built game, which has no canvas to light
and doesn't trace. What isn't a block's own evaluation isn't marked either: an
effect the world turns down later (a sound file that is missing) is a line in
the run log, as are script errors. The web Studio doesn't show marks yet.

## Compiling the blocks

`blockloom-core/src/codegen/` emits a project's blocks as Rust source: an
expression becomes an expression, a variable read becomes a call rather than a
hash lookup, and an actor's canvas becomes a function. It is meant for the same
no-Cargo `rustc` pipeline the scripts use, so a built game can carry native
logic beside its native scripts.

A strand can be suspended, so it isn't a straight run of Rust: it comes out as
a `match` over the program counter, over the very same flattened `Vec<Step>`
the VM walks. Straight-line blocks fuse into one arm, and every point the VM
can give the frame back - a `wait`, a `glide`, each iteration of a loop - is an
arm of its own that picks up where it left off. What the VM works out at run
time on a frame stack is known here while emitting, so a `repeat` counts down
in a flat slot the entry table sized and an `escape loop` is just a jump.

One function covers a whole actor rather than one strand, because every strand
and every custom block body live in one step list with one set of numbers, and
a custom block called as a statement is a jump into somebody else's region with
a return address pushed. The VM's `immediate` flag - a reporter body run to
completion in place - becomes a second function over the same steps, with its
own state, so a reporter may call another or itself and the strand's program
counter never moves. Each actor is therefore emitted at most twice, however
many custom blocks it has.

A block's Branch inputs work the same way in both halves. A
`BranchCallBlock` compiles to a `Call` carrying where each branch body
starts, a jump past them, and the bodies inline in the caller's region, each
ending in `BranchEnd`. `RunBranch` (its index settled per block at compile
time) runs the body of the call in scope as a frame of its own, which reads
the scope below that call: the caller's inputs, the caller's branches, and a
`return` in it leaves the block the body was written in. `escape loop` stops
at a branch body's edge, as at a call's. A reporter call keeps its bodies as
canvas JSON in `Value::Call::branches`; `vm::compile` places them in front of
the instruction holding the value (the value then keeps `{"~start": pc}` per
body) and lifting turns the call into an `Invoke` with those starts, so the
bodies run on the strand's own frames exactly like a statement call's.

The rule it has to keep is that a compiled program and the VM ask the world for
exactly the same things in the same order, on the same tick - including the
mistakes, since a bad slot reports itself once and stands a zero in its place,
while a slot that evaluated fine but isn't a number is silently zero.
`tests/codegen.rs` is that rule: it runs a project both ways off one clock,
prints what each one asked for and which tick it asked on, and compares line
for line. Add a block to the emitter and add a case there, or the two halves
drift and a compiled game stops meaning what the played one meant.

The VM caps a strand's slice at 10,000 dispatches. Generated nonrecursive
strands fuse straight-line work without that slice counter. Loops yield each
iteration, but a large batch of straight-line instructions or nested
statement calls can finish earlier in generated native logic. Reporter
bodies have a dispatch budget because they cannot yield.

For global events, `Vm::load` keeps the original hash map traversal for
existing projects. A host can call `Vm::load_authored` to match the native
entry table. The VM starts strands in scene actor order, then canvas strand
order, then copy creation order within each strand. Deleting the original
leaves its copies in their template's slot. A scene switch keeps surviving
actors ahead of incoming ones. A name shared by several actors selects the
earliest live registration in this mode. A targeted event still follows host
delivery order, and restarting a live strand replaces it in place.

The [fixed-tick dispatch fixtures](../reactive-lifecycle-parity.md#global-event-ordering)
cover both policies. Ordering alone does not qualify either scheduler for
multiplayer replay. The dispatch limit, clocks and host callbacks still matter.

`codegen/runtime.rs` is the support code a generated program is built on - the
value type, the operators over it, the `State` a suspended strand is kept in,
and the `Host` trait it asks through. Like `script/abi.rs` it is compiled
twice, once into `blockloom-core` so the tests can hold it against `Evaluated`
and against the VM's own limits, and once as text into every emitted program.
Anything that reads the world or the clock is a question for the host, so
`random` and `current time` go the same way sensing blocks do: one run of a
game has one source of each rather than two that disagree.

Three things shape the emitted code. Every slot is read into a `let` before the
act that uses it, because reading a slot borrows the host and so does handing
it something to do. `and`/`or` take their second operand as a closure, because
the VM's short circuit is observable: `false and <a bad slot>` reports nothing.
And every variable, parameter and reporter call is hoisted into a `let` ahead
of the expression, because the VM runs each of them before the operator over
it: a reporter on the side `and` never reads still runs, and still does
whatever it does to the world.

The actor is a value rather than a constant, which is what lets one emitted
function cover an authored actor and every clone of it: a `State` carries the
id it is running under, and `Entry` says which authored actor's strand it is.
The generated program keeps its own `Actors` table, the same one the VM keeps
and for the same reason - `delete` and `create a clone of` name an actor the
way every block does, and both have to be answerable before the host has done
anything about them. So the program mints the id, copies the scheduling and
queues the copy's `when I start as a clone` strands for the top of the next
tick, and the host is left with the entity. Each scene gets its own names
and entries tables (`NAMES_n`/`ENTRIES_n`) under one `SCENES` index, because
an empty canvas still answers to its name. A script registers its own
changes through `fire` as `Cloned`, `Created` or `Deleted`.

`Runner::load_scene` swaps the active table and keeps the runtime actor ID
counter. Generated programs still export `blockloom_logic_scene` for old
players and expose this guarantee through `blockloom_logic_scene_v2`. A
player switches to the VM when an older library lacks this export, a scene
is missing or the authority carries survivors. The VM tracks native
allocations and the names of created actors before a handoff. Clones expire
at the boundary. A guest following a remote switch never starts scene logic.

What it won't compile is a custom block that can reach itself through
statement calls: its loops would share one set of counters where the VM gives
every invocation a frame. `Unsupported` refuses the whole project rather than
emitting half of one, so the Build dialog can disable native logic and name
what sent it there.

`vm::Variables` is the live variable home shared by either scheduler. Generated
logic exports one runner behind the ABI in `codegen/runtime.rs`, and
`blockloom-runtime/src/logic.rs` loads it, translates events and effects, and
answers variable and sensing callbacks. Editor Play stays on the VM as the
reference behavior. A packaged player uses the native runner whenever its
build carries one, and falls back to the VM when it does not.

Native playmode tests can stop at the first nonempty Board grant for a
worker with `--pause-on-claim ID`. The player prints a JSON record and waits
for `continue` on stdin. Closing stdin interrupts the disposable test.
Normal Play and tests without this switch never wait.
