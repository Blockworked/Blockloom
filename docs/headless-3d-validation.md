# Open runtime issue: headless 3D tests panic without default features

The native player exits 101 before reporting a test result for a stock 3D
Harbor export. This reproduces on the merge base `9717fa24788ca665fba23782c344eec4613d5ec5`
and on `2326fb69e614c1b9e66867f5fc1a39f10d9eec2d`. Neither export uses a
plugin. This issue concerns `--test` on Linux x86-64 with Rust 1.100.0
(`0ef1bc386`) and Bevy ECS 0.20.1.

## Reproduce

Use a clean worktree for each revision. Point `pack` at the same absolute
path to a [Harbor](skill-routines.md#blank-project-check) Pier or Quay
export on both runs. The test lives in the pack, so the older player needs
no editor support for authoring it.

```sh
just prepare-patched-deps
export CARGO_TARGET_DIR="$(mktemp -d)" CARGO_INCREMENTAL=0
cargo --config 'profile.dev.package."*".opt-level=0' \
  --config 'profile.dev.package.blockloom-worldgen.opt-level=0' \
  --config 'profile.dev.debug=0' build --offline --locked \
  -p blockloom -p blockloom-runtime --bin blockloom --bin blockloom-runtime \
  --no-default-features
RUST_BACKTRACE=1 "$CARGO_TARGET_DIR/debug/blockloom-runtime" \
  --test "$pack" --name 'Check bound routine' --ticks 480
```

The offline build needs a populated Cargo dependency cache.

| Export | SHA-256 | Expected outcome |
| --- | --- | --- |
| Pier | `9e29e00d85f3d996dcdf478dd506b1bf4cb80184b4cd192a73d22b7fbeffb6bd` | Arrival at tick 69 |
| Quay | `78776659f9835832cb1dd899cf583ac332ea312593ae3b302355a6d53be75191` | Both receipts at tick 6 |

The default native build passed both packs and their saved projects at
the ticks above. The integration tree for local master and the branch was
`b7faea59e39555d0ef66bf77e73c05ffe42cdf48`, identical to the branch tree.

All four reduced runs wrote empty stdout. Stderr matched byte for byte
after replacing just the main thread's numeric ID. Bevy reported
`failed validation: Resource does not exist`. The backtrace identifies
`blockloom_runtime::plugin_meshes::sync`. A debugger breakpoint on
`SystemParamValidationError::invalid` for `ResMut<PluginMeshes>` fired
on Pier in both unmodified binaries.

## Cause and acceptance check

[Headless setup](../blockloom-runtime/src/simulation.rs) initializes
`PluginMeshes` only with the `plugins` feature. The [test runner](../blockloom-runtime/src/playtest.rs)
registers [mesh synchronization](../blockloom-runtime/src/plugin_meshes.rs)
for every 3D update. Bevy requires the mutable resource before the system
can return early for an empty mesh queue. This happens during the first
update, before the optional pause on a job grant.

A runtime fix should make registration and resource setup agree. Retest
both packs with and without default features. Require exit 0 and the
expected JSON verdicts in both configurations.
