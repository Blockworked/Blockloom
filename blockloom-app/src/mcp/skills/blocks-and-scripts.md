# Blocks, actors, components and scripts

A project has one or more scenes. The active scene holds actors; each actor has a `Place` component with `position`, `rotation`, `scale`, plus any other components such as `Look`, `Render`, `Rigidbody`, `Collider`, `CharacterController`, `CharacterMotor`, `Camera` and `Script`. Each actor also owns a block graph: strands of instructions, variables, lists, dicts, custom blocks and comments.

## Coordinates

- 2D worlds use pixels and Y-up. Gravity defaults near -981. A 2D actor's position is `[x, y, z]` where `z` is draw order.
- 3D worlds use metres and Y-up. Gravity defaults near -9.81.
- Rotations are degrees, positive counterclockwise about +Z in 2D. Scaling is uniform unless you set stretch.

## Reading the document

- `search_game_tree` returns actors with their `actor_id`, `name`, scene, position, component names, scripts and strand count. Use the `actor_id` for every other tool; actor names are not stable identifiers.
- `inspect_actor` returns the actor's components, variables, comments and strand list. `read_blocks` returns the actor's complete block graph in the same flat wire shape the editor uses: each instruction has `id` and `type` with its fields and nested `body` arrays.
- `get_block_vocabulary` returns every block kind, its readable slots, dropdown choices and body layout. Check it before constructing an instruction by hand.

## Commands for `run_commands`

`run_commands` takes blockloom-shell style lines: `command key=value key=other`, where JSON values are written unquoted or quoted as needed. Examples:

```text
add-actor shape=Circle name=Coin
set-actor-placement actorId=<actor_id> placement={"position":[-300,80,0],"rotation":[0,0,0],"scale":1}
create-variable name=score scope=global
apply-player-preset actorId=<actor_id> preset=Platformer
```

Commands that edit the block canvas work on the currently selected actor's graph and the active scene. Use `select-actor actorId=<id>` to choose the actor, `set-active-scene sceneId=<id>` to switch scenes, and `inspect_actor` / `read_blocks` to obtain the strand ids and instruction paths those commands need. Run one logical change per batch, check the result with `get_studio_state` or `inspect_actor`, and undo if it is wrong.

The backend validates every command and its arguments. A failed command names what is wrong and what to change. `run_commands` allows project authoring commands only; it refuses project management, builds, Android tools, plugins, crash reports and anything account related.

## Scripts

Scripts are files under `assets/scripts`, attached to an actor with a `Script` component. A script's extension is its language: Rust (`.rs`) compiles with the machine's Rust toolchain when Play or `run_tests` runs, with no Cargo for third-party crates, only `std` plus the generated `blockloom` API. C, Python, TypeScript, JavaScript, Go, C# and Kotlin build to WASM with that language's own toolchain; a missing one is a run log line saying how to get it.

- `create-script actorId=<actor_id> language=python` creates the starter file in a language (Rust when left out) and attaches it to the actor.
- `add-script actorId=<actor_id> path=assets/scripts/shared/helper.rs` attaches another script; `add-script actorId=<actor_id> language=go` makes a new one in a language.
- `script_search` and `script_grep` locate files; `script_read` reads one with optional `start_line` / `end_line`.
- `multi_edit` applies exact string replacements to one file atomically. Read the file first. Each `{old_string, new_string}` must match exactly; set `replace_all: true` to change every occurrence. If you create a new file, set `create: true` and start with an empty `old_string` to set the first content. If one edit fails, nothing is written.
- `check-script actorId=<actor_id>` builds the script the way Play does through `run_commands` and reports errors in the run log; `get_problems` and `get_console_output` show the result.

Do not rewrite a whole script from a guess and do not overwrite changes you have not read. Prefer a small exact edit and one verification step.
