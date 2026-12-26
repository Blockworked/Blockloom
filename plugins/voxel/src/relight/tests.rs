use crate::{Settings, World, json, lighting_tests::apply};
use std::collections::BTreeMap;

fn tall() -> World {
    let mut w = World::new(&Settings {
        preset: "empty".into(),
        min_cell: [-32., 0., -32.],
        size: [96., 65536., 96.],
        streamed: true,
        simulation_chunks: 0,
        vertical_radius: 0,
        pages_per_tick: 4,
        lighting: true,
        ..Default::default()
    })
    .unwrap();
    w.generate("empty", 4).unwrap();
    w.invoke(&[[-1, 0, 0], [0; 3], [-1, 1024, 0]]);
    for x in -3..3 {
        for z in 5..11 {
            w.grid.set([x, 0, z], 1);
        }
    }
    while !w.pending.is_empty() {
        w.flush();
    }
    w
}

#[test]
fn a_high_roof_only_queues_the_two_drawn_tiles_below_it() {
    let mut w = tall();
    let roof = [-2, 32776, 8];
    w.grid.set(roof, 1);
    w.flush();
    assert_eq!(w.relighting(), 2);
    let before = w.tile_shape_revs.clone();
    let ready = w.collision_ready.clone();
    for remaining in [1, 0] {
        w.relight_step();
        let effects = w.flush();
        assert!(effects.iter().any(|e| e["effect"] == "mesh"));
        assert!(effects.iter().all(|e| e["effect"] != "cull_cells"));
        assert_eq!(w.relighting(), remaining);
        assert_eq!(w.tile_shape_revs, before);
        assert_eq!(w.collision_ready, ready);
    }
    assert_eq!(w.grid.resident_pages(), 3);
    w.grid.set(roof, 0);
    w.flush();
    assert_eq!(w.relighting(), 2);
    w.invoke(&[[0; 3]]);
    assert_eq!(w.relighting(), 1);
    w.reset_lod_meshes();
    assert_eq!(w.relighting(), 0);
}

fn floor(gpu_meshing: bool) -> World {
    let mut w = World::new(&Settings {
        preset: "empty".into(),
        min_cell: [-32., 0., 0.],
        size: [64., 16., 16.],
        lighting: true,
        daylight: 0.,
        gpu_meshing,
        blocks: vec![r##"{"name":"lamp","id":40,"color":"#ffddaa","light":15}"##.into()],
        ..Default::default()
    })
    .unwrap();
    for x in -32..32 {
        for z in 0..16 {
            w.grid.set([x, 0, z], 1);
        }
    }
    w
}

#[test]
fn repeated_lamp_edits_and_paint_share_a_relight_and_match_a_full_redraw() {
    for gpu in [true, false] {
        let mut w = floor(gpu);
        let mut drawn = BTreeMap::new();
        apply(&mut drawn, w.flush());
        let receive = [0, 0, 8];
        let at = [-2, 3, 8];
        let original = w.light_status(receive)["published"].clone();
        let shape = w.tile_shape_revs["chunk/0/0/0"];
        let mut last = 0;
        for lamp in [40, 0, 40] {
            w.grid.set(at, lamp);
            apply(&mut drawn, w.flush());
            let status = w.light_status(receive);
            assert_eq!(status["published"], original);
            assert_eq!(status["queued"]["revision"], w.grid.revision());
            let seq = status["queued"]["sequence"].as_u64().unwrap();
            assert!(seq > last);
            last = seq;
            assert!(w.light_status(at)["queued"].is_null());
            assert_eq!(w.relighting(), 2);
        }
        w.grid
            .set_paint_tint(receive, Some([15, 250, 100]), None)
            .unwrap();
        w.relight_step();
        let effects = w.flush();
        assert_eq!(effects.iter().filter(|e| e["effect"] == "mesh").count(), 1);
        assert_eq!(w.relighting(), 1);
        assert_eq!(w.tile_shape_revs["chunk/0/0/0"], shape);
        assert_eq!(w.light_status(receive)["published"]["sequence"], last);
        assert_eq!(w.light_status(receive)["queued"], json!(null));
        apply(&mut drawn, effects);
        w.relight_step();
        apply(&mut drawn, w.flush());
        assert_eq!(w.relighting(), 0);
        let mut fresh = BTreeMap::new();
        w.grid.mark_all_dirty();
        apply(&mut fresh, w.flush());
        assert_eq!(drawn.len(), fresh.len());
        for (name, mesh) in fresh {
            for field in ["positions", "colors", "normals", "indices", "gpu"] {
                assert!(
                    drawn[&name][field] == mesh[field],
                    "{name} {field}, GPU {gpu}"
                );
            }
        }
    }
}

#[test]
fn a_lamp_at_the_signed_seam_recolors_both_sides_in_its_edit() {
    let mut w = floor(false);
    let mut drawn = BTreeMap::new();
    apply(&mut drawn, w.flush());
    for lamp in [40, 0, 40, 0] {
        w.grid.set([-1, 3, 8], lamp);
        let mut now = BTreeMap::new();
        apply(&mut now, w.flush());
        for (name, c) in [("chunk/-1/0/0", [-1, 0, 8]), ("chunk/0/0/0", [0, 0, 8])] {
            assert_ne!(drawn[name]["colors"], now[name]["colors"]);
            let status = w.light_status(c);
            assert!(status["queued"].is_null());
            assert_eq!(status["published"]["revision"], w.grid.revision());
        }
        drawn.extend(now);
    }
}

#[test]
fn a_full_streaming_budget_defers_light_without_asking_for_collision() {
    let mut w = tall();
    w.settings.pages_per_tick = 1;
    w.relight_all();
    w.relight_step();
    w.grid.set([-2, 32776, 8], 1);
    w.flush();
    assert!(w.pending.is_empty());
    assert_eq!(w.relighting(), 2);
    let mut initial = w.light_status([0; 3]);
    for _ in 0..4 {
        w.relight_step();
        w.flush();
        w.settings.daylight = 1. - w.settings.daylight;
        w.relight_all();
        let now = w.light_status([0; 3]);
        assert!(now["queued"]["sequence"].as_u64() > initial["queued"]["sequence"].as_u64());
        initial = now;
    }
    assert!(initial["published"]["sequence"].as_u64().unwrap() > 0);
}

#[test]
fn sparse_sites_skip_the_empty_span_and_signed_extremes_do_not_wrap() {
    let mut w = floor(false);
    w.flush();
    w.grid.set([-32, 3, 8], 40);
    w.grid.set([31, 3, 8], 40);
    w.flush();
    assert_eq!(w.relighting(), 0);
    // One cell closer puts the next tile's face in reach.
    w.grid.set([-31, 3, 8], 40);
    w.flush();
    assert_eq!(w.relighting(), 1);
    assert!(w.light_status([-16, 0, 8])["queued"].is_object());
    let a = [-(1 << 30), 0, -(1 << 30)];
    let b = [(1 << 30) - 1, 0, (1 << 30) - 1];
    assert_eq!(super::distance((a, a), b, 16, Some([0., -1., 0.])), None);
}

#[test]
fn falling_glass_moves_the_remote_patch_even_when_both_cells_pass_sky() {
    let mut w = World::new(&Settings {
        preset: "empty".into(),
        size: [64., 32., 16.],
        lighting: true,
        colored_sun: true,
        sun_direction: [-1.5, -1., 0.],
        blocks: vec![r##"{"name":"glass","id":41,"color":"#ffffff","layer":"translucent","transmit":"#ff1000","falls":true}"##.into()],
        ..Default::default()
    }).unwrap();
    for x in 0..16 {
        for z in 2..12 {
            w.grid.set([x, 0, z], 1);
        }
    }
    let cell = [50, 30, 8];
    w.grid.set(cell, 41);
    w.touch(cell, cell);
    let mut drawn = BTreeMap::new();
    apply(&mut drawn, w.flush());
    let before = drawn["chunk/0/0/0"].clone();
    for _ in 0..8 {
        apply(&mut drawn, w.tick());
        if w.grid.get(cell) == 0 {
            break;
        }
    }
    assert_eq!(w.grid.get([50, 29, 8]), 41);
    assert_eq!(w.relighting(), 1);
    w.relight_step();
    apply(&mut drawn, w.flush());
    let after = &drawn["chunk/0/0/0"];
    assert!(before["colors"] != after["colors"] || before["positions"] != after["positions"]);
    w.grid.mark_all_dirty();
    let mut fresh = BTreeMap::new();
    apply(&mut fresh, w.flush());
    for field in ["positions", "colors", "indices"] {
        assert_eq!(fresh["chunk/0/0/0"][field], after[field]);
    }
}
