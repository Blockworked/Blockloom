# Study 024 probe: moisture over contacts

Headless test of Research study 024 (materials). One capacity and
permeability rule, run over engine-owned contacts, carries water from a basin
along an eight-segment cloth strip to soil and a seed. No renderer, no
browser, no Bevy. The sparse solver and edge set are the engine's own
(`blockloom-core/src/material_flow.rs`); this crate adds the box contacts,
the grid baseline, the scenes and the budgets.

```bash
cargo test -p blockloom-materials-probe -- --nocapture   # controls
cargo run --release -p blockloom-materials-probe -- --check   # budgets
```

## Rule

Each body holds capacity `C` and moisture `m`, head `h = m / C`. An edge
between two bodies moves `q = k * dt * min(Ca, Cb) * (ha - hb)` with
`k = min(ka, kb)`, worked out from the old state and clamped so no body goes
below empty or above full. A reservoir holds its head at 1; evaporation is a
sink. A seed sprouts once its head stays at 0.5 for 120 ticks.

Contacts form when the exact gap between two turned boxes is under 0.2
units and hold until it passes 0.25, so a moving strip does not flicker.

## Results (release, this cloud machine, 2026-12-16)

| Check | Sparse | 0.25-unit grid |
| --- | --- | --- |
| Seed sprouts by tick 3,600 | tick 2,503 at 0, 15, 45 and 75 degrees | tick 3,023 at 0 degrees; not by 3,600 at 15, 45, 75 (staircase paths are slower) |
| Hydrophobic cloth | stays dry | stays dry |
| 0.25-unit gap | no edge, stays dry | stays dry |
| Strip lifted at tick 600 | seed stops; recedes with evaporation | stays dry |
| Balance every 100 ticks | under 3e-14 | under 4e-14 |
| Wetting front | monotonic | not measured |
| Input order | bitwise identical | n/a |
| Canonical cost | 0.0016 ms/tick (11 bodies, 11 edges) | 0.023 ms/tick (2,048 cells) |
| 512 bodies, 976 edges | 0.24 ms/tick (0.23 of it contacts) | 0.30 ms/tick (10,952 cells) |
| State kept between ticks | 0.9 KiB canonical, 51 KiB stress (plus 71 KiB per-tick scratch) | 72 KiB canonical, 385 KiB stress |
| Steady-state allocations | 0 | 0 |

The study's reversal rule does not fire: sparse passes every control and
every budget. Contacts by world bounds instead of turned boxes sprout through
the 0.25-unit gap at 3 of 4 angles, so the exact box test stays.

Timings are one run on a 4-core cloud VM, not a release desktop or wasm.
The stress contact pass rebuilds every edge every tick; a static scene could
skip it.
